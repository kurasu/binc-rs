//! Runs a server and eight clients in a simulated network, where messages are late, connections break, the server and
//! the clients crash, documents are moved, deleted and restored, and the server removes old history. Everything depends on a seed only, so a failure can be repeated:
//!
//! ```bash
//! BINC_SEED=1234 cargo test --release -p binc-protocol --test simulation
//! ```
//!
//! `BINC_SEEDS` is the number of seeds to try, which should be 10000 after a change to the engine.

use binc::array::Array;
use binc::attributes::AttributeValue;
use binc::comments::Comment;
use binc::document::Document;
use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_store::{FIRST_ALIAS, Node, NodeStore};
use binc::operation::{Operation, TransactionInfo};
use binc::replica::Replica;
use binc::source::Reference;
use binc::summary::{LastChange, Summary};
use binc::text::{Field, Inherit, Selection, Text, TextId, TextPosition};
use binc::transaction::Transaction;
use binc::unit::Unit;
use binc_protocol::client::{Client, ConnectionError, DocumentId, Event, FolderId, Status};
use binc_protocol::directory::names_in;
use binc_protocol::message::{
    ClientMessage, Details, Entry, ErrorCode, FileInfo, Kind, LoginInfo, PROTOCOL_VERSION,
    Presence, RemoteError, ServerMessage,
};
use binc_protocol::moves::{Moves, after_move, is_below, is_in_trash};
use binc_protocol::people::People;
use binc_protocol::server::{Action, ConnectionId, ListRequest, Person, Server, Storage};
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt::Write;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use uuid::Uuid;

const ROOT: NodeId = NodeId::ROOT_NODE;
const CLIENTS: usize = 8;
/// In milliseconds. After this, there are no more edits and faults.
const END: u64 = 20_000;
const PATHS: [&str; 2] = ["a.binc", "folder/b.binc"];
const ARRAY: &str = "rows";
const TEXT: &str = "text";
const AMOUNT: &str = "amount";

/// Each number of an amount tells which of these it has (SP21). All have one: if somebody removes a number without a unit,
/// and undoes that while another person adds one with a unit, it gets that unit.
/// The digits behind the point belong to it (SP24).
const UNITS: [(&str, u8); 3] = [("kg", 0), ("EUR", 2), ("EUR", 0)];
/// The type of the nodes below the root that are the paragraphs of a text
const PARAGRAPH: &str = "paragraph";
/// Much less than usual, so that there are many
const CHECKPOINT_DISTANCE: usize = 500;
/// When the simulation starts. 0 would mean that the time is unknown.
const START: u64 = 1_000_000;
const NAMES: [&str; 5] = ["red", "green", "blue", "white", ""];

/// SplitMix64, and the number of letters that were typed
struct Random(u64, u32);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    fn time(&mut self, end: u64) -> u64 {
        1 + self.next() % end
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }

    fn uuid(&mut self) -> Uuid {
        Uuid::from_u64_pair(self.next(), self.next())
    }
}

/// A disk that sometimes fails while writing
#[derive(Default, Clone)]
struct Disk {
    files: BTreeMap<String, StoredFile>,
    /// Those that were removed for good
    gone: Vec<StoredFile>,
    moves: Moves,
    people: People,
    /// If set, the next time that something is written, or synced if this is odd, fails, and only this part of the
    /// data is there, in percent
    failure: Rc<Cell<Option<usize>>>,
}

#[derive(Default, Clone)]
struct StoredFile {
    data: Vec<u8>,
    /// How much of it survives a crash
    synced: usize,
    /// The old contents, if it was replaced since the last `sync`, which can come back after a crash
    replaced: Option<Vec<u8>>,
    /// The transactions whose history was removed since the last `sync`, and before
    removing: Vec<Stored>,
    removed: Vec<Stored>,
}

/// The id and the author of a transaction
type Stored = (Uuid, String);

fn stored(file: &[u8]) -> Vec<Stored> {
    let document = Document::load(&mut { file }).unwrap().document;
    let ids = document
        .journal
        .operations()
        .iter()
        .filter_map(|o| match o {
            Operation::Transaction { info, .. } | Operation::Snapshot { info } => {
                Some((info.id?, info.author.clone()))
            }
            _ => None,
        });
    ids.collect()
}

impl StoredFile {
    fn lose(&mut self, percent: usize) {
        let old = self.replaced.take();
        let removing = std::mem::take(&mut self.removing);
        if let Some(old) = old.filter(|_| percent < 50) {
            self.synced = old.len();
            self.data = old;
            return;
        }
        self.removed.extend(removing);
        let length = self.synced + (self.data.len() - self.synced) * percent / 100;
        self.data.truncate(length);
        self.synced = length;
    }

    fn is_changed(&self) -> bool {
        self.synced < self.data.len() || self.replaced.is_some()
    }

    fn id(&self) -> Uuid {
        let document = Document::load(&mut self.data.as_slice()).unwrap().document;
        document.id().unwrap()
    }
}

impl Disk {
    /// Any part of what was not synced can be there after a crash
    fn lose(&mut self, percent: usize) {
        for file in self.files.values_mut().chain(&mut self.gone) {
            file.lose(percent);
        }
    }

    fn file(&mut self, path: &str) -> &mut StoredFile {
        self.files.get_mut(path).unwrap()
    }

    /// Whether writing something else than data fails now
    fn fails(&mut self) -> io::Result<()> {
        if self.failure.get().is_some_and(|percent| percent % 2 == 0) {
            self.failure.set(None);
            return Err(io::Error::other("the disk is full"));
        }
        Ok(())
    }

    fn below(&self, path: &str) -> Vec<String> {
        let paths = self.files.keys().filter(|p| is_below(p, path));
        paths.cloned().collect()
    }

    /// Nothing can be where something else is, nor below a file
    fn check_free(&self, path: &str) -> io::Result<()> {
        let mut above = path.match_indices('/').map(|(end, _)| &path[..end]);
        if above.any(|directory| self.files.contains_key(directory)) {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        match self.below(path).is_empty() {
            true => Ok(()),
            false => Err(io::ErrorKind::AlreadyExists.into()),
        }
    }

    /// Without the name
    fn entry(&self, path: &str, details: Details) -> Entry {
        let has = |detail| details.contains(detail);
        let Some(file) = self.files.get(path) else {
            return Entry {
                is_directory: true,
                file: has(Details::FILE).then(FileInfo::default),
                kind: has(Details::KIND).then_some(Kind::Unknown),
                last_change: has(Details::LAST_CHANGE).then(LastChange::default),
                ..Entry::default()
            };
        };
        let size = file.data.len() as u64;
        let summary = (has(Details::KIND) || has(Details::LAST_CHANGE))
            .then(|| Summary::read(io::Cursor::new(&file.data)).unwrap().unwrap());
        Entry {
            file: has(Details::FILE).then_some(FileInfo { size, time: 7 }),
            kind: summary
                .as_ref()
                .filter(|_| has(Details::KIND))
                .map(|s| Kind::Document {
                    id: s.id,
                    document_type: s.document_type.clone(),
                }),
            last_change: summary
                .filter(|_| has(Details::LAST_CHANGE))
                .map(|s| s.last_change),
            ..Entry::default()
        }
    }

    fn entries(&self, path: &str, below: bool, details: Details) -> Vec<Entry> {
        let names = names_in(self.files.keys().map(String::as_str), path, below);
        let full = |name: &str| match path {
            "" => name.to_string(),
            path => format!("{path}/{name}"),
        };
        let entry = |(name, _): (String, bool)| Entry {
            name: name.clone(),
            ..self.entry(&full(&name), details)
        };
        names.into_iter().map(entry).collect()
    }
}

impl Storage for Disk {
    fn list(&mut self, list: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        Some(Ok(self.entries(&list.path, list.below, list.details)))
    }

    fn create(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        self.check_free(path)?;
        let file = StoredFile {
            data: data.to_vec(),
            synced: data.len(),
            ..StoredFile::default()
        };
        self.files.insert(path.to_string(), file);
        Ok(())
    }

    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        let file = self.files.get(path);
        let file = file.map(|file| file.data.clone());
        file.ok_or(io::ErrorKind::NotFound.into())
    }

    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let part = self.failure.get().filter(|percent| percent % 2 == 0);
        if part.is_some() {
            self.failure.set(None);
        }
        let length = data.len() * part.unwrap_or(100) / 100;
        self.file(path).data.extend(&data[..length]);
        match part {
            None => Ok(()),
            Some(_) => Err(io::Error::other("the disk is full")),
        }
    }

    fn sync(&mut self) -> io::Result<()> {
        let failure = self.failure.get().filter(|percent| percent % 2 == 1);
        if let Some(percent) = failure
            && self.files.values().any(StoredFile::is_changed)
        {
            self.failure.set(None);
            self.lose(percent);
            return Err(io::Error::other("the disk is broken"));
        }
        self.lose(100);
        Ok(())
    }

    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        self.fails()?;
        let new: BTreeSet<_> = stored(data).into_iter().collect();
        let file = self.file(path);
        // The first time since the last `sync`
        if file.replaced.is_none() {
            file.replaced = Some(file.data[..file.synced].to_vec());
        }
        let gone = stored(&file.data).into_iter();
        file.removing
            .extend(gone.filter(|stored| !new.contains(stored)));
        file.data = data.to_vec();
        file.synced = data.len();
        Ok(())
    }

    fn truncate(&mut self, path: &str, length: u64) -> io::Result<()> {
        let file = self.file(path);
        file.data.truncate(length as usize);
        file.synced = file.data.len();
        Ok(())
    }

    fn find(&mut self, path: &str, details: Details) -> io::Result<Option<Entry>> {
        let is_there = !self.below(path).is_empty();
        Ok(is_there.then(|| self.entry(path, details)))
    }

    fn rename(&mut self, path: &str, new: &str) -> io::Result<()> {
        self.fails()?;
        self.check_free(new)?;
        for old in self.below(path) {
            let new = after_move(&old, path, new).unwrap();
            let file = self.files.remove(&old).unwrap();
            self.files.insert(new, file);
        }
        self.moves.add(path, new);
        Ok(())
    }

    fn remove(&mut self, path: &str) -> io::Result<()> {
        self.fails()?;
        for old in self.below(path) {
            self.gone.push(self.files.remove(&old).unwrap());
        }
        let files = &self.files;
        self.moves
            .forget(|path| files.keys().any(|p| is_below(p, path)));
        Ok(())
    }

    fn moves(&self) -> &Moves {
        &self.moves
    }

    fn people(&self) -> &People {
        &self.people
    }

    fn add_name(&mut self, id: &str, name: &str) -> io::Result<()> {
        self.people.add(id, name);
        Ok(())
    }

    fn trash(&mut self) -> io::Result<Vec<String>> {
        let names = self.files.keys().filter_map(|p| p.strip_prefix(".trash/"));
        let names = names.filter_map(|p| p.split('/').next());
        let names: BTreeSet<_> = names.map(str::to_string).collect();
        Ok(names.into_iter().collect())
    }

    fn rights(&mut self) -> Vec<String> {
        vec![]
    }

    fn had_rights(&self) -> bool {
        false
    }

    fn note_rights(&mut self) -> io::Result<()> {
        unreachable!("nobody makes any")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    Edit(usize),
    Connect(usize),
    ToServer(usize, Vec<u8>),
    ToClient(usize, Vec<u8>),
    /// The connection breaks, without anyone noticing yet
    Break(usize),
    ClientNotices(usize),
    ServerNotices(usize),
    DiskFailure,
    Crash,
    /// The answer about the token of a client
    Checked(usize, String),
    Expire(usize),
    /// The server looks for old history
    Tick,
    /// A client stores a document, and nothing else
    Save(usize),
    /// A client ends and starts again, with what it has stored
    Restart(usize),
    /// A user decides whether changes are sent again, of which nobody knows if they are stored
    Decide(usize, usize),
    /// A user moves, deletes or restores a document or a folder, or puts another one at an old path
    Move(usize),
    /// The server stores what it has received until then, and answers
    Sync,
    /// There may be something to tell those who follow folders
    Tell,
}

