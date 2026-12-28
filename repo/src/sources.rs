//! Sources (SP17): other documents that a document refers to, which are only read here

use crate::events::Event;
#[cfg(not(target_arch = "wasm32"))]
use crate::file::canonical;
use crate::handle::{Repo, parse_url};
use crate::{DocHandle, Error, Location, View};
use binc::document::Document;
use binc::error::InvalidOperation;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::source::Source;
use binc_protocol::url::{DocumentUrl, decode_path, encode_path};
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};
#[cfg(not(target_arch = "wasm32"))]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
use uuid::Uuid;

/// Where the source of a document is, see `DocHandle::source_place`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcePlace {
    pub target: SourceTarget,
    /// Whether it is on another server than the document, or for a file, neither in the same folder nor below it. Whoever
    /// has it can see who opens it, so the user has to allow that.
    pub is_elsewhere: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceTarget {
    File(PathBuf),
    Server(DocumentUrl),
}

/// The path or the address
impl Display for SourceTarget {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceTarget::File(path) => write!(f, "{}", path.display()),
            SourceTarget::Server(url) => write!(f, "{url}"),
        }
    }
}

impl SourceTarget {
    /// Read what `Display` wrote: an address, or the whole path of a file
    pub fn parse(text: &str) -> Option<SourceTarget> {
        match text.contains("://") {
            true => parse_url(text).ok().map(SourceTarget::Server),
            false => {
                let path = Path::new(text);
                path.is_absolute().then(|| SourceTarget::File(path.into()))
            }
        }
    }
}

impl Location {
    /// The same place for other documents. `None` if it is only in memory.
    pub fn target(&self) -> Option<SourceTarget> {
        match self {
            Location::Memory => None,
            Location::File(path) => Some(SourceTarget::File(path.clone())),
            Location::Server { url, .. } => parse_url(url).ok().map(SourceTarget::Server),
        }
    }
}

fn invalid(reason: &str) -> Error {
    Error::Address(format!("the address of the source is not valid: {reason}"))
}

/// Find the way from a folder, which is given by its parts, to a relative address
fn follow(mut folder: Vec<String>, address: &str) -> Result<Vec<String>, Error> {
    if address.contains(['?', '#']) {
        return Err(invalid("'?' and '#' have to be percent-encoded"));
    }
    for part in address.split('/') {
        let part = decode_path(part).ok_or_else(|| invalid("wrong percent-encoding"))?;
        match part.as_str() {
            // Also for an address that starts with a slash, which would mean different things in files and on servers
            "" => return Err(invalid("a name is empty")),
            "." => {}
            ".." => {
                let parent = folder.pop();
                parent.ok_or_else(|| invalid("it leads out of the server"))?;
            }
            // On Windows, the others could lead anywhere
            _ if part.contains(['/', '\0']) || (cfg!(windows) && part.contains(['\\', ':'])) => {
                return Err(invalid("a name has a character that is not allowed"));
            }
            _ => folder.push(part),
        }
    }
    Ok(folder)
}

fn parts(path: &str) -> Vec<String> {
    let parts = path.split('/').filter(|part| !part.is_empty());
    parts.map(str::to_string).collect()
}