/// A connection. Messages in one direction stay in order.
struct Link {
    client: usize,
    /// The id on the server, once something arrived there
    connection: Option<ConnectionId>,
    is_broken: bool,
    /// Whether messages that were on the way when it broke still arrive
    delivers_to_server: bool,
    delivers_to_client: bool,
    /// Those to the server may be stuck until this time, even when there is already a new connection
    stuck_until: u64,
    client_is_open: bool,
    server_is_open: bool,
    last_to_server: u64,
    last_to_client: u64,
}

struct Peer {
    client: Client,
    /// The folder that it follows, and how
    folder: FolderId,
    follow: (&'static str, bool, Details),
    documents: Vec<DocumentId>,
    link: Option<usize>,
    latency: u64,
    /// The transactions that were made, in order, and those that the server rejected
    made: Vec<Vec<Uuid>>,
    /// The nodes that the user selected last, if any, for each document
    selected: Vec<Option<Vec<NodeId>>>,
    /// What the user sees, as text, and the nodes from which it was made. That is most of the work here, and a message often
    /// changes nothing.
    views: RefCell<Vec<(Weak<NodeStore>, Rc<str>)>>,
    /// What they did to the text in the root
    texts: BTreeMap<Uuid, TextChange>,
    /// The letters that were changed by undo or redo
    undone: BTreeSet<char>,
    rejected: BTreeSet<Uuid>,
    /// Those of which nobody knew whether they were stored, so the user sent them again as new ones, or gave them up
    unclear: BTreeSet<Uuid>,
    /// Transactions that weren't possible at some time after what others had done. The server can still accept them.
    given_up: BTreeSet<Uuid>,
    /// The copies that it has stored
    saved: Vec<Document>,
    /// The paths that this client has seen, also those of others
    paths: Vec<String>,
    /// The documents of which it only knows the address any more, where there can be another one
    forgotten: BTreeSet<usize>,
}

impl Peer {
    fn view(&self, document: DocumentId) -> Rc<str> {
        let nodes = self.client.replica(document).unwrap().snapshot();
        let mut views = self.views.borrow_mut();
        // Nobody can change nodes in place while there is a weak pointer to them, so the same place has the same nodes
        views.retain(|(old, _)| old.strong_count() > 0);
        if let Some((_, text)) = views
            .iter()
            .find(|(old, _)| old.as_ptr() == Arc::as_ptr(&nodes))
        {
            return text.clone();
        }
        let text: Rc<str> = view(&nodes).into();
        views.push((Arc::downgrade(&nodes), text.clone()));
        text
    }
}

#[derive(Default, Clone, Copy)]
struct Statistics {
    made: u64,
    rejected: u64,
    connections: u64,
    operations: u64,
    checkpoints: u64,
    snapshots: u64,
    comments: u64,
    compactions: u64,
    unclear: u64,
    restarts: u64,
    old_positions: u64,
    moves: u64,
    in_trash: u64,
    gone: u64,
}

struct Simulation {
    random: Random,
    now: u64,
    queue: BinaryHeap<Reverse<(u64, u64, What)>>,
    sequence: u64,
    server: Server<Disk>,
    failure: Rc<Cell<Option<usize>>>,
    /// What the server wants to do after the next `Sync`, if there is one
    held: Option<Vec<Action>>,
    /// When to look for what those who follow folders have to be told
    alarm: Option<u64>,
    /// The longest time until then
    sync_delay: u64,
    max_size: usize,
    /// Whether clients have their own tokens, which are checked and can expire
    has_login: bool,
    /// The ids of the documents, in the order of `PATHS`
    ids: Vec<Uuid>,
    /// Whether documents can be removed for good
    has_removals: bool,
    links: Vec<Link>,
    peers: Vec<Peer>,
    faults: usize,
    /// How long the server keeps history
    keep: Option<u64>,
    statistics: Statistics,
}

/// What the user sees, without the ids, since those change when an alias gets its real id
fn view(nodes: &NodeStore) -> String {
    fn add(nodes: &NodeStore, node: &Node, depth: usize, out: &mut String) {
        let kind = node.type_id.map(|t| nodes.type_names.get(t));
        let tags = node.tags.iter().map(|t| nodes.tag_names.get(*t));
        let tags: BTreeSet<_> = tags.collect();
        let attributes = node.attributes.iter();
        let attributes: BTreeSet<_> = attributes
            .map(|a| {
                let value = match &a.value {
                    AttributeValue::Array(array) => check_rows(array),
                    AttributeValue::Reference(reference) => show_reference(nodes, reference),
                    AttributeValue::Text(text) => show_text(nodes, text),
                    value => format!("{value:?}"),
                };
                let name = nodes.attribute_names.get(a.key);
                let unit = node.get_unit(a.key).cloned().unwrap_or_default();
                if name == Some(AMOUNT) {
                    check_unit(&a.value, &unit);
                }
                (name, value, unit.code, unit.digits)
            })
            .collect();
        let comments = nodes.discussions(node.id).into_iter();
        let comments: Vec<_> = comments
            .map(|(depth, c)| (depth, &c.author, &c.text, c.is_resolved, c.is_removed))
            .collect();
        let name = &node.name;
        writeln!(
            out,
            "{depth} {kind:?} {name:?} {tags:?} {attributes:?} {comments:?}"
        )
        .unwrap();
        for child in &node.children {
            add(nodes, nodes.get(*child).unwrap(), depth + 1, out);
        }
    }
    let mut out = String::new();
    let sources: BTreeMap<_, _> = nodes.sources().map(|(_, s)| (s.document, s)).collect();
    writeln!(out, "{sources:?}").unwrap();
    add(nodes, nodes.root(), 0, &mut out);
    out
}

fn show_text(nodes: &NodeStore, text: &Text) -> String {
    let mut out = String::new();
    for (range, formats) in text.runs() {
        write!(out, "{}", text.string(range)).unwrap();
        // The order of the ids can change when they are confirmed
        let formats = formats.iter().map(|(id, value)| {
            let name = nodes.attribute_names.get(nodes.resolve_attribute(id));
            let value = match value {
                AttributeValue::Reference(reference) => show_reference(nodes, reference),
                value => value.to_string(),
            };
            (name.map(str::to_string), value)
        });
        writeln!(out, " {:?}", formats.collect::<BTreeSet<_>>()).unwrap();
    }
    out
}

fn is_paragraph(nodes: &NodeStore, node: &Node) -> bool {
    let paragraph = nodes.type_names.get_index(PARAGRAPH);
    paragraph.is_some() && node.type_id == paragraph
}

/// All paragraphs, in order
fn paragraphs(nodes: &NodeStore) -> Vec<(NodeId, &Text)> {
    let Some(key) = nodes.attribute_names.get_index(TEXT) else {
        return vec![];
    };
    let children = nodes.root().children.iter().filter_map(|id| nodes.get(*id));
    let paragraphs = children.filter(|node| is_paragraph(nodes, node));
    let texts = paragraphs.filter_map(|node| match node.get_attribute(key)? {
        AttributeValue::Text(text) => Some((node.id, text)),
        _ => None,
    });
    texts.collect()
}

/// The letters of all paragraphs. Each is typed only once, so it tells who typed it.
fn letters(nodes: &NodeStore) -> Vec<char> {
    let texts = paragraphs(nodes)
        .into_iter()
        .map(|(_, text)| text.to_string());
    texts
        .flat_map(|text| text.chars().collect::<Vec<_>>())
        .collect()
}

fn letter(client: usize, count: u32) -> char {
    char::from_u32(0x10000 + ((client as u32) << 15) + count).unwrap()
}

fn typed_by(letter: char) -> usize {
    ((letter as u32 - 0x10000) >> 15) as usize
}

/// The letters that have the format of a client
fn formatted(nodes: &NodeStore, client: usize) -> BTreeSet<char> {
    let key = nodes.attribute_names.get_index(&format!("format {client}"));
    let Some(key) = key else {
        return BTreeSet::new();
    };
    let paragraphs = paragraphs(nodes);
    let chunks = paragraphs.iter().flat_map(|(_, text)| text.chunks());
    let chunks = chunks.filter(|(_, f)| f.get(key).is_some());
    chunks.flat_map(|(part, _)| part.chars()).collect()
}

/// What an action of a user did to the text in the root
#[derive(Default, Clone, Debug)]
struct TextChange {
    inserted: Vec<char>,
    removed: Vec<char>,
    formatted: Vec<char>,
    /// Neighbours afterwards, of which one is new
    order: Vec<(char, char)>,
}

impl TextChange {
    fn new(before: &NodeStore, after: &NodeStore, client: usize) -> TextChange {
        let (old, new) = (letters(before), letters(after));
        let old_set: BTreeSet<_> = old.iter().copied().collect();
        let new_set: BTreeSet<_> = new.iter().copied().collect();
        let is_new = |c: &char| !old_set.contains(c);
        // A new letter gets the formats of the ones next to it, which can be others in the end
        let is_old = |c: &char| old_set.contains(c) && new_set.contains(c);
        let order = new.windows(2).filter(|p| p.iter().any(is_new));
        let formats = (formatted(before, client), formatted(after, client));
        TextChange {
            inserted: new.iter().copied().filter(is_new).collect(),
            removed: old
                .iter()
                .copied()
                .filter(|c| !new_set.contains(c))
                .collect(),
            formatted: formats
                .0
                .symmetric_difference(&formats.1)
                .copied()
                .filter(is_old)
                .collect(),
            order: order.map(|p| (p[0], p[1])).collect(),
        }
    }

    fn add(&mut self, other: TextChange) {
        // What was typed and removed again before it was sent never existed
        self.inserted.retain(|c| !other.removed.contains(c));
        self.inserted.extend(other.inserted);
        self.removed.extend(other.removed);
        self.formatted.extend(other.formatted);
        self.order.extend(other.order);
    }
}

/// Type in a paragraph, split it, or join it with others, as an editor does
fn edit_paragraphs(
    tx: &mut Transaction,
    random: &mut Random,
    client: usize,
    other: NodeId,
) -> Result<(), Error> {
    let all: Vec<_> = paragraphs(tx.nodes())
        .into_iter()
        .map(|(id, text)| (id, text.to_string()))
        .collect();
    if all.is_empty() {
        // Nothing has been received yet
        return Ok(());
    }
    // Mostly where this client has typed last
    let is_last = |c: char| typed_by(c) == client && random.1 == c as u32 & 0x7fff;
    let last = all.iter().position(|(_, text)| text.chars().any(is_last));
    let index = match last {
        Some(index) if random.chance(70) => index,
        _ => random.below(all.len()),
    };
    let (id, text) = &all[index];
    match random.below(16) {
        // Enter
        0..=2 => {
            let positions: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
            let start = positions.get(random.below(positions.len() + 1));
            let start = start.copied().unwrap_or(text.len());
            let siblings = &tx.nodes().root().children;
            let place = siblings.iter().position(|c| c == id).unwrap() + 1;
            let new = tx.insert_node(PARAGRAPH, ROOT, place)?;
            tx.move_text(*id, TEXT, start, text.len() - start, new, 0)?;
            match random.chance(30) {
                true => {
                    random.1 += 1;
                    let letter = letter(client, random.1).to_string();
                    tx.splice_text(new, TEXT, 0, 0, &letter, Inherit::None)
                }
                false => Ok(()),
            }
        }
        // Backspace at the start, or the removal of something that is in several of them. Everything goes into the first one
        // before it is removed there, so that what others type in between survives.
        3..=5 if index > 0 => {
            let count = if random.chance(60) {
                1
            } else {
                1 + random.below(index)
            };
            let (first, before) = &all[index - count];
            let mut length = before.len();
            for (id, text) in &all[index - count + 1..=index] {
                tx.move_text(*id, TEXT, 0, text.len(), *first, length)?;
                tx.remove_node(*id)?;
                length += text.len();
            }
            if random.chance(40) {
                let last_length = text.chars().next().map_or(0, char::len_utf8);
                let start = before.char_indices().next_back().map_or(0, |(i, _)| i);
                let end = length - text.len() + last_length;
                tx.splice_text(*first, TEXT, start, end - start, "", Inherit::None)?;
            }
            Ok(())
        }
        6 => {
            let name = tx
                .nodes()
                .get(*id)
                .unwrap()
                .name
                .clone()
                .unwrap_or_default();
            let start = random.below(name.len() + 1);
            let remove = random.below(name.len() - start + 1).min(2);
            tx.splice_name(*id, start, remove, random.pick(&["n", "", "mm"]))
        }
        7 if index > 0 => {
            // The names go other ways
            let name = tx
                .nodes()
                .get(*id)
                .unwrap()
                .name
                .clone()
                .unwrap_or_default();
            let start = random.below(name.len() + 1);
            tx.move_name(*id, start, name.len() - start, all[index - 1].0, 0)
        }
        _ => edit_text(tx, random, client, *id, other),
    }
}

fn edit_text(
    tx: &mut Transaction,
    random: &mut Random,
    client: usize,
    node: NodeId,
    other: NodeId,
) -> Result<(), Error> {
    let key = tx.nodes().attribute_names.get_index(TEXT);
    let value = key.and_then(|k| tx.nodes().get(node)?.get_attribute(k));
    let Some(AttributeValue::Text(text)) = value.cloned() else {
        return tx.set_attribute(node, TEXT, Text::from("a new text"));
    };
    let is_paragraph = is_paragraph(tx.nodes(), tx.nodes().get(node).unwrap());
    if !is_paragraph && random.chance(20) {
        return match random.chance(50) {
            true => tx.remove_attribute(node, TEXT),
            false => tx.set_attribute(node, TEXT, Text::from("another text")),
        };
    }
    let string = text.to_string();
    let mut positions: Vec<usize> = string.char_indices().map(|(i, _)| i).collect();
    positions.push(string.len());
    // Go on where this client has typed last, or somewhere else
    let own = string.char_indices().filter(|(_, c)| {
        *c as u32 >= 0x10000 && typed_by(*c) == client && random.1 == *c as u32 & 0x7fff
    });
    let own = own.map(|(i, c)| i + c.len_utf8()).next_back();
    let start = match own {
        Some(own) if random.chance(80) => positions.iter().position(|p| *p == own).unwrap(),
        _ => random.below(positions.len()),
    };
    let end = (start + random.below(4)).min(positions.len() - 1);
    let (from, length) = (positions[start], positions[end] - positions[start]);
    match random.below(10) {
        0..=5 => {
            random.1 += 1;
            let new = letter(client, random.1).to_string();
            let remove = if random.chance(80) { 0 } else { length };
            let inherit = random.pick(&[Inherit::None, Inherit::Before, Inherit::After]);
            tx.splice_text(node, TEXT, from, remove, &new, inherit)
        }
        6..=7 => tx.splice_text(node, TEXT, from, length, "", Inherit::None),
        8 => {
            let name = format!("format {client}");
            tx.format_text(node, TEXT, from, length, &name, Some(true.into()))
        }
        _ => {
            let value = random.chance(70).then(|| Reference::here(other).into());
            tx.format_text(node, TEXT, from, length, "link", value)
        }
    }
}

/// The node may be gone, which is not the same as one that never existed
fn show_reference(nodes: &NodeStore, reference: &Reference) -> String {
    let name = &reference.name;
    match reference.source {
        Some(source) => {
            let source = nodes.source(source).expect("sources are never removed");
            format!("{name}: {} in {}", reference.node, source.document)
        }
        None => match nodes.get(reference.node) {
            Some(node) => format!("{name}: {:?} {:?}", node.name, node.children.len()),
            None => format!("{name}: gone"),
        },
    }
}

fn edit_reference(
    tx: &mut Transaction,
    random: &mut Random,
    client: usize,
    node: NodeId,
    other: NodeId,
) -> Result<(), Error> {
    let name = format!("{client}/{}", random.below(1000));
    // There are few, so that several people add the same one
    let document = Uuid::from_u128(random.below(4) as u128);
    match random.below(10) {
        0..=3 => tx.set_attribute(
            node,
            "ref",
            Reference {
                source: None,
                node: other,
                name,
            },
        ),
        4..=6 => {
            let source = tx.add_source(document, &name, "a.binc")?;
            let target = NodeId::new(random.below(5));
            tx.set_attribute(node, "ref", Reference::to(source, target, &name))
        }
        7 => {
            let source = tx.add_source(document, &name, "a.binc")?;
            tx.set_source(source, &name, "b.binc")
        }
        // The node is gone again before anyone else knows it
        8 => {
            let new = tx.add_node("", node)?;
            tx.remove_node(new)?;
            tx.set_attribute(
                node,
                "ref",
                Reference {
                    source: None,
                    node: new,
                    name,
                },
            )
        }
        _ => tx.remove_attribute(node, "ref"),
    }
}

/// Each row of an array has a number, by which they are sorted, and either 0 or the same number again. An edit with
/// a wrong position would break that.
fn check_rows(array: &Array) -> String {
    let elements = array.elements::<u32>().unwrap();
    let rows: Vec<_> = elements.chunks(2).collect();
    assert!(rows.is_sorted_by(|a, b| a[0] < b[0]), "{rows:?}");
    assert!(rows.iter().all(|r| r[1] == 0 || r[1] == r[0]), "{rows:?}");
    format!("{rows:?}")
}

/// A number must never end up with a unit that was set with another one
fn check_unit(amount: &AttributeValue, unit: &Unit) {
    let AttributeValue::I32(number) = amount else {
        panic!("not an amount: {amount}");
    };
    let (code, digits) = UNITS[*number as usize % 10];
    assert_eq!(Unit::new(code, digits), *unit, "{number}");
}

fn edit_amount(
    tx: &mut Transaction,
    random: &mut Random,
    client: usize,
    node: NodeId,
) -> Result<(), Error> {
    if random.chance(10) {
        return tx.remove_attribute(node, AMOUNT);
    }
    let unit = random.below(UNITS.len());
    let number = random.below(100) * 100 + client * 10 + unit;
    let (code, digits) = UNITS[unit];
    tx.set_attribute_with_unit(node, AMOUNT, number as i32, Unit::new(code, digits))
}

fn edit_array(tx: &mut Transaction, random: &mut Random, node: NodeId) -> Result<(), Error> {
    let key = tx.nodes().attribute_names.get_index(ARRAY);
    let value = key.and_then(|k| tx.nodes().get(node)?.get_attribute(k));
    let Some(AttributeValue::Array(array)) = value.cloned() else {
        let rows: Vec<u32> = (1..=8).flat_map(|n| [n << 28, 0]).collect();
        return tx.set_attribute(node, ARRAY, Array::new(&[8, 2], &rows)?);
    };
    let numbers: Vec<u32> = array.elements().unwrap();
    let numbers: Vec<u32> = numbers.chunks(2).map(|row| row[0]).collect();
    let start = random.below(numbers.len() + 1);
    match random.below(10) {
        // Fill in the second column
        0..=3 => {
            let end = numbers.len().min(start + random.below(3));
            let new = Array::new(&[end - start, 1], &numbers[start..end])?;
            tx.update_array(node, ARRAY, &[start, 1], &new)
        }
        // Insert a row between others, and maybe remove some
        4..=8 => {
            let remove = random.below(numbers.len() - start + 1).min(2);
            let before = start.checked_sub(1).map_or(0, |i| numbers[i]);
            let after = numbers.get(start + remove).copied().unwrap_or(u32::MAX);
            let new = before + 1 + random.below((after - before) as usize) as u32;
            let rows = if new < after && random.chance(70) {
                Array::new(&[1, 2], &[new, 0])?
            } else {
                Array::new::<u32>(&[0, 2], &[])?
            };
            tx.splice_array(node, ARRAY, 0, start, remove, &rows)
        }
        _ if random.chance(50) => {
            let unit = Unit::new(random.pick(&["K", "Cel", ""]), random.below(2) as u8);
            tx.set_unit(node, ARRAY, unit)
        }
        _ => tx.remove_attribute(node, ARRAY),
    }
}

/// Only shows the lines that are different
fn check_same(before: &str, after: &str, context: &str) {
    if before != after {
        let missing = |a: &str, b: &str| -> Vec<String> {
            let other: BTreeSet<_> = b.lines().collect();
            let lines = a.lines().filter(|line| !other.contains(line));
            lines.map(str::to_string).collect()
        };
        let (old, new) = (missing(before, after), missing(after, before));
        panic!("{context}: the user sees {new:#?} instead of {old:#?}");
    }
}

/// The names of nodes and the values of attributes tell which client set them
fn author(value: &str) -> Option<usize> {
    value.split_once('/')?.0.parse().ok()
}

/// Undo must not change what others have set, nor remove a node where they have set something
fn check_undo(before: &NodeStore, after: &NodeStore, client: usize, now: u64) {
    let is_own = |value: &str| author(value).is_none_or(|author| author == client);
    for comment in before.comments().filter(|c| !c.is_removed) {
        let text = &comment.text;
        let new = after.comment(comment.id).expect("it stays in the list");
        if new.is_removed || new.text != *text {
            assert!(
                is_own(text),
                "client {client} at {now} undoes comment {text}"
            );
        }
    }
    let after_letters: BTreeSet<_> = letters(after).into_iter().collect();
    for letter in letters(before) {
        if !after_letters.contains(&letter) {
            let typed_by = typed_by(letter);
            assert_eq!(typed_by, client, "client {client} at {now} undoes typing");
        }
    }
    for (id, source) in before.sources() {
        if after.source(id) != Some(source) {
            let name = &source.name;
            assert!(
                is_own(name),
                "client {client} at {now} undoes source {name}"
            );
        }
    }
    for node in before.nodes() {
        let new = after.get(node.id);
        if let Some(name) = &node.name
            && new.is_none_or(|n| n.name != node.name)
        {
            assert!(is_own(name), "client {client} at {now} undoes {name}");
        }
        for a in node.attributes.iter() {
            let value = a.value.to_string();
            let new = new.and_then(|n| n.get_attribute(a.key));
            if new.is_none_or(|v| v.to_string() != value) {
                assert!(is_own(&value), "client {client} at {now} undoes {value}");
                if let (Some(AMOUNT), AttributeValue::I32(number)) =
                    (before.attribute_names.get(a.key), &a.value)
                {
                    let author = *number as usize / 10 % 10;
                    assert_eq!(author, client, "client {client} at {now} undoes {number}");
                }
            }
        }
        for tag in &node.tags {
            // Only the client that set a tag can undo that
            let name = before.tag_name(*tag);
            if new.is_none_or(|n| !n.tags.contains(tag)) {
                assert!(is_own(&name), "client {client} at {now} undoes tag {name}");
            }
        }
    }
}

fn edit_comment(
    tx: &mut Transaction,
    random: &mut Random,
    client: usize,
    node: NodeId,
) -> Result<(), Error> {
    let ids = |comments: &mut dyn Iterator<Item = &Comment>| -> Vec<_> {
        comments.map(|c| c.id).collect()
    };
    let text = format!("{client}/{}", random.below(1000));
    let all = ids(&mut tx.nodes().comments());
    if all.is_empty() || random.chance(40) {
        let on_node = ids(&mut tx.nodes().comments_on(node));
        let is_answer = !on_node.is_empty() && random.chance(70);
        let parent = is_answer.then(|| random.pick(&on_node));
        // The same as the server sets if people log in
        tx.add_comment(node, parent, 1, &client.to_string(), &text)?;
        return Ok(());
    }
    let comment = random.pick(&all);
    match random.below(4) {
        0 => tx.remove_comment(comment),
        1 => tx.resolve_comment(comment, random.chance(50)),
        _ => tx.set_comment_text(comment, 2, &text),
    }
}

fn edit(tx: &mut Transaction, random: &mut Random, client: usize) -> Result<(), Error> {
    // Paragraphs keep their order, and are only changed as an editor does it
    let nodes = tx.nodes().nodes();
    let nodes = nodes.filter(|n| !is_paragraph(tx.nodes(), n));
    let nodes: Vec<NodeId> = nodes.map(|n| n.id).collect();
    let node = random.pick(&nodes);
    let other = random.pick(&nodes);
    let name = random.pick(&NAMES);
    let index = random.below(tx.nodes().get(other).unwrap().children.len() + 1);
    match random.below(46) {
        42.. => {
            // Mostly the same one, so that several people change it
            let node = if random.chance(80) { nodes[0] } else { node };
            edit_amount(tx, random, client, node)
        }
        32.. => match random.chance(85) {
            true => edit_paragraphs(tx, random, client, other),
            false => edit_text(tx, random, client, node, other),
        },
        28..=31 => edit_reference(tx, random, client, node, other),
        24..=27 => {
            // Mostly on the same one, so that several people answer
            let node = if random.chance(60) { nodes[0] } else { node };
            edit_comment(tx, random, client, node)
        }
        20..=23 => {
            // Mostly the same one, so that several people edit it
            let node = if random.chance(80) { nodes[0] } else { node };
            edit_array(tx, random, node)
        }
        0..=4 => {
            let new = tx.insert_node(name, other, index)?;
            if random.chance(50) {
                tx.set_string(new, random.pick(&NAMES), &format!("{client}/{name}"))?;
            }
            Ok(())
        }
        5..=7 => tx.move_node(node, other, index),
        8 => tx.remove_node(node),
        9..=11 => tx.set_name(node, &format!("{client}/{}", random.below(100))),
        12 => tx.set_type(node, name),
        13..=14 => {
            let number = random.below(1000);
            if random.chance(20) {
                return tx.remove_attribute(node, name);
            }
            let value = match random.chance(50) {
                true => AttributeValue::U16(number as u16),
                false => AttributeValue::String(format!("{client}/{number}")),
            };
            tx.set_attribute(node, name, value)
        }
        15 => tx.set_tag(node, &format!("{client}/{name}")),
        16 => {
            let author = random.below(CLIENTS);
            tx.remove_tag(node, &format!("{author}/{name}"))
        }
        17 => {
            let text = "x".repeat(random.below(200));
            tx.set_string(node, name, &text)
        }
        // Rename a type or an attribute
        18 => {
            let id = tx.type_id(random.pick(&NAMES))?;
            let name = name.to_string();
            tx.apply(Operation::DefineTypeName { id, name })
        }
        _ => {
            let id = tx.attribute_id(random.pick(&NAMES))?;
            let name = name.to_string();
            tx.apply(Operation::DefineAttributeName { id, name })
        }
    }
}

fn start_server(disk: Disk, max_size: usize, has_login: bool, keep: Option<u64>) -> Server<Disk> {
    let server = Server::new(disk, "simulation", "secret", max_size);
    let server = server
        .with_checkpoint_distance(CHECKPOINT_DISTANCE)
        .with_history(keep);
    match has_login {
        true => server.with_login(LoginInfo {
            issuer: "issuer".to_string(),
            client_id: "client".to_string(),
            scopes: String::new(),
            audience: "audience".to_string(),
        }),
        false => server,
    }
}

/// The letter in front of the cursor, if there is one, and all of them
fn cursor(replica: &Replica) -> (Option<char>, Vec<char>) {
    let nodes = replica.nodes();
    let letters = letters(nodes);
    let before = replica.selection().map(|selection| {
        let TextPosition { text, at } = selection.head;
        // What somebody inserts at the start of a selection goes in front of it
        if text.field == Field::Name || selection.anchor != selection.head {
            return None;
        }
        let paragraphs = paragraphs(nodes);
        let found = paragraphs
            .iter()
            .find(|(id, _)| *id == nodes.resolve(text.node));
        let text = found?.1.to_string();
        text[..at.min(text.len())].chars().next_back()
    });
    (before.flatten(), letters)
}

/// Every letter is there that was typed and that nobody has removed, in the right order, and with the formats that it got
fn check_letters(nodes: &NodeStore, peers: &[Peer], stored: &[Uuid]) {
    let stored: BTreeSet<_> = stored.iter().collect();
    let final_letters = letters(nodes);
    let places: BTreeMap<char, usize> = final_letters.iter().copied().zip(0..).collect();
    assert!(places.len() <= final_letters.len());
    let mut unsure: BTreeSet<char> = peers.iter().flat_map(|p| &p.undone).copied().collect();
    let changes = |peer: usize| peers[peer].texts.iter().map(move |(id, c)| (peer, id, c));
    let all: Vec<_> = (0..peers.len()).flat_map(changes).collect();
    for (peer, id, change) in &all {
        if peers[*peer].unclear.contains(id) {
            unsure.extend(change.inserted.iter().chain(&change.removed));
            unsure.extend(&change.formatted);
        }
    }
    let accepted: Vec<_> = all
        .iter()
        .filter(|(_, id, _)| stored.contains(id))
        .collect();
    let removed = accepted.iter().flat_map(|(_, _, c)| &c.removed);
    let removed: BTreeSet<_> = removed.copied().collect();
    // The server can accept a change after the client has given it up, because it was sent before. If the user removes its
    // letters in between, in the same edit as others, then only those are removed.
    let is_back = |peer: usize, id: &Uuid| stored.contains(id) && peers[peer].given_up.contains(id);
    for (peer, id, change) in &all {
        let is_stored = stored.contains(id);
        for letter in change.inserted.iter().filter(|c| !unsure.contains(c)) {
            let is_expected = is_stored && !removed.contains(letter);
            let is_there = places.contains_key(letter);
            // It can be in the other document
            assert!(
                is_there == is_expected || !is_stored || (is_there && is_back(*peer, id)),
                "{peer} typed {}, {is_there}",
                *letter as u32 & 0x7fff
            );
        }
        let format = formatted(nodes, *peer);
        for letter in change.formatted.iter().filter(|_| is_stored) {
            let is_there = places.contains_key(letter) && !unsure.contains(letter);
            assert!(
                !is_there || format.contains(letter),
                "{peer} formatted {letter:?}"
            );
        }
    }
    let back = all.iter().filter(|(peer, id, _)| is_back(*peer, id));
    let back: BTreeSet<_> = back.flat_map(|(_, _, c)| &c.inserted).collect();
    let sure = |c: &&char| !unsure.contains(c) && !back.contains(c);
    for letter in removed.iter().filter(sure) {
        assert!(!places.contains_key(letter), "{letter:?} was removed");
    }
    // What was typed after one that was given up doesn't know its letters any more
    let given_up = all
        .iter()
        .filter(|(peer, id, _)| peers[*peer].given_up.contains(id));
    unsure.extend(given_up.flat_map(|(_, _, c)| &c.inserted));
    for (a, b) in accepted.iter().flat_map(|(_, _, c)| &c.order) {
        if !unsure.contains(a)
            && !unsure.contains(b)
            && let (Some(first), Some(second)) = (places.get(a), places.get(b))
        {
            let show = |c: char| format!("{}.{}", typed_by(c), c as u32 & 0x7fff);
            let (a, b) = (show(*a), show(*b));
            assert!(first < second, "the order of {a} and {b} has changed");
        }
    }
}

impl Simulation {
    fn new(seed: u64) -> Simulation {
        let mut random = Random(seed, 0);
        let max_size = random.pick(&[300, 1000, 1 << 20]);
        let disk = Disk::default();
        let failure = disk.failure.clone();
        let has_login = random.chance(50);
        let keep = random.pick(&[None, Some(300), Some(2000), Some(8000)]);
        let mut server = start_server(disk, max_size, has_login, keep);

        let connection = server.connect();
        let session = random.uuid();
        let connect = ClientMessage::Connect {
            versions: (PROTOCOL_VERSION, PROTOCOL_VERSION),
            client: "setup".to_string(),
            token: "secret".to_string(),
            session,
            number: 1,
        };
        server.receive(connection, &connect.encode(1));
        let paths = &PATHS[..1 + random.below(PATHS.len())];
        let has_moves = random.chance(50);
        let has_removals = random.chance(30);
        let mut ids = vec![];
        for path in paths {
            let path = path.to_string();
            let mut document = Document::default();
            let text = |tx: &mut Transaction| {
                let first = tx.add_node(PARAGRAPH, ROOT)?;
                tx.set_attribute(first, TEXT, Text::new())
            };
            document.transact(text).unwrap();
            ids.push(document.get_or_assign_id().unwrap());
            let mut operations = vec![];
            let range = 0..document.num_operations();
            let journal = &document.journal;
            journal.write_operations(range, &mut operations).unwrap();
            let create = ClientMessage::Create { path, operations };
            server.receive(connection, &create.encode(2));
        }
        server.disconnect(connection);

        let latency = random.pick(&[20, 200, 2000]);
        let sync_delay = random.pick(&[1, 20, 500]);
        let peers = (0..CLIENTS).map(|i| {
            let token = match has_login {
                true => i.to_string(),
                false => "secret".to_string(),
            };
            let mut client = Client::new(&i.to_string(), &token, random.uuid());
            let documents: Vec<_> = paths.iter().map(|p| client.open(p)).collect();
            let path = random.pick(&["", "", "folder", "other", "folder2/folder", ".trash"]);
            let details = [Details::FILE, Details::KIND, Details::LAST_CHANGE]
                .map(|d| if random.chance(70) { d } else { Details::NONE });
            let details = details.into_iter().fold(Details::NONE, Details::or);
            let follow = (path, random.chance(70), details);
            Peer {
                folder: client.follow(follow.0, follow.1, follow.2),
                follow,
                client,
                made: vec![vec![]; documents.len()],
                selected: vec![None; documents.len()],
                views: RefCell::default(),
                documents,
                link: None,
                latency: random.time(latency),
                texts: BTreeMap::new(),
                undone: BTreeSet::new(),
                rejected: BTreeSet::new(),
                unclear: BTreeSet::new(),
                given_up: BTreeSet::new(),
                saved: vec![Document::default(); paths.len()],
                paths: PATHS.map(str::to_string).to_vec(),
                forgotten: BTreeSet::new(),
            }
        });
        let peers = peers.collect();
        let faults = random.pick(&[0, 1, 5, 30]);
        let random_count = random.pick(&[2, 10, 40]);
        let mut simulation = Simulation {
            random,
            now: 0,
            queue: BinaryHeap::new(),
            sequence: 0,
            server,
            failure,
            held: None,
            alarm: None,
            sync_delay,
            max_size,
            has_login,
            ids,
            has_removals,
            links: vec![],
            peers,
            faults,
            keep,
            statistics: Statistics::default(),
        };
        for i in 0..CLIENTS {
            let connect = simulation.random.time(END / 4);
            simulation.after(connect, What::Connect(i));
            let edit = simulation.random.time(END / 4);
            simulation.after(edit, What::Edit(i));
            for _ in 0..3 {
                let time = simulation.random.time(END);
                simulation.after(time, What::Save(i));
            }
            if faults > 0 && simulation.random.chance(30) {
                let time = simulation.random.time(END);
                simulation.after(time, What::Restart(i));
            }
        }
        if has_moves {
            for _ in 0..random_count {
                let time = END / 4 + simulation.random.time(END * 3 / 4);
                let i = simulation.random.below(CLIENTS);
                simulation.after(time, What::Move(i));
            }
        }
        if keep.is_some() {
            for _ in 0..5 {
                let time = simulation.random.time(END);
                simulation.after(time, What::Tick);
            }
        }
        for _ in 0..faults {
            let time = simulation.random.time(END);
            let what = if simulation.random.chance(70) {
                What::DiskFailure
            } else {
                What::Crash
            };
            simulation.after(time, what);
        }
        simulation
    }