/// The way from the folder of a document to another one. Both are without `..`.
fn relative(from: &[String], to: &[String]) -> String {
    let folder = &from[..from.len().saturating_sub(1)];
    let common = folder.iter().zip(to).take_while(|(a, b)| a == b).count();
    // The last part is the document itself
    let common = common.min(to.len().saturating_sub(1));
    let up = std::iter::repeat_n("..".to_string(), folder.len() - common);
    let down = to[common..].iter().map(|part| encode_path(part));
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// Where an address leads from the place of a document
fn find(document: &Location, address: &str) -> Result<SourcePlace, Error> {
    if address.is_empty() {
        return Err(invalid("there is none"));
    }
    let elsewhere = |target| SourcePlace {
        target,
        is_elsewhere: true,
    };
    if address.contains("://") {
        let target = parse_url(address)?;
        return Ok(match document {
            Location::Server { url, .. } => SourcePlace {
                is_elsewhere: parse_url(url)?.server() != target.server(),
                target: SourceTarget::Server(target),
            },
            _ => elsewhere(SourceTarget::Server(target)),
        });
    }
    match document {
        Location::Memory => Err(invalid("it starts at the document, which is not saved yet")),
        Location::Server { url, .. } => {
            // What is in the trash still has the sources that it had before
            let url = parse_url(url)?.without_trash();
            let mut folder = parts(&url.path);
            folder.pop();
            let path = follow(folder, address)?.join("/");
            Ok(SourcePlace {
                target: SourceTarget::Server(DocumentUrl { path, ..url }),
                is_elsewhere: false,
            })
        }
        Location::File(path) => find_file(path, address),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn find_file(document: &Path, address: &str) -> Result<SourcePlace, Error> {
    let folder = document.parent().ok_or_else(|| invalid("no folder"))?;
    let mut path = folder.to_path_buf();
    // One part at a time, because a name in the path of the document may not be text
    for part in address.split('/') {
        if follow(vec![String::new()], part)?.is_empty() {
            path.pop();
        } else if let [_, name] = &follow(vec![String::new()], part)?[..] {
            path.push(name);
        }
    }
    // A link can also lead elsewhere. If there is no such folder, nothing can be opened anyway.
    let path = canonical(&path).unwrap_or(path);
    Ok(SourcePlace {
        is_elsewhere: !path.starts_with(folder),
        target: SourceTarget::File(path),
    })
}

#[cfg(target_arch = "wasm32")]
fn find_file(_: &Path, _: &str) -> Result<SourcePlace, Error> {
    Err(invalid("a web page can't open files"))
}

/// The address that a document can have as a source of another one, which is relative if possible
pub fn source_address(document: &Location, other: &SourceTarget) -> Result<String, Error> {
    match (document, other) {
        (Location::Server { url: from, .. }, SourceTarget::Server(to)) => {
            let from = parse_url(from)?.without_trash();
            Ok(match from.server() == to.server() {
                true => relative(&parts(&from.path), &parts(&to.path)),
                false => to.to_string(),
            })
        }
        (_, SourceTarget::Server(to)) => Ok(to.to_string()),
        (Location::File(from), SourceTarget::File(to)) => {
            let text = |path: &Path| -> Option<Vec<String>> {
                path.iter().map(|p| Some(p.to_str()?.to_string())).collect()
            };
            let (from, to) = (text(from), text(to));
            let (Some(from), Some(to)) = (from, to) else {
                return Err(invalid("a name in the path is not text"));
            };
            // On Windows, the first part is the drive
            if from.first() != to.first() {
                return Err(invalid("the documents are not on the same drive"));
            }
            Ok(relative(&from, &to))
        }
        (Location::Memory, SourceTarget::File(_)) => {
            Err(invalid("it starts at the document, which is not saved yet"))
        }
        (Location::Server { .. }, SourceTarget::File(_)) => Err(invalid(
            "a document on a server can't have a source on this computer",
        )),
    }
}

/// Which sources elsewhere may be opened, by address. The answers are in a file with one on each line.
#[derive(Default)]
pub(crate) struct Permissions(BTreeMap<String, bool>);

impl Permissions {
    #[cfg(not(target_arch = "wasm32"))]
    const FILE: &str = "sources";

    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(folder: &Path) -> Permissions {
        let text = fs::read_to_string(folder.join(Self::FILE)).unwrap_or_default();
        let answers = text.lines().filter_map(|line| match line.split_once(' ')? {
            ("yes", address) => Some((address.to_string(), true)),
            ("no", address) => Some((address.to_string(), false)),
            _ => None,
        });
        Permissions(answers.collect())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save(&self, folder: &Path) -> std::io::Result<()> {
        // A line would be read as another one
        let answers = self
            .0
            .iter()
            .filter(|(address, _)| !address.contains(['\n', '\r']));
        let line = |(address, is_allowed): (&String, &bool)| {
            let answer = if *is_allowed { "yes" } else { "no" };
            format!("{answer} {address}\n")
        };
        fs::create_dir_all(folder)?;
        let text: String = answers.map(line).collect();
        crate::file::replace(&folder.join(Self::FILE), text.as_bytes(), None).map(drop)
    }
}

impl Repo {
    /// Where the source of a document is, which is at this place. It isn't opened, so it may not exist.
    pub fn source_place(&self, from: &Location, source: &Source) -> Result<SourcePlace, Error> {
        find(from, &source.address)
    }

    /// The same as `DocHandle::open_source`, also in the middle of a transaction
    pub fn open_source(&self, from: &Location, source: &Source) -> Result<SourceHandle, Error> {
        let place = self.source_place(from, source)?;
        let address = place.target.to_string();
        if place.is_elsewhere {
            match self.is_source_allowed(&address) {
                Some(true) => {}
                answer => {
                    let was_refused = answer.is_some();
                    return Err(Error::SourceElsewhere {
                        address,
                        was_refused,
                    });
                }
            }
        }
        Ok(SourceHandle {
            handle: match place.target {
                SourceTarget::Server(url) => self.open(url.to_string())?,
                SourceTarget::File(path) => self.open_to_read(&path)?,
            },
            document: source.document,
        })
    }

    /// Remember whether the sources with this address may be opened, which is the text of a `SourceTarget`. With
    /// `Repo::with_storage`, this is stored on this computer. It is never stored in a document.
    pub fn allow_source(&self, address: &str, is_allowed: bool) -> Result<(), Error> {
        self.use_permissions(|permissions, folder| {
            // Another program may have asked as well
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(folder) = folder {
                permissions.0.extend(Permissions::load(folder).0);
            }
            permissions.0.insert(address.to_string(), is_allowed);
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(folder) = folder {
                permissions.save(folder)?;
            }
            #[cfg(target_arch = "wasm32")]
            let _ = folder;
            Ok(())
        })
    }

    /// What the user has decided, if anything
    pub fn is_source_allowed(&self, address: &str) -> Option<bool> {
        self.use_permissions(|permissions, _| permissions.0.get(address).copied())
    }
}

impl DocHandle {
    /// See `Repo::source_place`
    pub fn source_place(&self, id: usize) -> Result<SourcePlace, Error> {
        self.repo()
            .source_place(&self.location(), &self.source(id)?)
    }

    fn source(&self, id: usize) -> Result<Source, Error> {
        let source = self.view().nodes().source(id).cloned();
        source.ok_or(Error::Document(InvalidOperation::SourceNotFound(id).into()))
    }

    /// Correct the relative addresses of sources after the document was moved to another place. Needed if it was moved alone,
    /// but not for documents in a directory that was moved, and not for those in the trash. Returns how many have changed.
    ///
    /// For a document on a server, call this once it is at the new place, see `Event::Moved`.
    pub fn correct_sources(&self, old: &Location) -> Result<usize, Error> {
        let new = self.location();
        let mut corrected = vec![];
        for (id, source) in self.view().nodes().sources() {
            // An absolute one is still right, and one that never led anywhere stays as it is
            if !source.address.contains("://")
                && let Ok(place) = find(old, &source.address)
                && let Ok(address) = source_address(&new, &place.target)
                && address != source.address
            {
                corrected.push((id, source.name.clone(), address));
            }
        }
        if !corrected.is_empty() {
            self.transact(|tx| {
                corrected
                    .iter()
                    .try_for_each(|(id, name, address)| tx.set_source(*id, name, address))
            })?;
        }
        Ok(corrected.len())
    }

    /// Open a source of this document for reading. It is a document of its own, which can change at any time. Its
    /// own sources are not opened.
    ///
    /// For one that is elsewhere, this fails with `Error::SourceElsewhere` until `Repo::allow_source` has been called,
    /// because whoever has it would see who reads this document.
    pub fn open_source(&self, id: usize) -> Result<SourceHandle, Error> {
        self.repo().open_source(&self.location(), &self.source(id)?)
    }

    /// Make another document a source of this one, or find out which one it is. The other one needs an id, which only
    /// documents have that were on a server or that have got one with `Document::get_or_assign_id`.
    pub fn add_source(&self, other: &DocHandle, name: &str) -> Result<usize, Error> {
        let document = other.view().id().ok_or(Error::NoId)?;
        if self.view().id() == Some(document) {
            return Err(invalid("it is the same document"));
        }
        let other = other.location().target();
        let other = other.ok_or_else(|| invalid("the other document is not saved yet"))?;
        let address = source_address(&self.location(), &other)?;
        self.transact(|tx| tx.add_source(document, name, &address))
    }
}

/// A source that is open. It can only be read, because a change needs the undo and the rights of its own document.
#[derive(Clone)]
pub struct SourceHandle {
    handle: DocHandle,
    document: Uuid,
}

impl SourceHandle {
    /// The document as it is now. Fails if it has not been received yet, or if there is another document at the address,
    /// where the references would mean something else.
    pub fn view(&self) -> Result<View, Error> {
        let view = self.handle.view();
        match view.id() {
            Some(id) if id == self.document => Ok(view),
            None if view.nodes().attribute_names.is_empty() => Err(Error::NotReceived),
            _ => Err(Error::OtherDocument),
        }
    }

    pub fn location(&self) -> Location {
        self.handle.location()
    }

    /// See `DocHandle::subscribe`. Also for files, which are read again after another program has changed them.
    pub fn subscribe(&self) -> Receiver<Event> {
        self.handle.subscribe()
    }

    /// See `DocHandle::on_event`
    pub fn on_event(&self, callback: impl FnMut() + Send + 'static) {
        self.handle.on_event(callback);
    }

    /// Wait until it has been received
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, limit: Duration) -> Result<(), Error> {
        self.handle.wait(limit)
    }

    /// See `DocHandle::retry`
    pub fn retry(&self) {
        self.handle.retry();
    }
}

impl View {
    /// The identity of the document (SP4), if it has one
    pub fn id(&self) -> Option<Uuid> {
        document_id(self.nodes())
    }
}

/// The identity of the document with these nodes (SP4), if it has one
pub fn document_id(nodes: &NodeStore) -> Option<Uuid> {
    let id = nodes.string_attribute(NodeId::ROOT_NODE, Document::ID_ATTRIBUTE)?;
    Uuid::parse_str(id).ok()
}

/// Files that are only read, and looked at from time to time, because nothing tells when they change
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod files {
    use super::{Event, Repo};
    use crate::Error;
    use crate::file::{ReadFile, canonical};
    use crate::handle::{Inner, Shared, State, lock};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::Duration;

    const PAUSE: Duration = Duration::from_millis(500);

    #[derive(Default)]
    pub(crate) struct Readers {
        files: std::collections::HashMap<PathBuf, Weak<Mutex<State>>>,
        is_watching: bool,
    }

    impl Repo {
        /// Open a file without locking it, so that others can save it. It is read again when it has changed.
        ///
        /// It is not shared with a handle from `Repo::open`, which has the lock and maybe unsaved changes.
        pub(crate) fn open_to_read(&self, path: &Path) -> Result<crate::DocHandle, Error> {
            let path = canonical(path)?;
            let shared = self.shared();
            let known = |shared: &Shared| shared.readers.files.get(&path).and_then(Weak::upgrade);
            if let Some(state) = known(&lock(shared)) {
                return Ok(self.handle(Inner::Local(state)));
            }
            let (file, document) = ReadFile::open(path.clone())?;
            let state = self.reading(file, document);
            let mut all = lock(shared);
            if let Some(state) = known(&all) {
                return Ok(self.handle(Inner::Local(state)));
            }
            let state = Arc::new(Mutex::new(state));
            all.readers.files.insert(path, Arc::downgrade(&state));
            if !all.readers.is_watching {
                let shared = Arc::downgrade(shared);
                let thread = std::thread::Builder::new().name("binc-sources".to_string());
                thread.spawn(move || watch(&shared))?;
                all.readers.is_watching = true;
            }
            Ok(self.handle(Inner::Local(state)))
        }
    }

    /// Until none is open any more
    fn watch(shared: &Weak<Mutex<Shared>>) {
        loop {
            std::thread::sleep(PAUSE);
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let states: Vec<_> = {
                let mut all = lock(&shared);
                let readers = &mut all.readers;
                readers.files.retain(|_, state| state.strong_count() > 0);
                readers.is_watching = !readers.files.is_empty();
                if !readers.is_watching {
                    return;
                }
                readers.files.values().filter_map(Weak::upgrade).collect()
            };
            // Nobody has to wait for this, except for the documents that have changed
            drop(shared);
            states.iter().for_each(|state| read_again(state));
        }
    }

    fn read_again(state: &Mutex<State>) {
        let (reader, document) = {
            let state = lock(state);
            let Some(reader) = state.reader.clone() else {
                return;
            };
            (reader, state.document.clone())
        };
        // Without the lock, since it can take long. Only this thread changes it.
        let Some((reader, document)) = reader.read_again(document) else {
            return;
        };
        let mut state = lock(state);
        state.reader = Some(reader);
        if let Some(document) = document {
            state.document = document;
            state.subscribers.send(&Event::Changed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ServerStatus;

    fn server(path: &str) -> Location {
        Location::Server {
            url: format!("binc://host/{path}"),
            status: ServerStatus::Live,
            pending: 0,
        }
    }

    #[test]
    fn addresses_on_a_server() {
        let document = server("team/plans/a.binc");
        for (address, expected) in [
            ("b.binc", "binc://host:2525/team/plans/b.binc"),
            ("./b.binc", "binc://host:2525/team/plans/b.binc"),
            (
                "../people/all%20p.binc",
                "binc://host:2525/team/people/all%20p.binc",
            ),
            ("../../b.binc", "binc://host:2525/b.binc"),
            ("binc://host/x.binc", "binc://host:2525/x.binc"),
        ] {
            let place = find(&document, address).unwrap();
            assert_eq!(place.target.to_string(), expected);
            assert!(!place.is_elsewhere, "{address}");
        }
        for address in [
            "binc://other/x.binc",
            "bincs://host/x.binc",
            "binc://host:1/x",
        ] {
            assert!(find(&document, address).unwrap().is_elsewhere, "{address}");
        }
        // Nothing of this may lead to a file on this computer, or out of the server
        for address in [
            "",
            "/x.binc",
            "//x.binc",
            "file:///x.binc",
            "../../../x.binc",
            "%2e%2e/%2e%2e/%2e%2e/x.binc",
            "..%2f..%2f..%2fx.binc",
            "a%00.binc",
            "a?b",
            "a#1",
            "a%zz",
            "a//b",
        ] {
            assert!(find(&document, address).is_err(), "{address}");
        }
    }

    #[test]
    fn relative_addresses() {
        for (from, to, expected) in [
            ("a.binc", "b.binc", "b.binc"),
            ("t/a.binc", "t/x y/b.binc", "x%20y/b.binc"),
            ("t/a.binc", "b.binc", "../b.binc"),
            ("t/u/a.binc", "v/b.binc", "../../v/b.binc"),
            // Something can be a document here and a folder there
            ("t/a.binc", "t", "../t"),
        ] {
            let address = source_address(&server(from), &server(to).target().unwrap()).unwrap();
            assert_eq!(address, expected);
            let SourceTarget::Server(url) = find(&server(from), &address).unwrap().target else {
                panic!("it is on the server");
            };
            assert_eq!(url.path, to);
        }
        let other = SourceTarget::parse("binc://other/b.binc").unwrap();
        let address = source_address(&server("a.binc"), &other).unwrap();
        assert_eq!(address, "binc://other:2525/b.binc");
        let file = SourceTarget::parse("/x/a.binc").unwrap();
        assert!(source_address(&server("a.binc"), &file).is_err());
        assert!(source_address(&Location::Memory, &file).is_err());
        assert_eq!(SourceTarget::parse("a.binc"), None);
    }
}