    fn after(&mut self, delay: u64, what: What) {
        self.sequence += 1;
        let entry = (self.now + delay, self.sequence, what);
        self.queue.push(Reverse(entry));
    }

    fn run(mut self) -> Statistics {
        let mut steps = 0;
        while let Some(Reverse((time, _, what))) = self.queue.pop() {
            steps += 1;
            assert!(steps < 1_000_000, "it doesn't come to an end");
            self.now = time;
            self.handle(what);
        }
        self.check()
    }

    fn handle(&mut self, what: What) {
        self.server.set_time(START + self.now);
        match what {
            What::Edit(i) => {
                if self.now < END {
                    self.edit(i);
                    // Sometimes there are several edits before anything else happens
                    let delay = if self.random.chance(20) { 1 } else { 1500 };
                    let delay = self.random.time(delay);
                    self.after(delay, What::Edit(i));
                }
            }
            What::Connect(i) => {
                let link = self.links.len();
                self.links.push(Link {
                    client: i,
                    connection: None,
                    is_broken: false,
                    delivers_to_server: true,
                    delivers_to_client: true,
                    stuck_until: 0,
                    client_is_open: true,
                    server_is_open: true,
                    last_to_server: self.now,
                    last_to_client: self.now,
                });
                self.peers[i].link = Some(link);
                self.peers[i].client.connected();
                self.send(i);
                if self.faults > 0 && self.random.chance(80) {
                    let time = self.random.time(END / 2);
                    self.after(time, What::Break(link));
                }
                if self.has_login && self.random.chance(30) {
                    let time = self.random.time(END / 2);
                    self.after(time, What::Expire(link));
                }
            }
            What::ToServer(link, bytes) => {
                let state = &mut self.links[link];
                if self.now < state.stuck_until {
                    let delay = state.stuck_until - self.now;
                    self.after(delay, What::ToServer(link, bytes));
                } else if state.server_is_open && (!state.is_broken || state.delivers_to_server) {
                    let connection = *state
                        .connection
                        .get_or_insert_with(|| self.server.connect());
                    let actions = self.server.receive(connection, &bytes);
                    self.hold(actions);
                }
            }
            What::Checked(link, token) => {
                let state = &self.links[link];
                if state.server_is_open
                    && let Some(connection) = state.connection
                {
                    let is_possible = self.now >= END || self.random.chance(90);
                    let result = match is_possible {
                        true => Ok(Person {
                            groups: vec![],
                            id: token.clone(),
                            name: token,
                        }),
                        false => Err(RemoteError::new(ErrorCode::TryLater, "try again")),
                    };
                    let actions = self.server.checked(connection, result);
                    self.hold(actions);
                }
            }
            What::Expire(link) => {
                let state = &self.links[link];
                if self.now < END
                    && state.server_is_open
                    && let Some(connection) = state.connection
                {
                    let actions = self.server.expire(connection);
                    self.hold(actions);
                }
            }
            What::ToClient(link, bytes) => {
                let state = &self.links[link];
                if state.client_is_open && (!state.is_broken || state.delivers_to_client) {
                    self.receive(link, &bytes);
                }
            }
            What::Break(link) => {
                if self.now < END && !self.links[link].is_broken {
                    self.break_link(link);
                }
            }
            What::ClientNotices(link) => self.close_client(link),
            What::ServerNotices(link) => {
                let state = &mut self.links[link];
                if std::mem::take(&mut state.server_is_open)
                    && let Some(connection) = state.connection
                {
                    let actions = self.server.disconnect(connection);
                    self.hold(actions);
                }
            }
            What::Tick => {
                let actions = self.server.tick();
                self.hold(actions);
            }
            What::Save(i) => {
                let peer = &mut self.peers[i];
                for (document, saved) in peer.documents.iter().zip(&mut peer.saved) {
                    let replica = peer.client.replica(*document).unwrap();
                    if !replica.is_received_again() {
                        *saved = replica.confirmed().clone();
                    }
                }
            }
            What::Restart(i) => self.restart(i),
            What::Move(i) => self.move_something(i),
            What::Decide(i, d) => {
                let peer = &mut self.peers[i];
                let document = peer.documents[d];
                let replica = peer.client.replica(document).unwrap();
                let count = replica.unclear();
                let first = |client: &Client| -> Vec<Uuid> {
                    let drafts = client.replica(document).unwrap().drafts().take(count);
                    drafts.map(|d| d.info.id.unwrap()).collect()
                };
                let old = first(&peer.client);
                self.statistics.unclear += count as u64;
                peer.unclear.extend(&old);
                if self.random.chance(50) {
                    let made = &mut peer.made[d];
                    let before = view(peer.client.replica(document).unwrap().nodes());
                    peer.client.send_again(document);
                    let after = view(peer.client.replica(document).unwrap().nodes());
                    // One may have been too large
                    let mut new = vec![];
                    while let Some(event) = peer.client.next_event() {
                        if let Event::Rejected { draft, .. } = event {
                            new.push(draft.info.id.unwrap());
                            peer.rejected.insert(draft.info.id.unwrap());
                        }
                    }
                    if new.is_empty() {
                        check_same(&before, &after, &format!("client {i} sends again"));
                    }
                    new.extend(first(&peer.client));
                    for (old, new) in old.iter().zip(new) {
                        assert_ne!(*old, new);
                        let position = made.iter().position(|id| id == old).unwrap();
                        made.insert(position + 1, new);
                    }
                } else {
                    peer.client.discard_unclear(document);
                }
                self.events(i);
                self.send(i);
            }
            What::Sync => {
                // There may have been a crash since
                if let Some(mut actions) = self.held.take() {
                    actions.extend(self.server.tell());
                    self.set_alarm();
                    let actions = self.server.sync(actions);
                    self.perform(actions);
                }
            }
            What::Tell => {
                self.alarm = None;
                self.hold(vec![]);
            }
            What::DiskFailure => {
                if self.now < END {
                    self.failure.set(Some(self.random.below(101)));
                }
            }
            What::Crash => {
                if self.now < END {
                    let mut disk = self.server.storage().clone();
                    disk.lose(self.random.below(101));
                    self.held = None;
                    self.server = start_server(disk, self.max_size, self.has_login, self.keep);
                    self.server.set_time(START + self.now);
                    for link in 0..self.links.len() {
                        self.links[link].server_is_open = false;
                        if !self.links[link].is_broken {
                            self.break_link(link);
                        }
                    }
                }
            }
        }
    }

    /// There is an answer later, when nothing else happens
    fn set_alarm(&mut self) {
        if let Some(time) = self.server.next_time()
            && self.alarm.is_none()
        {
            let time = (time - START).max(self.now);
            self.alarm = Some(time);
            self.after(time - self.now, What::Tell);
        }
    }

    fn break_link(&mut self, link: usize) {
        let state = &mut self.links[link];
        state.is_broken = true;
        state.delivers_to_server = self.random.chance(50);
        state.delivers_to_client = self.random.chance(50);
        if self.random.chance(50) {
            state.stuck_until = self.now + self.random.time(10_000);
        }
        let client = self.random.time(2000);
        self.after(client, What::ClientNotices(link));
        // It can take a server very long to notice that a client is gone
        let server = self.random.time(20_000);
        self.after(server, What::ServerNotices(link));
    }

    /// The program of a client is killed, and continues with what it has stored. That is all changes, but maybe an older
    /// document, or none.
    fn restart(&mut self, i: usize) {
        self.statistics.restarts += 1;
        let peer = &self.peers[i];
        let mut client = Client::resume(
            &i.to_string(),
            &if self.has_login {
                i.to_string()
            } else {
                "secret".to_string()
            },
            peer.client.session(),
            peer.client.connections(),
        );
        let mut documents = vec![];
        let mut forgotten = peer.forgotten.clone();
        for (d, document) in peer.documents.iter().enumerate() {
            let replica = peer.client.replica(*document).unwrap();
            let mut unconfirmed = replica.unconfirmed();
            if peer.client.status(*document) == Some(Status::Live) && unconfirmed.unclear == 0 {
                unconfirmed.sent = unconfirmed.drafts.len();
            }
            let saved = match self.random.below(3) {
                0 => Document::default(),
                1 if !replica.is_received_again() => replica.confirmed().clone(),
                _ => peer.saved[d].clone(),
            };
            let replica = Replica::resume(self.random.uuid(), saved, unconfirmed);
            if replica.document_id().is_none() {
                forgotten.insert(d);
            }
            // Somebody may use an old address
            let path = match self.random.chance(50) && replica.document_id().is_some() {
                true => PATHS[d],
                false => peer.client.path(*document).unwrap(),
            };
            documents.push(client.open_replica(path, replica));
        }
        if let Some(link) = peer.link {
            if !self.links[link].is_broken {
                self.break_link(link);
            }
            self.close_client(link);
        }
        let peer = &mut self.peers[i];
        let (path, below, details) = peer.follow;
        peer.folder = client.follow(path, below, details);
        peer.client = client;
        peer.forgotten = forgotten;
        peer.documents = documents;
        // The ids may have been aliases
        peer.selected.fill(None);
    }

    /// It doesn't matter whether this is possible, nor whether the answer arrives
    fn move_something(&mut self, i: usize) {
        if self.now >= END {
            return;
        }
        let d = self.random.below(self.ids.len());
        let everybody_knows = self.peers.iter().all(|peer| {
            let replica = |d: &DocumentId| peer.client.replica(*d).unwrap();
            peer.documents
                .iter()
                .all(|d| replica(d).document_id().is_some())
        });
        // Those who only know an address get what is there now, which can be the other document
        if !everybody_knows {
            return self.after(500, What::Move(i));
        }
        let paths = [
            "a.binc",
            "folder/b.binc",
            "folder/c.binc",
            "other/a.binc",
            "x",
            "folder",
        ];
        let mut new = self.random.pick(&paths).to_string();
        let kind = self.random.below(10);
        let peer = &mut self.peers[i];
        let path = match self.random.chance(20) {
            true => peer.paths[self.random.below(peer.paths.len())].clone(),
            false => peer.client.path(peer.documents[d]).unwrap().to_string(),
        };
        let id = self.random.chance(70).then_some(self.ids[d]);
        let is_in_trash = is_in_trash(&path);
        let folder = path.rsplit_once('/').map(|(folder, _)| folder.to_string());
        match kind {
            0..=2 => _ = peer.client.move_to(&path, id, &new),
            3 => {
                if let Some(folder) = folder {
                    if self.random.chance(50) {
                        new = "folder2/folder".to_string();
                    }
                    peer.client.move_to(&folder, None, &new);
                }
            }
            4..=5 if !is_in_trash || self.has_removals => _ = peer.client.delete(&path, id),
            6 if !is_in_trash => {
                if let Some(folder) = folder {
                    peer.client.delete(&folder, None);
                }
            }
            7 => {
                peer.client.create(&new, &mut Document::default()).unwrap();
            }
            _ => _ = peer.client.move_to(&path, id, PATHS[d]),
        }
        self.events(i);
        self.send(i);
    }

    fn close_client(&mut self, link: usize) {
        if std::mem::take(&mut self.links[link].client_is_open) {
            let i = self.links[link].client;
            self.peers[i].link = None;
            self.peers[i].client.disconnected();
            let delay = self.random.time(2000);
            self.after(delay, What::Connect(i));
        }
    }

    /// Send what a client has to send. If the connection is broken, it gets lost.
    fn send(&mut self, i: usize) {
        while let Some(bytes) = self.peers[i].client.next_message() {
            let Some(link) = self.peers[i].link else {
                panic!("a message without a connection");
            };
            let latency = self.random.time(self.peers[i].latency);
            let state = &mut self.links[link];
            if !state.is_broken {
                state.last_to_server = state.last_to_server.max(self.now + latency);
                let delay = state.last_to_server - self.now;
                self.after(delay, What::ToServer(link, bytes));
            }
        }
    }

    /// The server handles several messages before it stores the changes and answers
    fn hold(&mut self, actions: Vec<Action>) {
        if self.held.is_none() {
            let delay = self.random.time(self.sync_delay);
            self.after(delay, What::Sync);
        }
        self.held.get_or_insert_default().extend(actions);
    }

    /// Do what the server wants
    fn perform(&mut self, actions: Vec<Action>) {
        for action in actions {
            let (Action::Send(connection, _)
            | Action::Close(connection)
            | Action::Check(connection, _)) = action;
            let mut links = self.links.iter();
            let link = links.rposition(|l| l.server_is_open && l.connection == Some(connection));
            // It may have been closed after this was decided
            let Some(link) = link else {
                continue;
            };
            let latency = self
                .random
                .time(self.peers[self.links[link].client].latency);
            if let Action::Check(_, token) = action {
                // The provider can be slower than everything else
                let delay = self.random.time(5000);
                self.after(delay, What::Checked(link, token));
                continue;
            }
            let state = &mut self.links[link];
            state.last_to_client = state.last_to_client.max(self.now + latency);
            let delay = state.last_to_client - self.now;
            match action {
                Action::Send(_, bytes) => {
                    if !state.is_broken {
                        self.after(delay, What::ToClient(link, bytes));
                    }
                }
                Action::Close(_) => {
                    state.server_is_open = false;
                    self.after(delay, What::ClientNotices(link));
                }
                Action::Check(..) => {}
            }
        }
    }

    fn receive(&mut self, link: usize, bytes: &[u8]) {
        let i = self.links[link].client;
        let state = |peer: &Peer| -> Vec<_> {
            let replica = |d: &DocumentId| peer.client.replica(*d).unwrap();
            let state = |d| {
                let replica = replica(d);
                let status = peer.client.status(*d);
                let drafts = replica.drafts().len();
                (status, drafts, replica.revision(), peer.view(*d))
            };
            peer.documents.iter().map(state).collect()
        };
        let before = state(&self.peers[i]);
        let cursors = |peer: &Peer| -> Vec<_> {
            let replicas = peer
                .documents
                .iter()
                .map(|d| peer.client.replica(*d).unwrap());
            replicas.map(cursor).collect()
        };
        let cursors_before = cursors(&self.peers[i]);
        // Not possible after what the client knew, so the user went on without them
        let given_up = |peer: &Peer| -> BTreeSet<Uuid> {
            let replicas = peer
                .documents
                .iter()
                .filter_map(|d| peer.client.replica(*d));
            let drafts = replicas.flat_map(|r| r.drafts());
            let drafts = drafts.filter(|d| d.known.is_none());
            drafts.filter_map(|d| d.info.id).collect()
        };
        let given_up_before = given_up(&self.peers[i]);
        // Those that were removed and came back, both by changes that the server may reject
        let restored: BTreeSet<char> = {
            let peer = &self.peers[i];
            let documents = peer.documents.iter();
            let replicas = documents.filter_map(|d| peer.client.replica(*d));
            let restored = replicas.flat_map(|r| {
                let confirmed = letters(&r.confirmed().nodes);
                let operations = r.drafts().flat_map(|d| &d.operations);
                let inserted = operations.filter_map(|o| match o {
                    Operation::SpliceText { insert, .. } => Some(insert.chars()),
                    _ => None,
                });
                let inserted = inserted.flatten().filter(move |c| confirmed.contains(c));
                inserted.collect::<Vec<_>>()
            });
            restored.collect()
        };
        // As if there were a bug that makes the copies different
        let mut bytes = bytes.to_vec();
        if self.faults > 0
            && self.now < END
            && before.iter().all(|s| s.0 == Some(Status::Live))
            && self.random.chance(1)
            && let Ok((request, Some(mut message))) = ServerMessage::decode(&bytes)
            && let ServerMessage::Appended { hash, .. } = &mut message
        {
            hash[0] ^= 1;
            bytes = message.encode(request);
        }
        let result = self.peers[i].client.receive(&bytes);
        let after = state(&self.peers[i]);
        let is_too_large = self.events(i);

        // The cursor stays behind the same letter, unless that was removed, even if it came back at once
        let has_removed = |(d, before): (&DocumentId, &(_, _, usize, _))| {
            let replica = self.peers[i].client.replica(*d).unwrap();
            let operations = replica.confirmed().journal.operations().iter();
            operations
                .skip(before.2)
                .any(|o| matches!(o, Operation::SpliceText { remove: 1.., .. }))
        };
        let documents = self.peers[i].documents.iter();
        let has_removed = documents.zip(&before).any(has_removed);
        // Otherwise, what was received before isn't in the view yet
        let is_live = before.iter().all(|s| s.0 == Some(Status::Live));
        let given_up_now = given_up(&self.peers[i]);
        let is_same = given_up_now.is_subset(&given_up_before);
        self.peers[i].given_up.extend(given_up_now);
        let cursors = cursors_before.into_iter().zip(cursors(&self.peers[i]));
        for (before, (after, letters)) in cursors.map(|(b, a)| (b.0, a)) {
            if let (Some(before), Some(after)) = (before, after)
                && letters.contains(&before)
                && !restored.contains(&before)
                && !has_removed
                && is_live
                && is_same
            {
                assert_eq!(before, after, "client {i} at {}", self.now);
            }
        }

        // As long as nobody else changes anything, the user sees no difference when the server answers,
        // whether it accepts the changes or not
        for (d, (before, after)) in before.iter().zip(&after).enumerate() {
            if before.0 != Some(Status::Live) || after.0 != Some(Status::Live) || is_too_large {
                continue;
            }
            let replica = self.peers[i].client.replica(self.peers[i].documents[d]);
            let journal = &replica.unwrap().confirmed().journal;
            let is_own = |t: std::ops::Range<usize>| match &journal.operations()[t.start] {
                // The server can still accept one that was given up, after a change by somebody else that made
                // it possible again. Then the user sees it again.
                Operation::Transaction { info, .. } | Operation::Snapshot { info } => {
                    info.id.is_some_and(|id| {
                        self.peers[i].made[d].contains(&id) && !given_up_before.contains(&id)
                    })
                }
                Operation::Checkpoint { .. } => true,
                _ => false,
            };
            if journal.transactions_from(before.2).all(is_own) {
                check_same(&before.3, &after.3, &format!("client {i} at {}", self.now));
            }
        }

        match result {
            Ok(()) => {
                self.send(i);
                // Editing also has to work while only a part has been received
                let documents = &self.peers[i].documents;
                let status = |d: &DocumentId| self.peers[i].client.status(*d);
                let is_opening = documents.iter().any(|d| status(d) == Some(Status::Opening));
                if is_opening && self.now < END && self.random.chance(20) {
                    self.edit(i);
                }
            }
            Err(ConnectionError::Refused(e))
                if matches!(
                    e.code,
                    ErrorCode::Storage | ErrorCode::Token | ErrorCode::TryLater
                ) =>
            {
                self.close_client(link);
            }
            Err(e) => panic!("client {i} at {}: {e}", self.now),
        }
    }

    /// Returns whether a change was too large to be sent, which is only found out when it is tried
    fn events(&mut self, i: usize) -> bool {
        let mut is_too_large = false;
        while let Some(event) = self.peers[i].client.next_event() {
            match event {
                Event::Rejected { draft, reason, .. } => {
                    is_too_large |= reason.contains("too large for the server");
                    let is_old = reason.contains("inserted or removed elements");
                    self.statistics.old_positions += u64::from(is_old);
                    let is_new = self.peers[i].rejected.insert(draft.info.id.unwrap());
                    assert!(is_new, "rejected twice");
                }
                Event::Failed { document, error } => {
                    let mut documents = self.peers[i].documents.iter();
                    let d = documents.position(|d| *d == document).unwrap();
                    let disk = self.server.storage();
                    assert_eq!(error.code, ErrorCode::NotFound, "{error}");
                    let is_gone = disk.gone.iter().any(|f| f.id() == self.ids[d]);
                    assert!(
                        is_gone,
                        "client {i} can't find {d} at {}: {:?} {:?}",
                        self.now,
                        disk.files.keys(),
                        disk.moves
                    );
                }
                Event::Moved(document) => {
                    let peer = &mut self.peers[i];
                    let path = peer.client.path(document).unwrap().to_string();
                    if !peer.paths.contains(&path) {
                        peer.paths.push(path);
                    }
                    self.statistics.moves += 1;
                }
                Event::Unclear(id) => {
                    let mut documents = self.peers[i].documents.iter();
                    let d = documents.position(|d| *d == id).unwrap();
                    let delay = self.random.time(5000);
                    self.after(delay, What::Decide(i, d));
                }
                _ => {}
            }
        }
        is_too_large
    }

    fn edit(&mut self, i: usize) {
        let d = self.random.below(self.peers[i].documents.len());
        let document = self.peers[i].documents[d];
        let peer = &mut self.peers[i];
        let client = &mut peer.client;
        let random = &mut self.random;
        if random.chance(20) {
            let nodes: Vec<_> = client.replica(document).unwrap().nodes().nodes().collect();
            let nodes = (0..random.below(3)).map(|_| nodes[random.below(nodes.len())].id);
            let nodes: Vec<_> = nodes.collect();
            peer.selected[d] = Some(nodes.clone());
            let name = format!("{i}");
            let presence = Presence {
                name,
                nodes,
                selection: None,
            };
            client.set_presence(document, presence);
        }
        if random.chance(20) {
            let nodes = client.replica(document).unwrap().nodes();
            let attribute = nodes.attribute_names.get_index(TEXT);
            let paragraphs = paragraphs(nodes);
            let mut place = || {
                let (id, text) = paragraphs.get(random.below(paragraphs.len().max(1)))?;
                let letters: Vec<_> = text.to_string().chars().collect();
                let count = random.below(letters.len() + 1);
                Some(TextPosition {
                    text: TextId::attribute(*id, attribute?),
                    at: letters[..count].iter().map(|c| c.len_utf8()).sum(),
                })
            };
            let (anchor, head) = (place(), place());
            let selection = match random.chance(50) {
                true => head.map(Selection::cursor),
                false => anchor
                    .zip(head)
                    .map(|(anchor, head)| Selection { anchor, head }),
            };
            client.set_selection(document, selection);
        }
        let before = client.replica(document).unwrap().snapshot();
        let action = random.below(21);
        match action {
            20 => {
                let before = view(client.replica(document).unwrap().nodes());
                let info = TransactionInfo::default();
                client.add_snapshot(document, info).unwrap();
                let replica = client.replica(document).unwrap();
                assert_eq!(before, view(replica.nodes()));
                assert!(!replica.has_changed_since_snapshot());
            }
            0..=1 => {
                let before = client.replica(document).unwrap().snapshot();
                client.undo(document);
                let after = client.replica(document).unwrap().nodes();
                check_undo(&before, after, i, self.now);
            }
            2 => client.redo(document),
            3 => {
                let before = view(client.replica(document).unwrap().nodes());
                let result: Result<(), Error> =
                    client.transact(document, TransactionInfo::default(), |tx| {
                        let _ = edit(tx, random, i);
                        let _ = edit(tx, random, i);
                        Err(io::Error::other("changed my mind").into())
                    });
                assert!(result.is_err());
                assert_eq!(before, view(client.replica(document).unwrap().nodes()));
            }
            n => {
                let count = if n < 12 { 1 } else { 1 + random.below(4) };
                let message = if n < 16 { "" } else { "with a message" };
                let info = TransactionInfo {
                    message: message.to_string(),
                    ..Default::default()
                };
                let result = client.transact(document, info, |tx| {
                    for _ in 0..count {
                        // Some edits are not possible, and change nothing
                        let _ = edit(tx, random, i);
                    }
                    Ok(())
                });
                result.unwrap();
            }
        }
        // Not only what is still a draft, because one may have been too large
        let mut rejected = vec![];
        while let Some(event) = client.next_event() {
            if let Event::Rejected { draft, .. } = event {
                rejected.push(draft.info.id.unwrap());
            }
        }
        let drafts = client.replica(document).unwrap().drafts();
        let drafts: Vec<Uuid> = drafts.map(|d| d.info.id.unwrap()).collect();
        let after = client.replica(document).unwrap().nodes();
        let change = TextChange::new(&before, after, i);
        let peer = &mut self.peers[i];
        if action <= 2 {
            let changed = [&change.inserted, &change.removed, &change.formatted];
            peer.undone.extend(changed.into_iter().flatten());
        } else if let Some(id) = drafts.last().filter(|_| rejected.is_empty()) {
            // A letter can be added to the last one
            peer.texts.entry(*id).or_default().add(change);
        } else {
            // One that was too large, so nothing can be said about it
            let changed = [&change.inserted, &change.removed, &change.formatted];
            peer.undone.extend(changed.into_iter().flatten());
        }
        for id in rejected.iter().chain(&drafts) {
            if !peer.made[d].contains(id) {
                peer.made[d].push(*id);
            }
        }
        peer.rejected.extend(rejected);
        self.send(i);
    }

    /// In the end, everyone knows what the others have selected
    fn check_people(&mut self) {
        for id in &self.ids {
            // Somebody whose document is gone may have found another one at the old path, and have that open twice
            let mut open = vec![];
            for (i, peer) in self.peers.iter().enumerate() {
                for (document, selected) in peer.documents.iter().zip(&peer.selected) {
                    let replica = peer.client.replica(*document).unwrap();
                    let status = peer.client.status(*document);
                    if status != Some(Status::Live) || replica.document_id() != Some(*id) {
                        continue;
                    }
                    let nodes = replica.nodes();
                    let selected = selected.as_ref().map(|selected| {
                        let ids = selected.iter().map(|id| nodes.resolve(*id));
                        let ids = ids.filter(|id| nodes.exists(*id) && id.index() < FIRST_ALIAS);
                        ids.collect::<Vec<_>>()
                    });
                    let selection = replica.confirmed_selection();
                    open.push((i, *document, selected, selection));
                }
            }
            let sorted = |mut people: Vec<Presence>| {
                let key = |p: &Presence| {
                    (
                        p.name.clone(),
                        p.nodes.clone(),
                        p.selection.map(|s| format!("{s:?}")),
                    )
                };
                people.sort_by_key(key);
                people
            };
            for (i, document, selected, _) in &open {
                let people = self.peers[*i].client.people(*document).unwrap();
                let others = open.iter().filter(|(j, d, ..)| (j, d) != (i, document));
                let others = others.filter(|_| selected.is_some());
                let expected = others.filter_map(|(j, _, nodes, selection)| {
                    let (name, nodes) = (j.to_string(), nodes.clone()?);
                    let replica = self.peers[*i].client.replica(*document).unwrap();
                    let selection = selection.and_then(|s| replica.selection_in_view(s));
                    Some(Presence {
                        name,
                        nodes,
                        selection,
                    })
                });
                assert_eq!(
                    sorted(people.values().cloned().collect()),
                    sorted(expected.collect()),
                    "client {i} sees other people"
                );
            }
        }
    }

    /// In the end, everyone knows what is in the folder that they follow
    fn check_folders(&self) {
        let disk = self.server.storage();
        for (i, peer) in self.peers.iter().enumerate() {
            let (path, below, details) = peer.follow;
            let known = peer.client.folder(peer.folder).unwrap();
            let expected = disk.entries(path, below, details);
            let names: BTreeSet<_> = expected.iter().map(|e| &e.name).collect();
            for entry in &expected {
                let context = format!("client {i} has something else in {path:?}");
                assert_eq!(known.get(&entry.name), Some(entry), "{context}");
            }
            // This disk has no empty folders, and doesn't tell when they have gone
            let others = known.values().filter(|e| !names.contains(&e.name));
            for entry in others {
                assert!(entry.is_directory, "client {i} still has {}", entry.name);
            }
        }
    }

    fn check(mut self) -> Statistics {
        self.check_people();
        self.check_folders();
        let mut statistics = Statistics {
            connections: self.links.len() as u64,
            ..self.statistics
        };
        let disk = self.server.storage();
        let files = disk.files.iter().map(|(path, file)| (Some(path), file));
        let files = files.chain(disk.gone.iter().map(|file| (None, file)));
        let mut checked = BTreeSet::new();
        for (path, stored_file) in files {
            // Others were only put in the way
            let Some(d) = self.ids.iter().position(|id| *id == stored_file.id()) else {
                continue;
            };
            assert!(checked.insert(d), "there are two");
            statistics.in_trash += u64::from(path.is_some_and(|p| is_in_trash(p)));
            statistics.gone += u64::from(path.is_none());
            let file = &stored_file.data;
            let loaded = Document::load(&mut file.as_slice()).unwrap();
            // Nobody may have opened it since a crash
            assert!(loaded.problem.is_none() || path.is_none());
            let stored = loaded.document;
            let tree = view(&stored.nodes);
            statistics.operations += stored.num_operations() as u64;
            let is_checkpoint = |o: &&Operation| matches!(o, Operation::Checkpoint { .. });
            let operations = stored.journal.operations().iter();
            statistics.checkpoints += operations.filter(is_checkpoint).count() as u64;
            let is_snapshot = |o: &&Operation| matches!(o, Operation::Snapshot { .. });
            let operations = stored.journal.operations().iter();
            statistics.snapshots += operations.filter(is_snapshot).count() as u64;
            statistics.comments += stored.nodes.comments().count() as u64;
            for operation in stored.journal.operations() {
                if let Operation::AddComment { author, text, .. } = operation
                    // Those that were removed have nothing left after compaction
                    && !author.is_empty()
                    && !text.is_empty()
                {
                    assert!(text.starts_with(&format!("{author}/")));
                }
            }
            // Everything that was ever stored
            let mut all = stored_file.removed.clone();
            all.extend(self::stored(file));
            let ids: Vec<_> = all.iter().map(|(id, _)| *id).collect();
            let authors: BTreeMap<_, _> = all.into_iter().collect();
            statistics.compactions += u64::from(stored.journal.beginning() > 0);

            check_letters(&stored.nodes, &self.peers, &ids);
            for (i, peer) in self.peers.iter_mut().enumerate() {
                let document = peer.documents[d];
                let replica = peer.client.replica(document).unwrap();
                // Those who had nothing to lose have got another one that is there now, and changed that
                if replica.document_id() != Some(self.ids[d]) {
                    assert!(path.is_none() || peer.forgotten.contains(&d), "client {i}");
                    continue;
                }
                // If the document is gone, changes that are not stored are still here
                let mut left: Vec<Uuid> = vec![];
                match path {
                    Some(path) => {
                        assert_eq!(peer.client.status(document), Some(Status::Live));
                        assert_eq!(peer.client.path(document), Some(path.as_str()));
                        assert_eq!(replica.drafts().len(), 0, "client {i} has something left");
                        let mut copy = vec![];
                        replica.confirmed().write(&mut copy).unwrap();
                        assert!(copy == *file, "client {i} has another document");
                        check_same(&view(replica.nodes()), &tree, &format!("client {i}"));
                    }
                    None => {
                        assert_eq!(peer.client.status(document), Some(Status::Failed));
                        let drafts = replica.drafts().filter_map(|d| d.info.id);
                        // The answer may have got lost
                        left.extend(drafts.filter(|id| !ids.contains(id)));
                    }
                }

                // Everything is stored once and in order, unless the user was told that it isn't
                let made = &peer.made[d];
                let is_clear = |id: &&Uuid| !peer.unclear.contains(id);
                let own: Vec<_> = ids.iter().filter(|id| made.contains(id)).collect();
                let expected = made.iter().filter(|id| !peer.rejected.contains(id));
                let own_or_left = own.iter().copied().chain(&left);
                assert_eq!(
                    own_or_left.filter(is_clear).collect::<Vec<_>>(),
                    expected.filter(is_clear).collect::<Vec<_>>(),
                    "client {i}"
                );
                assert_eq!(own.iter().collect::<BTreeSet<_>>().len(), own.len());
                let author = match self.has_login {
                    true => i.to_string(),
                    false => String::new(),
                };
                assert!(own.iter().all(|id| authors[id] == author));
                statistics.made += made.len() as u64;
                let rejected = made.iter().filter(|id| peer.rejected.contains(id));
                statistics.rejected += rejected.count() as u64;
            }
        }
        assert_eq!(checked.len(), self.ids.len(), "a document is lost");
        statistics
    }
}

#[test]
fn clients_converge() {
    let number = |name| std::env::var(name).ok().map(|s| s.parse::<u64>().unwrap());
    if let Some(seed) = number("BINC_SEED") {
        Simulation::new(seed).run();
        return;
    }

    let count = number("BINC_SEEDS").unwrap_or(100);
    let next = AtomicU64::new(0);
    let total = Mutex::new(Statistics::default());
    let failed = Mutex::new(vec![]);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= count || failed.lock().unwrap().len() >= 5 {
                        break;
                    }
                    let result = std::panic::catch_unwind(|| Simulation::new(seed).run());
                    match result {
                        Ok(s) => {
                            let mut total = total.lock().unwrap();
                            total.made += s.made;
                            total.rejected += s.rejected;
                            total.connections += s.connections;
                            total.operations += s.operations;
                            total.checkpoints += s.checkpoints;
                            total.snapshots += s.snapshots;
                            total.comments += s.comments;
                            total.compactions += s.compactions;
                            total.unclear += s.unclear;
                            total.restarts += s.restarts;
                            total.old_positions += s.old_positions;
                            total.moves += s.moves;
                            total.in_trash += s.in_trash;
                            total.gone += s.gone;
                        }
                        Err(_) => failed.lock().unwrap().push(seed),
                    }
                }
            });
        }
    });
    let total = total.into_inner().unwrap();
    println!(
        "{count} seeds: {} transactions, {} rejected, {} connections, {} operations, {} checkpoints, {} snapshots, {} comments, {} compacted documents, {} unclear, {} restarts, {} old positions, {} moves seen, {} documents in the trash, {} gone",
        total.made,
        total.rejected,
        total.connections,
        total.operations,
        total.checkpoints,
        total.snapshots,
        total.comments,
        total.compactions,
        total.unclear,
        total.restarts,
        total.old_positions,
        total.moves,
        total.in_trash,
        total.gone
    );
    let mut failed = failed.into_inner().unwrap();
    failed.sort();
    assert!(
        failed.is_empty(),
        "failed with these seeds, which can be repeated with BINC_SEED: {failed:?}"
    );
}
