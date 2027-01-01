//! The protocol step by step, without a simulated network

use binc::array::{Array, ElementType};
use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::error::Error;
use binc::journal::Journal;
use binc::node_id::NodeId;
use binc::operation::{Operation, TransactionInfo};
use binc::place::Place;
use binc::replica::{Replica, Unconfirmed};
use binc::summary::{LastChange, Summary};
use binc::text::{Inherit, Selection, Text, TextId, TextPosition};
use binc::transaction::Transaction;
use binc_protocol::client::{Client, ConnectionError, DocumentId, Event, FolderId, Status};
use binc_protocol::directory::names_in;
use binc_protocol::message::{
    Change, ClientMessage, Details, Entry, ErrorCode, FileInfo, Kind, LoginInfo, PROTOCOL_VERSION,
    Presence, RemoteError, ServerMessage,
};
use binc_protocol::moves::{Moves, after_move, is_below};
use binc_protocol::people::People;
use binc_protocol::server::{Action, ConnectionId, ListRequest, Person, Server, Storage};
use std::collections::BTreeMap;
use std::io;
use uuid::Uuid;

const ROOT: NodeId = NodeId::ROOT_NODE;

#[derive(Default)]
struct Memory(BTreeMap<String, Vec<u8>>, Moves, People);

impl Memory {
    fn below(&self, path: &str) -> Vec<String> {
        let paths = self.0.keys().filter(|p| is_below(p, path));
        paths.cloned().collect()
    }
}

/// Keeps the last request for a list
struct Recorder<'a>(&'a mut Option<ListRequest>);

impl Storage for Recorder<'_> {
    fn list(&mut self, list: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        *self.0 = Some(list.clone());
        None
    }
    fn create(&mut self, _: &str, _: &[u8]) -> io::Result<()> {
        unreachable!()
    }
    fn read(&mut self, _: &str) -> io::Result<Vec<u8>> {
        unreachable!()
    }
    fn append(&mut self, _: &str, _: &[u8]) -> io::Result<()> {
        unreachable!()
    }
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn replace(&mut self, _: &str, _: &[u8]) -> io::Result<()> {
        unreachable!()
    }
    fn truncate(&mut self, _: &str, _: u64) -> io::Result<()> {
        unreachable!()
    }
    fn find(&mut self, _: &str, _: Details) -> io::Result<Option<Entry>> {
        unreachable!()
    }
    fn rename(&mut self, _: &str, _: &str) -> io::Result<()> {
        unreachable!()
    }
    fn remove(&mut self, _: &str) -> io::Result<()> {
        unreachable!()
    }
    fn moves(&self) -> &Moves {
        unreachable!()
    }

    fn people(&self) -> &People {
        unreachable!()
    }

    fn add_name(&mut self, _: &str, _: &str) -> io::Result<()> {
        unreachable!()
    }
    fn trash(&mut self) -> io::Result<Vec<String>> {
        unreachable!()
    }
}

impl Storage for Memory {
    fn list(&mut self, list: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        if list.path == "later" {
            return None;
        }
        let names = names_in(self.0.keys().map(String::as_str), &list.path, list.below);
        if names.is_empty() && !list.path.is_empty() {
            return Some(Err(io::ErrorKind::NotFound.into()));
        }
        let full = |name: &str| match list.path.as_str() {
            "" => name.to_string(),
            path => format!("{path}/{name}"),
        };
        let entry = |(name, _): (String, bool)| Entry {
            name: name.clone(),
            ..self.find(&full(&name), list.details).unwrap().unwrap()
        };
        Some(Ok(names.into_iter().map(entry).collect()))
    }

    fn create(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        if self.0.contains_key(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.0.insert(path.to_string(), data.to_vec());
        Ok(())
    }

    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        let file = self.0.get(path);
        file.cloned().ok_or(io::ErrorKind::NotFound.into())
    }

    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        self.0.get_mut(path).unwrap().extend(data);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        *self.0.get_mut(path).unwrap() = data.to_vec();
        Ok(())
    }

    fn truncate(&mut self, path: &str, length: u64) -> io::Result<()> {
        self.0.get_mut(path).unwrap().truncate(length as usize);
        Ok(())
    }

    fn find(&mut self, path: &str, _: Details) -> io::Result<Option<Entry>> {
        let Some(data) = self.0.get(path) else {
            let directory = Entry {
                is_directory: true,
                file: Some(FileInfo::default()),
                kind: Some(Kind::Unknown),
                last_change: Some(LastChange::default()),
                ..Entry::default()
            };
            return Ok((!self.below(path).is_empty()).then_some(directory));
        };
        let summary = Summary::read(io::Cursor::new(data)).unwrap();
        Ok(Some(Entry {
            file: Some(FileInfo {
                size: data.len() as u64,
                time: 5,
            }),
            last_change: summary.as_ref().map(|s| s.last_change.clone()),
            kind: Some(summary.map_or(Kind::Other, |s| Kind::Document {
                id: s.id,
                document_type: s.document_type,
            })),
            ..Entry::default()
        }))
    }

    fn rename(&mut self, path: &str, new: &str) -> io::Result<()> {
        if !self.below(new).is_empty() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        for old in self.below(path) {
            let data = self.0.remove(&old).unwrap();
            self.0.insert(after_move(&old, path, new).unwrap(), data);
        }
        self.1.add(path, new);
        Ok(())
    }

    fn remove(&mut self, path: &str) -> io::Result<()> {
        self.0.retain(|p, _| !is_below(p, path));
        Ok(())
    }

    fn moves(&self) -> &Moves {
        &self.1
    }

    fn people(&self) -> &People {
        &self.2
    }

    fn add_name(&mut self, id: &str, name: &str) -> io::Result<()> {
        self.2.add(id, name);
        Ok(())
    }

    fn trash(&mut self) -> io::Result<Vec<String>> {
        let names = self.0.keys().filter_map(|p| p.strip_prefix(".trash/"));
        let names = names.filter_map(|p| p.split('/').next());
        Ok(names.map(str::to_string).collect())
    }
}

/// A server with clients whose messages are delivered when a test says so
struct Setup {
    server: Server<Memory>,
    clients: Vec<(Client, ConnectionId)>,
    to_clients: Vec<Action>,
}

impl Setup {
    /// All clients are connected, and have opened a new document
    fn new(count: usize) -> (Setup, Vec<DocumentId>) {
        Setup::with_checkpoints(count, Journal::CHECKPOINT_DISTANCE)
    }

    fn with_checkpoints(count: usize, distance: usize) -> (Setup, Vec<DocumentId>) {
        let server = Server::new(Memory::default(), "test", "secret", 10_000);
        let mut setup = Setup {
            server: server.with_checkpoint_distance(distance),
            clients: vec![],
            to_clients: vec![],
        };
        for i in 0..count {
            let mut client = Client::new("test", "secret", Uuid::from_u128(i as u128 + 1));
            client.connected();
            let connection = setup.server.connect();
            setup.clients.push((client, connection));
        }
        setup.deliver_all();
        let client = &mut setup.clients[0].0;
        assert!(client.create("doc.binc", &mut Document::default()).unwrap());
        setup.deliver_all();
        let documents = setup.clients.iter_mut();
        let documents = documents.map(|(c, _)| c.open("doc.binc")).collect();
        setup.deliver_all();
        for i in 0..count {
            setup.events(i);
        }
        (setup, documents)
    }

    fn deliver_to_server(&mut self) {
        for (client, connection) in &mut self.clients {
            while let Some(message) = client.next_message() {
                let actions = self.server.receive(*connection, &message);
                self.to_clients.extend(actions);
            }
        }
    }

    fn deliver_all(&mut self) {
        self.deliver_to_server();
        while !self.to_clients.is_empty() {
            for action in std::mem::take(&mut self.to_clients) {
                let (to, message) = match action {
                    Action::Send(to, message) => (to, message),
                    Action::Check(connection, token) => {
                        let name = match token.as_str() {
                            "b" => "ä".repeat(200),
                            _ => format!("Name of {token}"),
                        };
                        let person = Person { id: token, name };
                        let actions = self.server.checked(connection, Ok(person));
                        self.to_clients.extend(actions);
                        continue;
                    }
                    Action::Close(_) => panic!("closed"),
                };
                let client = self.clients.iter_mut().find(|(_, c)| *c == to);
                client.unwrap().0.receive(&message).unwrap();
            }
            self.deliver_to_server();
        }
    }

    fn events(&mut self, i: usize) -> Vec<Event> {
        std::iter::from_fn(|| self.clients[i].0.next_event()).collect()
    }

    fn edit<R>(
        &mut self,
        i: usize,
        document: DocumentId,
        edit: impl FnOnce(&mut Transaction) -> Result<R, Error>,
    ) -> R {
        let info = TransactionInfo::default();
        self.clients[i].0.transact(document, info, edit).unwrap()
    }

    fn stored(&self) -> Document {
        let file = &self.server.storage().0["doc.binc"];
        Document::read(&mut file.as_slice()).unwrap()
    }
}

#[test]
fn aliases_get_real_ids() {
    let (mut setup, documents) = Setup::new(2);
    let edit = |tx: &mut Transaction| {
        let node = tx.add_node("note", ROOT)?;
        tx.set_name(node, "new")?;
        Ok(node)
    };
    let nodes = [
        setup.edit(0, documents[0], edit),
        setup.edit(1, documents[1], edit),
    ];
    // Both have made up the same id
    assert_eq!(nodes[0], nodes[1]);
    setup.deliver_all();

    let ids = [1, 2].map(NodeId::new);
    assert_eq!(setup.stored().nodes.root().children, ids);
    for i in 0..2 {
        let replica = setup.clients[i].0.replica(documents[i]).unwrap();
        assert_eq!(replica.nodes().root().children, ids);
        assert_eq!(replica.nodes().resolve(nodes[i]), ids[i]);
        // The alias still works
        let name = replica.nodes().get(nodes[i]).unwrap().get_name();
        assert_eq!(name, Some("new"));
    }
    // The type was only defined once
    assert_eq!(setup.stored().nodes.type_names.len(), 1);

    setup.edit(1, documents[1], |tx| tx.set_name(nodes[1], "later"));
    setup.deliver_all();
    let stored = setup.stored();
    assert_eq!(stored.nodes.get(ids[1]).unwrap().get_name(), Some("later"));
}

#[test]
fn edits_at_the_same_time() {
    let (mut setup, documents) = Setup::new(2);
    setup.edit(0, documents[0], |tx| tx.set_name(ROOT, "first"));
    setup.edit(1, documents[1], |tx| tx.set_name(ROOT, "second"));
    setup.deliver_all();
    for (i, document) in documents.iter().enumerate() {
        let replica = setup.clients[i].0.replica(*document).unwrap();
        assert_eq!(replica.nodes().root().get_name(), Some("second"));
        assert_eq!(replica.drafts().len(), 0);
    }

    // Undo doesn't overwrite a later change by someone else
    setup.clients[0].0.undo(documents[0]);
    setup.deliver_all();
    assert_eq!(setup.stored().nodes.root().get_name(), Some("second"));
    // It goes back to what the user saw before the edit, which was no name
    setup.clients[1].0.undo(documents[1]);
    setup.deliver_all();
    assert_eq!(setup.stored().nodes.root().get_name(), None);
}

#[test]
fn conflicting_edit_is_rejected() {
    let (mut setup, documents) = Setup::new(2);
    let node = setup.edit(0, documents[0], |tx| tx.add_node("", ROOT));
    setup.deliver_all();
    let node = setup.stored().nodes.root().children[node.index() - binc::node_store::FIRST_ALIAS];
    setup.events(1);

    setup.edit(0, documents[0], |tx| tx.remove_node(node));
    setup.edit(1, documents[1], |tx| tx.set_name(node, "too late"));
    setup.edit(1, documents[1], |tx| tx.set_name(ROOT, "fine"));
    setup.deliver_all();
    let events = setup.events(1);
    let rejected: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Rejected { reason, .. } => Some(reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(rejected, ["invalid operation: node 1 doesn't exist"]);
    assert_eq!(setup.stored().nodes.root().get_name(), Some("fine"));
}

#[test]
fn edits_without_a_connection() {
    let (mut setup, documents) = Setup::new(1);
    setup.clients[0].0.disconnected();
    assert_eq!(
        setup.clients[0].0.status(documents[0]),
        Some(Status::Offline)
    );
    for name in ["a", "ab", "abc"] {
        setup.edit(0, documents[0], |tx| tx.set_name(ROOT, name));
    }
    // Typing is one change
    let replica = setup.clients[0].0.replica(documents[0]).unwrap();
    assert_eq!(replica.drafts().len(), 1);
    assert_eq!(setup.stored().nodes.root().get_name(), None);

    setup.clients[0].0.connected();
    setup.clients[0].1 = setup.server.connect();
    setup.deliver_to_server();
    // The server closes the old connection, which the client has given up
    let is_close = |a: &Action| matches!(a, Action::Close(1) | Action::Send(1, _));
    assert_eq!(setup.to_clients.iter().filter(|a| is_close(a)).count(), 2);
    setup.to_clients.retain(|a| !is_close(a));
    setup.deliver_all();
    assert_eq!(setup.stored().nodes.root().get_name(), Some("abc"));
}

#[test]
fn list_create_and_fail() {
    let (mut setup, _) = Setup::new(1);
    setup.clients[0].0.list("", Details::FILE);
    let client = &mut setup.clients[0].0;
    client.create("doc.binc", &mut Document::default()).unwrap();
    client
        .create("../doc.binc", &mut Document::default())
        .unwrap();
    let missing = setup.clients[0].0.open("other.binc");
    setup.deliver_all();
    let events = setup.events(0);
    let [
        Event::Listing {
            result: Ok(entries),
            ..
        },
        Event::Created {
            result: Err(e1), ..
        },
        Event::Created {
            result: Err(e2), ..
        },
        Event::Failed { document, error },
    ] = &events[..]
    else {
        panic!("{events:?}");
    };
    assert_eq!(entries[0].name, "doc.binc");
    // Only what the client wanted
    assert!(entries[0].file.is_some_and(|f| f.size > 8 && f.time == 5));
    assert_eq!(entries[0].kind, None);
    assert_eq!(e1.code, ErrorCode::AlreadyExists);
    assert_eq!(e2.code, ErrorCode::InvalidPath);
    assert_eq!((*document, error.code), (missing, ErrorCode::NotFound));
}

/// The bytes are those of the example in SP15
#[test]
fn lists_with_details() {
    let list = |details| ClientMessage::List {
        path: String::new(),
        details,
    };
    let both = Details::FILE.or(Details::KIND);
    assert_eq!(hex(&list(both).encode(5)), "02050003");
    // As before there were any
    assert_eq!(hex(&list(Details::NONE).encode(5)), "020500");
    let entry = |name: &str, size, kind| Entry {
        last_change: None,
        name: name.to_string(),
        is_directory: size == 0,
        file: Some(FileInfo {
            size,
            time: if size == 0 { 0 } else { 1_767_225_600_000 },
        }),
        kind: Some(kind),
    };
    let document = Kind::Document {
        id: Some(Uuid::from_bytes([1; 16])),
        document_type: Some("urn:x".to_string()),
    };
    let mut entries = vec![
        entry("old", 0, Kind::Unknown),
        entry("a.binc", 97, document),
        entry("b.txt", 12, Kind::Other),
    ];
    let names = "4205030103".to_string() + "6f6c64" + "0006612e62696e63" + "0005622e747874";
    let files = "0000".to_string() + "61ff0000019b76daa800" + "0cff0000019b76daa800";
    let kinds = "000110".to_string() + &"01".repeat(16) + "0575726e3a78" + "02";
    let listing = |entries: &Vec<Entry>, details| ServerMessage::Listing {
        entries: entries.clone(),
        details,
    };
    let bytes = listing(&entries, both).encode(5);
    assert_eq!(hex(&bytes), format!("{names}03{files}{kinds}"));
    let bytes = listing(&entries, Details::FILE).encode(5);
    assert_eq!(hex(&bytes), format!("{names}01{files}"));

    // A client that doesn't know them stops after the names. One from now ignores later ones.
    let mut later = message_bytes(&format!("{names}0b{files}{kinds}"));
    later.extend([9; 20]);
    let expected = (5, Some(listing(&entries, both)));
    assert_eq!(ServerMessage::decode(&later).unwrap(), expected);
    for entry in &mut entries {
        (entry.file, entry.kind) = (None, None);
    }
    let expected = (5, Some(listing(&entries, Details::NONE)));
    assert_eq!(
        ServerMessage::decode(&message_bytes(&names)).unwrap(),
        expected
    );
    // The end is missing
    let bytes = message_bytes(&format!("{names}03{files}"));
    assert!(ServerMessage::decode(&bytes).is_err());
}

fn message_bytes(hex: &str) -> Vec<u8> {
    let digits = hex.as_bytes().chunks(2);
    let digits = digits.map(|d| std::str::from_utf8(d).unwrap());
    digits.map(|d| u8::from_str_radix(d, 16).unwrap()).collect()
}

#[test]
fn a_list_can_come_later() {
    let mut server = Server::new(Memory::default(), "test", "secret", 1000);
    let connection = server.connect();
    server.receive(connection, &connect(2, "secret").encode(1));
    let list = |path: &str| ClientMessage::List {
        path: path.to_string(),
        details: Details::NONE,
    };
    assert_eq!(server.receive(connection, &list("later").encode(2)), []);
    // Others are not stopped by it
    assert_eq!(server.receive(connection, &list("").encode(3)).len(), 1);
    assert_eq!(server.receive(connection, &list("../a").encode(4)).len(), 1);
    // The storage returns what it got
    let mut request = None;
    let storage = Recorder(&mut request);
    let mut other = Server::new(storage, "test", "secret", 1000);
    let id = other.connect();
    other.receive(id, &connect(2, "secret").encode(1));
    other.receive(id, &list("later").encode(2));
    let request = other.into_storage().0.take().unwrap();
    let actions = server.listed(&request, Ok(vec![]));
    let [Action::Send(to, message)] = &actions[..] else {
        panic!("{actions:?}");
    };
    assert_eq!((*to, hex(message)), (connection, "420200".to_string()));
    server.disconnect(connection);
    assert_eq!(server.listed(&request, Ok(vec![])), []);
}

fn connect(lowest: u64, token: &str) -> ClientMessage {
    ClientMessage::Connect {
        versions: (lowest, 3),
        client: "c".to_string(),
        token: token.to_string(),
        session: Uuid::from_u128(1),
        number: 1,
    }
}

#[test]
fn refused_connections() {
    let refused = |messages: &[Vec<u8>]| {
        let mut server = Server::new(Memory::default(), "test", "secret", 100);
        let connection = server.connect();
        let actions: Vec<_> = messages
            .iter()
            .flat_map(|m| server.receive(connection, m))
            .collect();
        let [.., Action::Send(_, error), Action::Close(_)] = &actions[..] else {
            panic!("{actions:?}");
        };
        let mut client = Client::new("test", "secret", Uuid::nil());
        client.connected();
        match ServerMessage::decode(error).unwrap() {
            (_, Some(ServerMessage::Error(e))) => e.code,
            other => panic!("{other:?}"),
        }
    };
    let list = ClientMessage::List {
        path: String::new(),
        details: Details::NONE,
    };
    let good = connect(PROTOCOL_VERSION, "secret").encode(1);
    let version = ErrorCode::Version {
        lowest: PROTOCOL_VERSION,
        highest: PROTOCOL_VERSION,
    };
    assert_eq!(
        refused(&[connect(PROTOCOL_VERSION + 1, "").encode(1)]),
        version
    );
    assert_eq!(refused(&[connect(1, "guess").encode(1)]), ErrorCode::Token);
    assert_eq!(refused(&[list.encode(1)]), ErrorCode::Malformed);
    assert_eq!(refused(&[good.clone(), good.clone()]), ErrorCode::Malformed);
    assert_eq!(refused(&[good.clone(), vec![2]]), ErrorCode::Malformed);
    assert_eq!(refused(&[good, vec![0; 101]]), ErrorCode::Malformed);

    let mut client = Client::new("test", "guess", Uuid::nil());
    client.connected();
    let error = RemoteError::new(ErrorCode::Token, "wrong token".to_string());
    let result = client.receive(&ServerMessage::Error(error.clone()).encode(1));
    assert_eq!(result, Err(ConnectionError::Refused(error)));
}

fn names(document: &Document) -> Vec<&str> {
    let nodes = &document.nodes;
    let children = nodes.root().children.iter();
    let children = children.map(|id| nodes.get(*id).unwrap());
    children.map(|n| n.get_name().unwrap_or("-")).collect()
}

#[test]
fn nodes_go_where_they_were_meant_to() {
    let (mut setup, documents) = Setup::new(2);
    let add = |tx: &mut Transaction, index: usize, name: &str| {
        let node = tx.insert_node("", ROOT, index)?;
        tx.set_name(node, name)
    };
    setup.edit(0, documents[0], |tx| {
        ["x", "y", "z"]
            .into_iter()
            .enumerate()
            .try_for_each(|(i, name)| add(tx, i, name))
    });
    setup.deliver_all();

    setup.edit(0, documents[0], |tx| add(tx, 0, "top"));
    setup.edit(1, documents[1], |tx| {
        add(tx, 2, "after y")?;
        add(tx, 3, "after that")
    });
    setup.deliver_all();
    let expected = ["top", "x", "y", "after y", "after that", "z"];
    assert_eq!(names(&setup.stored()), expected);

    // When both add something at the end, the one that comes later is later
    setup.edit(0, documents[0], |tx| add(tx, 6, "end 1"));
    setup.edit(1, documents[1], |tx| add(tx, 6, "end 2"));
    setup.deliver_all();
    assert_eq!(names(&setup.stored())[6..], ["end 1", "end 2"]);

    // Without the sibling, the index counts
    let y = setup.stored().nodes.root().children[2];
    setup.edit(0, documents[0], |tx| tx.remove_node(y));
    setup.edit(1, documents[1], |tx| add(tx, 3, "y is gone"));
    setup.deliver_all();
    assert_eq!(names(&setup.stored())[3], "y is gone");
}

fn encode(operation: &Operation) -> Vec<u8> {
    let mut bytes = vec![];
    operation.write(&mut bytes).unwrap();
    bytes
}

#[test]
fn newer_fields_are_kept() {
    let (mut setup, _) = Setup::new(1);
    let alias = NodeId::new(binc::node_store::FIRST_ALIAS);
    let info = TransactionInfo {
        id: Some(Uuid::from_u128(9)),
        ..Default::default()
    };
    let mut transactions = encode(&Operation::Transaction { count: 2, info });
    transactions.extend(encode(&Operation::AddNode {
        id: alias,
        node_type: 0,
        parent: ROOT,
        index_in_parent: 0,
    }));
    let mut name = encode(&Operation::SetName {
        node: alias,
        name: "n".to_string(),
    });
    // The size, and a field from a later version
    name[1] += 2;
    name.extend([0x77, 0x78]);
    transactions.extend(name);
    let submit = ClientMessage::Submit {
        channel: 1,
        transactions,
        places: vec![],
        revision: None,
    };
    let connection = setup.clients[0].1;
    setup.server.receive(connection, &submit.encode(50));
    assert_eq!(names(&setup.stored()), ["n"]);
    let file = &setup.server.storage().0["doc.binc"];
    // Set Name, with a size of 5
    let expected = [0xF9, 5, 1, 1, b'n', 0x77, 0x78];
    assert_eq!(file[file.len() - 7..], expected);
}

#[test]
fn gives_up_on_a_document_it_cannot_read() {
    let mut client = Client::new("", "", Uuid::nil());
    let document = client.open("a");
    let bad = encode(&Operation::RemoveNode { id: NodeId::new(9) });
    let info = TransactionInfo::default();
    client
        .transact(document, info, |tx| tx.set_name(ROOT, "mine"))
        .unwrap();

    let mut opened = 0;
    let mut run = |client: &mut Client| {
        client.connected();
        while let Some(message) = client.next_message() {
            let (request, message) = ClientMessage::decode(&message).unwrap();
            let reply = match message.unwrap() {
                ClientMessage::Connect { .. } => ServerMessage::Connected {
                    version: PROTOCOL_VERSION,
                    server: String::new(),
                    max_size: 1000,
                    operations: vec![],
                    names: vec![],
                },
                ClientMessage::Open { .. } => {
                    opened += 1;
                    ServerMessage::Opened {
                        channel: opened,
                        id: None,
                        start: 0,
                        current: 1,
                    }
                }
                ClientMessage::Close { .. } => ServerMessage::Done,
                other => panic!("{other:?}"),
            };
            client.receive(&reply.encode(request)).unwrap();
            if let ServerMessage::Opened { channel, .. } = reply {
                let appended = ServerMessage::Appended {
                    channel,
                    revision: 1,
                    hash: [0; 32],
                    operations: bad.clone(),
                };
                client.receive(&appended.encode(0)).unwrap();
            }
        }
        opened
    };
    assert_eq!(run(&mut client), 2);
    let events: Vec<_> = std::iter::from_fn(|| client.next_event()).collect();
    let [Event::Connected, Event::Failed { error, .. }] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(error.code, ErrorCode::Local);
    assert!(error.text.contains("node 9 doesn't exist"), "{error}");
    // It isn't tried again with another connection, and nothing is lost
    assert_eq!(run(&mut client), 2);
    assert_eq!(client.status(document), Some(Status::Failed));
    let replica = client.replica(document).unwrap();
    assert_eq!(replica.drafts().len(), 1);
    assert_eq!(replica.nodes().root().get_name(), Some("mine"));

    client.disconnected();
    client.retry(document);
    assert_eq!(run(&mut client), 4);
}

#[test]
fn copies_of_a_client_can_both_connect() {
    let mut server = Server::new(Memory::default(), "", "", 1000);
    let mut clients = [(); 2].map(|()| Client::new("", "", Uuid::from_u128(7)));
    let mut current = [0; 2];
    let mut refused = 0;
    for i in [0, 0, 1, 1, 1, 0, 0, 1, 0, 1] {
        current[i] = server.connect();
        clients[i].connected();
        let message = clients[i].next_message().unwrap();
        for action in server.receive(current[i], &message) {
            // A client only listens to its newest connection
            if let Action::Send(to, message) = action
                && let Some(i) = current.iter().position(|c| *c == to)
                && clients[i].receive(&message).is_err()
            {
                refused += 1;
                clients[i].disconnected();
            }
        }
    }
    assert_eq!(refused, 1);

    // The first message of an old connection doesn't replace a newer one
    let connect = |number| ClientMessage::Connect {
        versions: (PROTOCOL_VERSION, PROTOCOL_VERSION),
        client: String::new(),
        token: String::new(),
        session: Uuid::from_u128(8),
        number,
    };
    let (new, old) = (server.connect(), server.connect());
    server.receive(new, &connect(2).encode(1));
    let actions = server.receive(old, &connect(1).encode(1));
    assert_eq!(actions.last(), Some(&Action::Close(old)));
    assert_eq!(actions.len(), 2);
}

#[test]
fn the_server_writes_checkpoints() {
    let (mut setup, documents) = Setup::with_checkpoints(2, 300);
    for i in 0..20 {
        let name = format!("{i} {}", "x".repeat(30));
        setup.edit(i % 2, documents[i % 2], |tx| tx.set_name(ROOT, &name));
        setup.deliver_all();
    }
    let stored = setup.stored();
    let is_checkpoint = |o: &&Operation| matches!(o, Operation::Checkpoint { .. });
    let count = stored.journal.operations().iter().filter(is_checkpoint);
    assert!((3..10).contains(&count.count()));
    for (i, document) in documents.iter().enumerate() {
        let replica = setup.clients[i].0.replica(*document).unwrap();
        assert_eq!(replica.revision(), stored.revision());
        assert_eq!(replica.hash(), stored.hash());
        assert_eq!(replica.drafts().len(), 0);
        let events = setup.events(i);
        assert!(!events.iter().any(|e| matches!(e, Event::Rejected { .. })));
    }

    // A client can't submit one, even if it is right
    let info = TransactionInfo {
        id: Some(Uuid::from_u128(9)),
        ..Default::default()
    };
    let hash = stored.hash();
    let checkpoint = encode(&Operation::Checkpoint { hash });
    let transaction = encode(&Operation::Transaction { count: 1, info });
    let submissions = [checkpoint.clone(), [transaction, checkpoint].concat()];
    for (i, transactions) in submissions.into_iter().enumerate() {
        let connection = setup.clients[i].1;
        let submit = ClientMessage::Submit {
            channel: 1,
            transactions,
            places: vec![],
            revision: None,
        };
        let actions = setup.server.receive(connection, &submit.encode(90));
        let is_close = |a: &Action| matches!(a, Action::Close(c) if *c == connection);
        assert!(actions.iter().any(is_close), "{actions:?}");
    }
    assert_eq!(setup.stored().hash(), hash);
}

#[test]
fn snapshots_on_a_server() {
    let (mut setup, documents) = Setup::new(2);
    let add = |setup: &mut Setup, i: usize, message: &str| {
        let info = TransactionInfo {
            message: message.to_string(),
            ..Default::default()
        };
        let (client, _) = &mut setup.clients[i];
        client.add_snapshot(documents[i], info).unwrap();
        let replica = client.replica(documents[i]).unwrap();
        assert!(!replica.has_changed_since_snapshot());
    };
    setup.edit(0, documents[0], |tx| tx.set_name(ROOT, "a"));
    add(&mut setup, 0, "first");
    setup.edit(1, documents[1], |tx| tx.set_type(ROOT, "t"));
    setup.deliver_all();
    add(&mut setup, 1, "second");
    setup.deliver_all();

    let undo = |setup: &mut Setup, i: usize| setup.clients[i].0.undo(documents[i]);
    undo(&mut setup, 0);
    setup.deliver_all();
    let stored = setup.stored();
    assert_eq!(stored.nodes.root().get_name(), None);
    assert_eq!(stored.type_name(stored.nodes.root().type_id), "t");
    let snapshots = stored.journal.snapshots().iter();
    let messages = snapshots.map(|index| match &stored.journal.operations()[*index] {
        Operation::Snapshot { info } if info.id.is_some() => info.message.clone(),
        other => panic!("{other}"),
    });
    assert_eq!(messages.collect::<Vec<_>>(), ["first", "second"]);
    for (i, document) in documents.iter().enumerate() {
        let replica = setup.clients[i].0.replica(*document).unwrap();
        assert_eq!(replica.hash(), stored.hash());
        assert_eq!(replica.drafts().len(), 0);
        assert!(replica.has_changed_since_snapshot());
    }

    // The client could not recognise it without an id
    let snapshot = Operation::Snapshot {
        info: TransactionInfo::default(),
    };
    let connection = setup.clients[0].1;
    let submit = ClientMessage::Submit {
        channel: 1,
        transactions: encode(&snapshot),
        places: vec![],
        revision: None,
    };
    let actions = setup.server.receive(connection, &submit.encode(90));
    let is_close = |a: &Action| matches!(a, Action::Close(c) if *c == connection);
    assert!(actions.iter().any(is_close), "{actions:?}");
    assert_eq!(setup.stored().hash(), stored.hash());
}

#[test]
fn damaged_uploads_are_refused() {
    let (mut setup, _) = Setup::new(1);
    let mut document = Document::default();
    document.assign_new_id().unwrap();
    document.transact(|tx| tx.set_name(ROOT, "mine")).unwrap();
    document.add_checkpoint();
    document.transact(|tx| tx.set_name(ROOT, "last")).unwrap();
    let mut operations = vec![];
    let all = 0..document.num_operations();
    let journal = &document.journal;
    journal.write_operations(all, &mut operations).unwrap();
    let mut create = |path: &str, operations: &[u8]| {
        let create = ClientMessage::Create {
            path: path.to_string(),
            operations: operations.to_vec(),
        };
        let connection = setup.clients[0].1;
        let actions = setup.server.receive(connection, &create.encode(90));
        let [Action::Send(_, reply)] = &actions[..] else {
            panic!("{actions:?}");
        };
        ServerMessage::decode(reply).unwrap().1.unwrap()
    };
    assert_eq!(create("good.binc", &operations), ServerMessage::Done);
    let position = operations.windows(4).position(|w| w == b"mine").unwrap();
    operations[position] = b'x';
    let reply = create("bad.binc", &operations);
    let is_invalid = |r: &ServerMessage| matches!(r, ServerMessage::Error(e) if e.code == ErrorCode::InvalidDocument);
    assert!(is_invalid(&reply), "{reply:?}");
}

#[test]
fn share_a_file() {
    let (mut setup, _) = Setup::new(2);
    let mut document = Document::default();
    document.transact(|tx| tx.set_name(ROOT, "mine")).unwrap();
    let mut results = vec![];
    let mut create = |setup: &mut Setup, document: &mut Document| {
        let client = &mut setup.clients[0].0;
        assert!(client.create("shared.binc", document).unwrap());
        setup.deliver_all();
        for event in setup.events(0) {
            if let Event::Created { result, .. } = event {
                results.push(result.map_err(|e| e.code));
            }
        }
    };
    create(&mut setup, &mut document);
    let mut file = vec![];
    document.write(&mut file).unwrap();
    assert_eq!(setup.server.storage().0["shared.binc"], file);

    // Trying again works even if someone has edited it in the meantime
    let opened = setup.clients[1].0.open("shared.binc");
    setup.deliver_all();
    setup.edit(1, opened, |tx| tx.set_name(ROOT, "theirs"));
    setup.deliver_all();
    create(&mut setup, &mut document);
    setup.clients[1].0.close(opened);
    setup.deliver_all();
    create(&mut setup, &mut document);

    // But not with something else, even if it is a changed copy
    document
        .transact(|tx| tx.set_string(ROOT, "new", ""))
        .unwrap();
    create(&mut setup, &mut document);
    create(&mut setup, &mut Document::default());
    let mut large = Document::default();
    large
        .transact(|tx| tx.set_name(ROOT, &"x".repeat(10_000)))
        .unwrap();
    create(&mut setup, &mut large);
    let exists = Err(ErrorCode::AlreadyExists);
    let expected = [Ok(()), Ok(()), Ok(()), exists, exists];
    assert_eq!(results[..5], expected);
    assert_eq!(results[5..], [Err(ErrorCode::Local)]);

    let connection = setup.clients[0].1;
    for operations in [vec![], vec![1]] {
        let path = "bad.binc".to_string();
        let create = ClientMessage::Create { path, operations };
        let actions = setup.server.receive(connection, &create.encode(90));
        let [Action::Send(_, reply)] = &actions[..] else {
            panic!("{actions:?}");
        };
        let (_, Some(ServerMessage::Error(e))) = ServerMessage::decode(reply).unwrap() else {
            panic!();
        };
        assert_eq!(e.code, ErrorCode::InvalidDocument);
    }
}

#[test]
fn server_that_does_not_know_an_operation() {
    let mut client = Client::new("", "", Uuid::nil());
    let document = client.open("a");
    client.connected();
    let v1 = (1..=9).collect();
    let replies = [
        ServerMessage::Connected {
            version: PROTOCOL_VERSION,
            server: String::new(),
            max_size: 1000,
            operations: v1,
            names: vec![],
        },
        ServerMessage::Opened {
            channel: 1,
            id: None,
            start: 0,
            current: 0,
        },
    ];
    for (i, reply) in replies.iter().enumerate() {
        client.receive(&reply.encode(i as u64 + 1)).unwrap();
    }
    while client.next_message().is_some() {}
    while client.next_event().is_some() {}

    let mut edit = |edit: &dyn Fn(&mut Transaction) -> Result<(), Error>| {
        let info = TransactionInfo::default();
        client.transact(document, info, edit).unwrap();
        let rejected = std::iter::from_fn(|| client.next_event())
            .any(|e| matches!(e, Event::Rejected { reason, .. } if reason.contains("too old")));
        (client.next_message().is_some(), rejected)
    };
    let set_tag = |node| Operation::SetTag { node, tag: 0 };
    // The server would store the alias in the file
    let result = edit(&|tx| {
        let node = tx.add_node("", ROOT)?;
        tx.apply(set_tag(node))
    });
    assert_eq!(result, (false, true));
    let comment = edit(&|tx| tx.add_comment(ROOT, None, 1, "", "text").map(|_| ()));
    assert_eq!(comment, (false, true));
    // Without an alias, it can store the operation as it is
    assert_eq!(edit(&|tx| tx.apply(set_tag(ROOT))), (true, false));

    let info = TransactionInfo::default();
    client.add_snapshot(document, info).unwrap();
    assert!(client.next_message().is_none());
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// These are the examples in the specification
#[test]
fn encoding() {
    let id = Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
    let session = "00000000000000000000000000000001";
    let expected = format!("0101010301630174{:02x}{session}01", 16);
    assert_eq!(hex(&connect(1, "t").encode(1)), expected);

    let open = ClientMessage::Open {
        path: "a".to_string(),
        id: Some(id),
        revision: 3,
        hash: Some([7; 32]),
    };
    let expected = format!("0402016110{}0320{}", hex(id.as_bytes()), "07".repeat(32));
    assert_eq!(hex(&open.encode(2)), expected);

    let submit = ClientMessage::Submit {
        channel: 1,
        transactions: vec![0xAA, 0xBB],
        places: vec![Place::Last, Place::First, Place::After(NodeId::new(5))],
        revision: Some(7),
    };
    assert_eq!(hex(&submit.encode(3)), "05030102aabb0300010607");

    let accepted = ServerMessage::Accepted {
        count: 1,
        rejected: Some("no".to_string()),
    };
    assert_eq!(hex(&accepted.encode(3)), "46030101026e6f");

    let presence = Presence {
        name: "ann".to_string(),
        nodes: vec![ROOT, NodeId::new(5)],
        selection: None,
    };
    let present = ClientMessage::Present {
        channel: 1,
        presence: presence.clone(),
        revision: 0,
    };
    assert_eq!(hex(&present.encode(4)), "07040103616e6e020005");
    let person = ServerMessage::Person {
        channel: 1,
        person: 2,
        presence: Some(presence),
    };
    assert_eq!(hex(&person.encode(0)), "480001020103616e6e020005");

    // A cursor is an addition at the end, which older programs ignore
    let presence = Presence {
        name: "ann".to_string(),
        nodes: vec![],
        selection: Some(Selection {
            anchor: at(3, 4),
            head: at(3, 9),
        }),
    };
    let present = ClientMessage::Present {
        channel: 1,
        presence: presence.clone(),
        revision: 7,
    };
    assert_eq!(hex(&present.encode(4)), "07040103616e6e000100040400040907");
    let person = ServerMessage::Person {
        channel: 1,
        person: 2,
        presence: Some(presence),
    };
    assert_eq!(hex(&person.encode(0)), "480001020103616e6e0001000404000409");
    let (_, decoded) = ClientMessage::decode(&present.encode(4)).unwrap();
    assert_eq!(decoded, Some(present));
    let (_, decoded) = ServerMessage::decode(&person.encode(0)).unwrap();
    assert_eq!(decoded, Some(person));
}

/// A place in an attribute of the root
fn at(attribute: usize, at: usize) -> TextPosition {
    let text = TextId::attribute(ROOT, attribute);
    TextPosition { text, at }
}

#[test]
fn messages_can_be_read_again() {
    let id = Some(Uuid::from_u128(5));
    let text = || "text".to_string();
    let presence = || Presence {
        name: text(),
        nodes: vec![ROOT, NodeId::new(300)],
        // The last part, so that only what comes after it is ignored
        selection: Some(Selection {
            anchor: at(300, 0),
            head: at(300, 1),
        }),
    };
    let client = [
        connect(1, "token"),
        ClientMessage::List {
            path: text(),
            details: Details::ALL,
        },
        ClientMessage::Create {
            path: text(),
            operations: vec![1],
        },
        ClientMessage::Open {
            path: text(),
            id,
            revision: 1 << 40,
            hash: Some([1; 32]),
        },
        ClientMessage::Open {
            path: text(),
            id: None,
            revision: 0,
            hash: None,
        },
        ClientMessage::Submit {
            channel: 300,
            transactions: vec![1, 2, 3],
            places: vec![Place::After(NodeId::new(1 << 31))],
            revision: Some(3),
        },
        ClientMessage::Close { channel: 1 },
        ClientMessage::Present {
            channel: 1,
            presence: presence(),
            revision: 0,
        },
        ClientMessage::Move {
            path: text(),
            id,
            new_path: "new".to_string(),
        },
        ClientMessage::Delete {
            path: text(),
            id: None,
        },
        ClientMessage::Follow {
            path: text(),
            below: true,
            details: Details::ALL,
        },
        ClientMessage::Unfollow { follow: 300 },
    ];
    for message in client {
        let mut bytes = message.encode(1000);
        let expected = (1000, Some(message));
        assert_eq!(ClientMessage::decode(&bytes).unwrap(), expected);
        // From a later version
        bytes.push(1);
        assert_eq!(ClientMessage::decode(&bytes).unwrap(), expected);
    }

    let entry = |kind| Entry {
        last_change: Some(match kind {
            Kind::Document { .. } => LastChange {
                revision: 1 << 40,
                author: text(),
                time: 1 << 41,
            },
            _ => LastChange::default(),
        }),
        name: text(),
        is_directory: kind == Kind::Unknown,
        file: Some(FileInfo {
            size: 1 << 40,
            time: 1 << 41,
        }),
        kind: Some(kind),
    };
    let document_type = Some(text());
    let server = [
        ServerMessage::Connected {
            version: PROTOCOL_VERSION,
            server: text(),
            max_size: 1 << 20,
            operations: vec![1, 300],
            names: vec![text(), "x".to_string()],
        },
        ServerMessage::Changed {
            follow: 300,
            changes: vec![
                Change::Gone {
                    path: text(),
                    is_directory: true,
                },
                Change::Is(entry(Kind::Unknown)),
                Change::Gone {
                    path: String::new(),
                    is_directory: false,
                },
                Change::Is(entry(Kind::Document {
                    id,
                    document_type: None,
                })),
            ],
            details: Details::ALL,
        },
        ServerMessage::Listing {
            entries: vec![
                entry(Kind::Unknown),
                entry(Kind::Document { id, document_type }),
                entry(Kind::Document {
                    id: None,
                    document_type: None,
                }),
                entry(Kind::Other),
            ],
            details: Details::ALL,
        },
        ServerMessage::Done,
        ServerMessage::Opened {
            channel: 1,
            id,
            start: 2,
            current: 3,
        },
        ServerMessage::Appended {
            channel: 1,
            revision: 2,
            hash: [3; 32],
            operations: vec![4],
        },
        ServerMessage::Accepted {
            count: 1,
            rejected: None,
        },
        ServerMessage::Accepted {
            count: 0,
            rejected: Some(text()),
        },
        ServerMessage::Error(RemoteError::new(
            ErrorCode::Version {
                lowest: 2,
                highest: 4,
            },
            text(),
        )),
        ServerMessage::Error(RemoteError {
            code: ErrorCode::Token,
            text: text(),
            login: Some(Box::new(login())),
            moved: None,
        }),
        ServerMessage::Moved {
            channel: 300,
            path: Some(text()),
        },
        ServerMessage::Moved {
            channel: 1,
            path: None,
        },
        ServerMessage::Error(RemoteError::new(ErrorCode::NotAllowed, text())),
        ServerMessage::Error(RemoteError::new(ErrorCode::Other(1000), text())),
        ServerMessage::Person {
            channel: 1,
            person: 300,
            presence: Some(presence()),
        },
        ServerMessage::Person {
            channel: 1,
            person: 300,
            presence: None,
        },
    ];
    for message in server {
        let mut bytes = message.encode(0);
        bytes.push(1);
        let expected = (0, Some(message));
        assert_eq!(ServerMessage::decode(&bytes).unwrap(), expected);
    }
    // From a server without names
    let message = ServerMessage::Connected {
        version: PROTOCOL_VERSION,
        server: text(),
        max_size: 1,
        operations: vec![1],
        names: vec![],
    };
    let bytes = message.encode(0);
    assert_eq!(ServerMessage::decode(&bytes).unwrap(), (0, Some(message)));
    assert_eq!(ServerMessage::decode(&[100, 5]).unwrap(), (5, None));
}

#[test]
fn people_see_each_other() {
    let (mut setup, documents) = Setup::new(3);
    let present = |setup: &mut Setup, i: usize, nodes: &[NodeId]| {
        let presence = Presence {
            name: format!("person {i}"),
            nodes: nodes.to_vec(),
            selection: None,
        };
        setup.clients[i].0.set_presence(documents[i], presence);
    };
    let seen = |setup: &Setup, i: usize| -> Vec<(String, Vec<usize>)> {
        let people = setup.clients[i].0.people(documents[i]).unwrap();
        let ids = |p: &Presence| p.nodes.iter().map(|id| id.index()).collect();
        people.values().map(|p| (p.name.clone(), ids(p))).collect()
    };
    let person = |i: usize, nodes: &[usize]| (format!("person {i}"), nodes.to_vec());

    // Nobody hears about others before telling something
    present(&mut setup, 0, &[ROOT]);
    setup.deliver_all();
    assert_eq!(seen(&setup, 1), []);
    present(&mut setup, 1, &[]);
    setup.deliver_all();
    assert_eq!(seen(&setup, 0), [person(1, &[])]);
    assert_eq!(seen(&setup, 1), [person(0, &[0])]);
    assert_eq!(seen(&setup, 2), []);
    let events = setup.events(0);
    assert!(events.iter().any(|e| matches!(e, Event::People(_))));

    // A new node only has an id for others when the server has confirmed it
    let node = setup.edit(0, documents[0], |tx| tx.add_node("", ROOT));
    present(&mut setup, 0, &[node]);
    setup.deliver_all();
    assert_eq!(seen(&setup, 1), [person(0, &[1])]);
    // Only the last of many changes matters while the server has not answered
    for _ in 0..10 {
        present(&mut setup, 1, &[ROOT]);
        present(&mut setup, 1, &[node, NodeId::new(1)]);
    }
    let messages = std::iter::from_fn(|| setup.clients[1].0.next_message());
    let messages: Vec<_> = messages.collect();
    assert_eq!(messages.len(), 1);
    let connection = setup.clients[1].1;
    let actions = setup.server.receive(connection, &messages[0]);
    setup.to_clients.extend(actions);
    setup.deliver_all();
    assert_eq!(seen(&setup, 0), [person(1, &[1])]);

    // Those who leave are gone, whether they close the document or lose the connection
    setup.clients[1].0.close(documents[1]);
    setup.deliver_all();
    assert_eq!(seen(&setup, 0), []);
    present(&mut setup, 2, &[]);
    setup.deliver_all();
    assert_eq!(seen(&setup, 2), [person(0, &[1])]);
    let connection = setup.clients[0].1;
    let actions = setup.server.disconnect(connection);
    setup.to_clients.extend(actions);
    setup.clients[0].0.disconnected();
    assert_eq!(seen(&setup, 0), []);
    setup.deliver_all();
    assert_eq!(seen(&setup, 2), []);
}

/// Two people type in a text and see each other's cursor (SP19)
#[test]
fn cursors_in_a_text() {
    let (mut setup, documents) = Setup::new(2);
    setup.edit(0, documents[0], |tx| {
        tx.set_attribute(ROOT, "text", Text::from("one two"))
    });
    setup.deliver_all();
    let nodes = setup.clients[0].0.replica(documents[0]).unwrap().nodes();
    let attribute = nodes.attribute_names.get_index("text").unwrap();
    let cursor = |place: usize| Selection::cursor(at(attribute, place));
    for (i, head) in [(0, 3), (1, 7)] {
        let presence = Presence {
            name: format!("person {i}"),
            ..Default::default()
        };
        setup.clients[i].0.set_presence(documents[i], presence);
        setup.clients[i]
            .0
            .set_selection(documents[i], Some(cursor(head)));
    }
    setup.deliver_all();
    let seen = |setup: &Setup, i: usize| {
        let people = setup.clients[i].0.people(documents[i]).unwrap();
        let person = people.values().next().unwrap();
        person.selection.unwrap().head.at
    };
    assert_eq!((seen(&setup, 0), seen(&setup, 1)), (7, 3));

    let kind = |message: &[u8]| message[0];
    let type_at = |tx: &mut Transaction, letter: &str| {
        let head = tx.selection().unwrap().head.at;
        tx.splice_text(ROOT, "text", head, 0, letter, Inherit::Before)
    };
    // What isn't confirmed moves the others here as well
    setup.edit(0, documents[0], |tx| type_at(tx, "x"));
    assert_eq!((seen(&setup, 0), seen(&setup, 1)), (8, 3));
    // Typing is one message, and the server moves the cursor
    let messages = std::iter::from_fn(|| setup.clients[0].0.next_message());
    let messages: Vec<_> = messages.collect();
    assert_eq!(messages.len(), 1);
    let connection = setup.clients[0].1;
    let actions = setup.server.receive(connection, &messages[0]);
    setup.to_clients.extend(actions);
    setup.deliver_all();
    assert_eq!((seen(&setup, 0), seen(&setup, 1)), (8, 4));
    assert!(setup.clients[0].0.next_message().is_none());
    assert_eq!(kind(&messages[0]), 5);

    // Both at the same time, at the same place
    setup.clients[1]
        .0
        .set_selection(documents[1], Some(cursor(4)));
    setup.edit(0, documents[0], |tx| type_at(tx, "a"));
    setup.edit(1, documents[1], |tx| type_at(tx, "b"));
    setup.deliver_all();
    let text = |setup: &Setup, i: usize| {
        let nodes = setup.clients[i].0.replica(documents[i]).unwrap().nodes();
        at(attribute, 0).text.string_in(nodes).unwrap()
    };
    assert_eq!(text(&setup, 0), text(&setup, 1));
    for i in 0..2 {
        let letter = ["b", "a"][i];
        let end = text(&setup, i).find(letter).unwrap() + 1;
        assert_eq!(seen(&setup, i), end, "{}", text(&setup, i));
    }

    // Somebody replaces the text
    setup.edit(1, documents[1], |tx| {
        tx.set_attribute(ROOT, "text", Text::from("new"))
    });
    setup.deliver_all();
    assert!(seen(&setup, 0) <= 3 && seen(&setup, 1) <= 3);
}

#[test]
fn server_from_before_presence() {
    let mut client = Client::new("", "", Uuid::nil());
    let document = client.open("a");
    client.set_presence(document, Presence::default());
    client.connected();
    let error = RemoteError::new(ErrorCode::Unsupported, String::new());
    let replies = [
        ServerMessage::Connected {
            version: PROTOCOL_VERSION,
            server: String::new(),
            max_size: 1000,
            operations: vec![],
            names: vec![],
        },
        ServerMessage::Opened {
            channel: 1,
            id: None,
            start: 0,
            current: 0,
        },
        ServerMessage::Error(error),
    ];
    for (i, reply) in replies.iter().enumerate() {
        client.receive(&reply.encode(i as u64 + 1)).unwrap();
        assert!(client.next_message().is_some() || i == 2);
        while client.next_message().is_some() {}
    }
    assert_eq!(client.status(document), Some(Status::Live));
    let presence = Presence {
        name: "ö".repeat(200),
        nodes: vec![ROOT],
        selection: None,
    };
    client.set_presence(document, presence);
    assert_eq!(client.next_message(), None);
}

/// Damaged messages are either refused, or mean the same after encoding them again
#[test]
fn damaged_messages() {
    let presence = Presence {
        name: "ann".to_string(),
        nodes: vec![ROOT, NodeId::new(300)],
        selection: Some(Selection {
            anchor: at(1, 2),
            head: at(1, 300),
        }),
    };
    let client = ClientMessage::Present {
        channel: 1,
        presence: presence.clone(),
        revision: 0,
    };
    let server = ServerMessage::Person {
        channel: 1,
        person: 2,
        presence: Some(presence),
    };
    let submit = ClientMessage::Submit {
        channel: 1,
        transactions: vec![1; 20],
        places: vec![Place::Last, Place::After(NodeId::new(500))],
        revision: Some(300),
    };
    for bytes in [client.encode(3), server.encode(0), submit.encode(4)] {
        for i in 0..bytes.len() {
            for value in 0..=255 {
                let mut bytes = bytes.clone();
                bytes[i] = value;
                for bytes in [&bytes[..], &bytes[..i], &bytes[i..]] {
                    if let Ok((request, Some(message))) = ClientMessage::decode(bytes) {
                        let again = ClientMessage::decode(&message.encode(request)).unwrap();
                        assert_eq!(again, (request, Some(message)));
                    }
                    if let Ok((request, Some(message))) = ServerMessage::decode(bytes) {
                        let again = ServerMessage::decode(&message.encode(request)).unwrap();
                        assert_eq!(again, (request, Some(message)));
                    }
                }
            }
        }
    }
}

/// Before SP2, undo replaced the node, and what somebody else did to it at the same moment was lost
#[test]
fn undo_of_a_new_attribute_keeps_what_others_do() {
    let (mut setup, documents) = Setup::new(2);
    setup.edit(0, documents[0], |tx| tx.add_node("", ROOT));
    setup.deliver_all();
    let node = NodeId::new(1);
    setup.edit(0, documents[0], |tx| tx.set_string(node, "a", "x"));
    setup.deliver_all();
    setup.edit(1, documents[1], |tx| {
        tx.set_name(node, "theirs")?;
        tx.add_node("", node)
    });
    // This gets to the server first, but the first client doesn't know that when it undoes its edit
    let connection = setup.clients[1].1;
    let message = setup.clients[1].0.next_message().unwrap();
    let actions = setup.server.receive(connection, &message);
    setup.clients[0].0.undo(documents[0]);
    setup.to_clients.extend(actions);
    setup.deliver_all();
    for (i, document) in documents.iter().enumerate() {
        let nodes = setup.clients[i].0.replica(*document).unwrap().nodes();
        let node = nodes.get(node).unwrap();
        assert_eq!(node.get_name(), Some("theirs"));
        assert_eq!(node.children.len(), 1);
        assert!(node.attributes.is_empty());
    }
}

fn login() -> LoginInfo {
    LoginInfo {
        issuer: "https://auth.example.com".to_string(),
        client_id: "binc".to_string(),
        scopes: "openid profile".to_string(),
        audience: "https://binc.example.com".to_string(),
    }
}

/// The only message, which says why the connection is closed
fn refusal(actions: &[Action]) -> RemoteError {
    let [Action::Send(_, message), Action::Close(_)] = actions else {
        panic!("{actions:?}");
    };
    match ServerMessage::decode(message).unwrap() {
        (_, Some(ServerMessage::Error(e))) => e,
        other => panic!("{other:?}"),
    }
}

#[test]
fn logins() {
    let person = |id: &str| Person {
        id: id.to_string(),
        name: format!("Name of {id}"),
    };
    let new = |token| Server::new(Memory::default(), "test", token, 10_000).with_login(login());
    let mut server = new("");
    // An empty token is what everyone has who doesn't know where to log in
    let connection = server.connect();
    let e = refusal(&server.receive(connection, &connect(1, "").encode(1)));
    assert_eq!(
        (e.code, e.login),
        (ErrorCode::Token, Some(Box::new(login())))
    );

    // The shared token works next to the login
    let mut shared = new("secret");
    let connection = shared.connect();
    let actions = shared.receive(connection, &connect(1, "secret").encode(1));
    assert!(matches!(&actions[..], [Action::Send(..)]));

    let start = |server: &mut Server<Memory>, token: &str| {
        let connection = server.connect();
        let actions = server.receive(connection, &connect(1, token).encode(1));
        assert_eq!(actions, [Action::Check(connection, token.to_string())]);
        connection
    };
    // Nothing else is accepted in the meantime, not even another try
    let connection = start(&mut server, "a");
    let e = refusal(&server.receive(connection, &connect(1, "b").encode(2)));
    assert_eq!(e.code, ErrorCode::Malformed);
    assert_eq!(server.checked(connection, Ok(person("a"))), []);

    for code in [ErrorCode::Token, ErrorCode::NotAllowed, ErrorCode::TryLater] {
        let connection = start(&mut server, "a");
        let result = Err(RemoteError::new(code, "no"));
        let e = refusal(&server.checked(connection, result));
        assert_eq!(
            (e.code, e.login.is_some()),
            (code, code == ErrorCode::Token)
        );
    }

    let first = start(&mut server, "a");
    assert_eq!(server.checked(first, Ok(person("a"))).len(), 1);
    // Somebody else has the same session
    let other = start(&mut server, "b");
    let e = refusal(&server.checked(other, Ok(person("b"))));
    assert_eq!(e.code, ErrorCode::TryLater);
    let e = refusal(&server.expire(first));
    assert_eq!(
        (e.code, e.login),
        (ErrorCode::Token, Some(Box::new(login())))
    );
    assert_eq!(server.expire(first), []);
    let other = start(&mut server, "b");
    assert_eq!(server.checked(other, Ok(person("b"))).len(), 1);
}

#[test]
fn the_server_knows_the_names() {
    let mut setup = Setup {
        server: Server::new(Memory::default(), "test", "secret", 10_000).with_login(login()),
        clients: vec![],
        to_clients: vec![],
    };
    for (i, token) in ["secret", "a", "b"].into_iter().enumerate() {
        let mut client = Client::new("test", token, Uuid::from_u128(i as u128 + 1));
        client.connected();
        let connection = setup.server.connect();
        setup.clients.push((client, connection));
    }
    setup.deliver_all();
    assert!(
        setup.clients[0]
            .0
            .create("doc.binc", &mut Document::default())
            .unwrap()
    );
    setup.deliver_all();
    let documents: Vec<_> = setup
        .clients
        .iter_mut()
        .map(|(c, _)| c.open("doc.binc"))
        .collect();
    setup.deliver_all();
    for (i, document) in documents.iter().enumerate() {
        let info = TransactionInfo {
            author: "claimed".to_string(),
            message: "text".to_string(),
            ..TransactionInfo::default()
        };
        let client = &mut setup.clients[i].0;
        client
            .transact(*document, info, |tx| {
                tx.add_node("", ROOT)?;
                tx.add_comment(ROOT, None, 1, "claimed", "text")
            })
            .unwrap();
        let presence = Presence {
            name: "claimed".to_string(),
            nodes: vec![],
            selection: None,
        };
        client.set_presence(*document, presence);
        setup.deliver_all();
    }
    let stored = setup.stored();
    let authors = stored.journal.operations().iter().filter_map(|o| match o {
        Operation::Transaction { info, .. } if !info.message.is_empty() => {
            Some((info.author.as_str(), info.message.as_str()))
        }
        _ => None,
    });
    // One name is too long
    let long = "ä".repeat(120);
    let expected = [("claimed", "text"), ("Name of a", "text"), (&long, "text")];
    assert_eq!(authors.collect::<Vec<_>>(), expected);
    let comments = stored.nodes.comments();
    let comments: Vec<_> = comments
        .map(|c| (c.author.as_str(), c.text.as_str()))
        .collect();
    assert_eq!(comments, expected);
    let people = setup.clients[0].0.people(documents[0]).unwrap();
    let names: Vec<_> = people.values().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["Name of a", &long]);
    assert_eq!(setup.clients[0].0.names(), [] as [String; 0]);
    assert_eq!(setup.clients[2].0.names(), [long]);
}

/// A name belongs to the first person who came with it (SP27)
#[test]
fn nobody_takes_the_name_of_somebody_else() {
    let names = |storage: Memory, id: &str, name: &str| {
        let mut server = Server::new(storage, "test", "", 10_000).with_login(login());
        let connection = server.connect();
        server.receive(connection, &connect(1, "token").encode(1));
        let person = Person {
            id: id.to_string(),
            name: name.to_string(),
        };
        let actions = server.checked(connection, Ok(person));
        let [Action::Send(_, message)] = &actions[..] else {
            panic!("{actions:?}");
        };
        let Some(ServerMessage::Connected { names, .. }) =
            ServerMessage::decode(message).unwrap().1
        else {
            panic!("{message:?}");
        };
        (server.into_storage(), names)
    };
    let storage = Memory::default();
    let (storage, ann) = names(storage, "1", "Ann");
    let (storage, other) = names(storage, "2", "ann ");
    let (storage, new) = names(storage, "1", "Ann Berg");
    let (storage, third) = names(storage, "3", "Ann");
    assert_eq!(
        [ann, other, new, third],
        [
            vec!["Ann"],
            vec!["ann (2)"],
            vec!["Ann Berg", "Ann"],
            vec!["Ann (3)"]
        ]
    );

    // Somebody with the shared token says that they are Ann, and then that they are Ben
    let mut server = Server::new(storage, "test", "secret", 10_000).with_login(login());
    let mut client = Client::new("test", "secret", Uuid::from_u128(1));
    client.connected();
    let connection = server.connect();
    let mut setup = Setup {
        server,
        clients: vec![(client, connection)],
        to_clients: vec![],
    };
    setup.deliver_all();
    let mut document = Document::default();
    assert!(
        setup.clients[0]
            .0
            .create("doc.binc", &mut document)
            .unwrap()
    );
    setup.deliver_all();
    let document = setup.clients[0].0.open("doc.binc");
    setup.deliver_all();
    for author in ["Ann", "Ben"] {
        let info = TransactionInfo {
            author: author.to_string(),
            message: "text".to_string(),
            ..TransactionInfo::default()
        };
        let client = &mut setup.clients[0].0;
        let edit = |tx: &mut Transaction| {
            tx.add_node("", ROOT)?;
            tx.add_comment(ROOT, None, 1, author, "text")
        };
        client.transact(document, info, edit).unwrap();
        setup.deliver_all();
    }
    let stored = setup.stored();
    let authors = stored.journal.operations().iter().filter_map(|o| match o {
        Operation::Transaction { info, .. } if !info.message.is_empty() => Some(&info.author),
        _ => None,
    });
    assert_eq!(authors.collect::<Vec<_>>(), ["", "Ben"]);
    let authors = stored.nodes.comments().map(|c| &c.author);
    assert_eq!(authors.collect::<Vec<_>>(), ["", "Ben"]);
}

/// An edit of an array whose elements have moved in the meantime is rejected, instead of changing others (SP10)
/// A few bytes can describe an array that doesn't fit into the memory of the server
#[test]
fn arrays_have_a_limit() {
    let (mut setup, documents) = Setup::new(1);
    let size = |setup: &Setup| {
        let nodes = setup.stored().nodes;
        let key = nodes.attribute_names.get_index("list").unwrap();
        match nodes.root().get_attribute(key) {
            Some(AttributeValue::Array(a)) => a.size().to_vec(),
            other => panic!("{other:?}"),
        }
    };
    let is_rejected = |events: Vec<Event>| {
        let is_large =
            |e: &Event| matches!(e, Event::Rejected { reason, .. } if reason.contains("too large"));
        events.iter().any(is_large)
    };
    let zeros = |size: usize| Array::zeros(ElementType::U8, &[size]).unwrap();
    setup.edit(0, documents[0], |tx| {
        tx.set_attribute(ROOT, "list", zeros(1 << 30))
    });
    setup.deliver_all();
    assert!(!is_rejected(setup.events(0)));
    setup.edit(0, documents[0], |tx| {
        tx.splice_array(ROOT, "list", 0, 0, 0, &zeros(1))
    });
    setup.deliver_all();
    assert!(is_rejected(setup.events(0)));
    setup.edit(0, documents[0], |tx| {
        tx.set_attribute(ROOT, "list", zeros(1 << 40))
    });
    setup.deliver_all();
    assert!(is_rejected(setup.events(0)));
    assert_eq!(size(&setup), [1 << 30]);
}

#[test]
fn old_positions_in_arrays() {
    let array = |rows: &[u8]| Array::new(&[rows.len()], rows).unwrap();
    let rows = |setup: &Setup| {
        let nodes = setup.stored().nodes;
        let key = nodes.attribute_names.get_index("list").unwrap();
        match nodes.root().get_attribute(key) {
            Some(AttributeValue::Array(a)) => a.elements::<u8>().unwrap(),
            other => panic!("{other:?}"),
        }
    };
    let is_rejected = |events: Vec<Event>| {
        let is_old = |e: &Event| matches!(e, Event::Rejected { reason, .. } if reason.contains("in the array"));
        events.iter().any(is_old)
    };
    let update = |start: usize, value: u8| {
        move |tx: &mut Transaction| tx.update_array(ROOT, "list", &[start], &array(&[value]))
    };
    let splice = |start: usize, remove: usize, new: &'static [u8]| {
        move |tx: &mut Transaction| tx.splice_array(ROOT, "list", 0, start, remove, &array(new))
    };

    let (mut setup, documents) = Setup::new(2);
    setup.edit(0, documents[0], |tx| {
        tx.set_attribute(ROOT, "list", array(&[1, 2, 3]))
    });
    setup.deliver_all();

    // The server decides, because both are on their way at the same time
    setup.edit(0, documents[0], splice(0, 0, &[9]));
    setup.edit(1, documents[1], update(2, 30));
    setup.deliver_all();
    assert_eq!(rows(&setup), [9, 1, 2, 3]);
    assert!(is_rejected(setup.events(1)) && !is_rejected(setup.events(0)));

    // The client finds out before it can send the change, and also gives up what is based on it
    setup.edit(1, documents[1], |tx| tx.set_name(ROOT, "waits"));
    setup.deliver_to_server();
    setup.edit(1, documents[1], splice(4, 0, &[4]));
    setup.edit(1, documents[1], update(4, 5));
    setup.edit(1, documents[1], |tx| tx.set_name(ROOT, "stays"));
    setup.edit(0, documents[0], splice(0, 1, &[]));
    setup.deliver_all();
    assert_eq!(rows(&setup), [1, 2, 3]);
    assert!(is_rejected(setup.events(1)));
    assert_eq!(setup.stored().nodes.root().get_name(), Some("stays"));

    // Updates don't move anything, and several edits by the same client know about each other
    setup.edit(0, documents[0], update(0, 10));
    setup.edit(1, documents[1], splice(1, 1, &[20, 21]));
    setup.edit(1, documents[1], update(2, 22));
    setup.deliver_all();
    assert_eq!(rows(&setup), [10, 20, 22, 3]);

    // Undo is not possible any more after others have moved the elements, even if the size is the same
    setup.edit(0, documents[0], splice(0, 0, &[0]));
    setup.edit(0, documents[0], splice(4, 1, &[]));
    setup.deliver_all();
    setup.clients[1].0.undo(documents[1]);
    setup.clients[1].0.undo(documents[1]);
    setup.deliver_all();
    assert_eq!(rows(&setup), [0, 10, 20, 22]);
    setup.clients[0].0.undo(documents[0]);
    setup.deliver_all();
    assert_eq!(rows(&setup), [0, 10, 20, 22, 3]);
}

impl Setup {
    /// The server removes everything that is older than 10 ms, 1 s after the last time
    fn compact(&mut self, now: &mut u64) {
        *now += 1000;
        self.server.set_time(*now);
        self.to_clients.extend(self.server.tick());
        // Those that have the document open are told to connect again
        for action in std::mem::take(&mut self.to_clients) {
            match action {
                Action::Send(to, message) => {
                    let (client, _) = self.clients.iter_mut().find(|(_, c)| *c == to).unwrap();
                    let result = client.receive(&message);
                    assert!(
                        matches!(result, Err(ConnectionError::Refused(e)) if e.code == ErrorCode::TryLater)
                    );
                }
                Action::Close(id) => self.disconnect_client(id),
                other => panic!("{other:?}"),
            }
        }
    }

    fn disconnect_client(&mut self, id: ConnectionId) {
        self.server.disconnect(id);
        let (client, _) = self.clients.iter_mut().find(|(_, c)| *c == id).unwrap();
        client.disconnected();
    }

    fn connect_client(&mut self, i: usize) {
        self.clients[i].1 = self.server.connect();
        self.clients[i].0.connected();
        self.deliver_all();
    }
}

/// The server removes old history while one client has the document open, and another one has been away. Nobody loses
/// anything, not even edits with positions in arrays.
#[test]
fn old_history_is_removed() {
    let (mut setup, documents) = Setup::new(2);
    setup.server.set_time(5);
    setup.edit(0, documents[0], |tx| tx.set_name(ROOT, "no time"));
    setup.deliver_all();
    setup.server = setup.server.with_history(Some(10));
    let mut now = 1_000_000;
    setup.server.set_time(now);
    let list = |values: &[u8]| Array::new(&[values.len()], values).unwrap();
    setup.edit(0, documents[0], |tx| {
        tx.set_attribute(ROOT, "list", list(&[1, 2, 3]))?;
        tx.set_name(ROOT, "old")
    });
    setup.deliver_all();
    now += 1000;
    setup.server.set_time(now);
    let name = |name: &'static str| move |tx: &mut Transaction| tx.set_name(ROOT, name);
    setup.edit(1, documents[1], name("new"));
    setup.deliver_all();
    // The time comes from the server, because the clients didn't tell it. The first two are from before
    // the server removed anything.
    let times = |document: &Document| -> Vec<u64> {
        let operations = document.journal.operations().iter();
        let times = operations.filter_map(|o| match o {
            Operation::Transaction { info, .. } => Some(info.time),
            _ => None,
        });
        times.collect()
    };
    let stored = setup.stored();
    assert_eq!(times(&stored), [0, 0, 1_000_000, 1_001_000]);

    setup.disconnect_client(setup.clients[1].1);
    let update = |tx: &mut Transaction| tx.update_array(ROOT, "list", &[2], &list(&[30]));
    setup.edit(1, documents[1], update);
    setup.edit(0, documents[0], |tx| tx.set_string(ROOT, "other", "a"));
    setup.deliver_all();
    now -= 999;
    setup.compact(&mut now);
    let new = setup.stored();
    assert_eq!(new.id(), stored.id());
    assert!(new.journal.beginning() > 0);
    assert_eq!(times(&new), [1_000_000, 1_001_000, 1_001_000]);

    // Both connect again. The view is there all the time.
    assert_eq!(
        setup.clients[0].0.status(documents[0]),
        Some(Status::Offline)
    );
    let replica = setup.clients[0].0.replica(documents[0]).unwrap();
    assert_eq!(replica.nodes().root().get_name(), Some("new"));
    setup.connect_client(0);
    setup.connect_client(1);
    let events = setup.events(1);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Rejected { .. } | Event::Unclear(_)))
    );
    let nodes = setup.stored().nodes;
    match nodes
        .root()
        .get_attribute(nodes.attribute_names.get_index("list").unwrap())
    {
        Some(AttributeValue::Array(a)) => assert_eq!(a.elements::<u8>().unwrap(), [1, 2, 30]),
        other => panic!("{other:?}"),
    }
    for (i, document) in documents.iter().enumerate() {
        let replica = setup.clients[i].0.replica(*document).unwrap();
        assert_eq!(replica.hash(), setup.stored().hash());
    }

    // The first client can still undo what it did before, also with an array
    setup.clients[0].0.undo(documents[0]);
    setup.clients[0].0.undo(documents[0]);
    setup.deliver_all();
    let nodes = setup.stored().nodes;
    let list = nodes.attribute_names.get_index("list").unwrap();
    assert!(
        nodes.root().get_attribute(list).is_some(),
        "somebody has changed it since"
    );
    assert_eq!(nodes.root().get_name(), Some("new"));

    // There is nothing more to remove yet
    let before = setup.stored().hash();
    assert!(setup.server.tick().is_empty());
    assert_eq!(setup.stored().hash(), before);
}

/// A client sends a change, and the answer is lost. Then nobody changes the document for so long that all that this client
/// knew is removed. Only the user can tell whether the change is there.
#[test]
fn unclear_changes() {
    for (is_stored, sends_again) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut setup, documents) = Setup::new(2);
        setup.server = setup.server.with_history(Some(10));
        let mut now = 1_000_000;
        setup.server.set_time(now);
        let add = |name: &'static str| {
            move |tx: &mut Transaction| {
                let node = tx.add_node("item", ROOT)?;
                tx.set_name(node, name)
            }
        };
        setup.edit(0, documents[0], add("first"));
        setup.deliver_all();
        setup.edit(0, documents[0], add("sent"));
        if is_stored {
            setup.deliver_to_server();
            setup.to_clients.clear();
        } else {
            while setup.clients[0].0.next_message().is_some() {}
        }
        setup.disconnect_client(setup.clients[0].1);
        setup.edit(0, documents[0], add("not sent"));
        setup.disconnect_client(setup.clients[1].1);

        // It is removed when somebody opens the document
        now += 1000;
        setup.server.set_time(now);
        setup.connect_client(1);
        let document = setup.stored();
        assert_eq!(document.journal.beginning(), document.num_operations());
        setup.connect_client(0);
        assert!(
            setup
                .events(0)
                .iter()
                .any(|e| matches!(e, Event::Unclear(_)))
        );
        let client = &mut setup.clients[0].0;
        assert_eq!(client.replica(documents[0]).unwrap().unclear(), 1);
        let before = setup.stored().hash();
        assert_eq!(before, document.hash(), "nothing is sent before that");

        let client = &mut setup.clients[0].0;
        match sends_again {
            true => client.send_again(documents[0]),
            false => client.discard_unclear(documents[0]),
        }
        // A second time does nothing
        client.send_again(documents[0]);
        client.discard_unclear(documents[0]);
        setup.deliver_all();
        let mut expected = vec!["first"];
        expected.extend(is_stored.then_some("sent"));
        expected.extend(sends_again.then_some("sent"));
        expected.push("not sent");
        assert_eq!(names(&setup.stored()), expected);
        let replica = setup.clients[0].0.replica(documents[0]).unwrap();
        assert_eq!((replica.drafts().len(), replica.unclear()), (0, 0));
    }
}

/// The history on the server isn't the one that the stored changes were made with, but it goes on with the stored
/// document
#[test]
fn changes_from_a_later_revision() {
    let (mut setup, _) = Setup::new(1);
    let mut later = setup.stored();
    let stored = setup.stored();
    let list = |values: &[u8]| Array::new(&[values.len()], values).unwrap();
    setup.disconnect_client(setup.clients[0].1);
    later
        .transact(|tx| tx.set_attribute(ROOT, "list", list(&[1, 2, 3])))
        .unwrap();
    let mut replica = Replica::resume(Uuid::from_u128(8), later, Unconfirmed::default());
    replica
        .transact(|tx| tx.update_array(ROOT, "list", &[1], &list(&[9])))
        .unwrap();
    replica.transact(|tx| tx.set_name(ROOT, "name")).unwrap();
    let mut unconfirmed = replica.unconfirmed();
    unconfirmed.sent = 0;
    let replica = Replica::resume(Uuid::from_u128(9), stored, unconfirmed);
    assert_eq!(replica.nodes().root().get_name(), Some("name"));

    let mut client = Client::new("test", "secret", Uuid::from_u128(10));
    let document = client.open_replica("doc.binc", replica);
    setup.clients[0].0 = client;
    setup.connect_client(0);
    let reason = setup.events(0).into_iter().find_map(|e| match e {
        Event::Rejected { reason, .. } => Some(reason),
        _ => None,
    });
    assert!(reason.is_some());
    assert_eq!(setup.stored().nodes.root().get_name(), Some("name"));
    assert_eq!(setup.clients[0].0.status(document), Some(Status::Live));
}

/// The results of moving and deleting
fn answers(events: Vec<Event>) -> Vec<Result<(), RemoteError>> {
    let answers = events.into_iter().filter_map(|event| match event {
        Event::MovedTo { result, .. } | Event::Deleted { result, .. } => Some(result),
        _ => None,
    });
    answers.collect()
}

#[test]
fn moving_and_deleting() {
    let (mut setup, documents) = Setup::new(2);
    setup.server.set_time(1_798_045_262_123);
    let id = setup.stored().id();
    let path = |setup: &Setup, i: usize| {
        let path = setup.clients[i].0.path(documents[i]);
        path.unwrap().to_string()
    };
    let is_moved = |events: &[Event]| events.iter().any(|e| matches!(e, Event::Moved(_)));

    // The other client changes the document at the same time
    assert!(setup.clients[0].0.move_to("doc.binc", id, "a/b.binc"));
    setup.edit(1, documents[1], |tx| tx.add_node("one", ROOT));
    setup.deliver_all();
    assert_eq!(answers(setup.events(0)), [Ok(())]);
    assert!(is_moved(&setup.events(1)));
    assert_eq!(
        (path(&setup, 0), path(&setup, 1)),
        ("a/b.binc".into(), "a/b.binc".into())
    );

    // The answer got lost, and it is tried again
    setup.clients[0].0.move_to("doc.binc", id, "a/b.binc");
    setup.clients[0].0.move_to("doc.binc", None, "a/b.binc");
    setup.deliver_all();
    assert_eq!(answers(setup.events(0)), [Ok(()), Ok(())]);

    // A folder, while somebody edits
    setup.clients[0].0.delete("a", None);
    setup.deliver_to_server();
    setup.edit(1, documents[1], |tx| tx.add_node("two", ROOT));
    setup.deliver_all();
    let trash = ".trash/20261223T170102Z/a/b.binc";
    assert_eq!(
        (path(&setup, 0), path(&setup, 1)),
        (trash.into(), trash.into())
    );
    assert!(setup.clients[1].0.is_in_trash(documents[1]));
    assert_eq!(answers(setup.events(0)), [Ok(())]);

    // Whoever comes later finds it, and changes are still accepted
    let mut late = Client::new("test", "secret", Uuid::from_u128(9));
    late.connected();
    let connection = setup.server.connect();
    setup.clients.push((late, connection));
    let late = setup.clients[2].0.open("doc.binc");
    setup.deliver_all();
    assert_eq!(setup.clients[2].0.path(late), Some(trash));
    setup.edit(2, late, |tx| tx.add_node("three", ROOT));
    setup.deliver_all();
    let stored = Document::read(&mut setup.server.storage().0[trash].as_slice()).unwrap();
    assert_eq!(names(&stored).len(), 3);

    // Another one at the first path, which is only found without the id
    let create = |setup: &mut Setup, path: &str| {
        let client = &mut setup.clients[0].0;
        client.create(path, &mut Document::default()).unwrap();
        setup.deliver_all();
        let events = setup.events(0);
        let mut results = events.into_iter().filter_map(|e| match e {
            Event::Created { result, .. } => Some(result.map_err(|e| e.code)),
            _ => None,
        });
        results.next().unwrap()
    };
    assert_eq!(create(&mut setup, "doc.binc"), Ok(()));
    let new = ".trash/new.binc";
    assert_eq!(create(&mut setup, new), Err(ErrorCode::InvalidPath));

    let client = &mut setup.clients[0].0;
    client.delete("doc.binc", id);
    client.move_to(trash, id, "doc.binc");
    client.move_to(trash, id, ".trash/x");
    client.move_to(trash, id, "a/../b");
    client.move_to("nothing", None, "b");
    client.move_to(trash, id, "a/b.binc");
    client.move_to("a", None, "a/c");
    client.move_to("a/b.binc", id, "a/b.binc");
    // It is not in the trash any more
    client.delete("doc.binc", id);
    setup.deliver_all();
    let answers = answers(setup.events(0));
    let codes: Vec<_> = answers
        .iter()
        .map(|a| a.as_ref().map_err(|e| e.code))
        .collect();
    use ErrorCode::*;
    assert_eq!(
        codes,
        [
            Ok(&()),
            Err(AlreadyExists),
            Err(InvalidPath),
            Err(InvalidPath),
            Err(NotFound),
            Ok(&()),
            Err(InvalidPath),
            Ok(&()),
            Err(NotFound)
        ]
    );
    let error = answers.last().unwrap().as_ref().unwrap_err();
    assert_eq!(error.moved.as_deref(), Some("a/b.binc"));
    for i in 0..3 {
        let document = [documents[0], documents[1], late][i];
        let client = &setup.clients[i].0;
        assert_eq!(client.path(document), Some("a/b.binc"));
        assert_eq!(client.status(document), Some(Status::Live));
    }
}

#[test]
fn removed_for_good() {
    let (mut setup, documents) = Setup::new(2);
    setup.server.set_time(1_000_000);
    let present = Presence {
        name: "a".to_string(),
        nodes: vec![],
        selection: None,
    };
    setup.clients[1]
        .0
        .set_presence(documents[1], present.clone());
    setup.clients[0].0.delete("doc.binc", None);
    setup.deliver_all();
    let client = &mut setup.clients[0].0;
    let path = client.path(documents[0]).unwrap().to_string();
    client.delete(&path, None);
    client.delete(".trash", None);
    client.list(".trash", Details::NONE);
    setup.deliver_to_server();

    // On its way when the document is removed. The connection stays, and so does the change.
    setup.events(1);
    setup.edit(1, documents[1], |tx| tx.add_node("one", ROOT));
    setup.clients[1].0.set_presence(
        documents[1],
        Presence {
            nodes: vec![ROOT],
            ..present
        },
    );
    setup.deliver_all();
    assert_eq!(answers(setup.events(0)), [Ok(()), Ok(()), Ok(())]);
    let events = setup.events(1);
    let failed = events.iter().find_map(|e| match e {
        Event::Failed { error, .. } => Some(error.code),
        _ => None,
    });
    assert_eq!(failed, Some(ErrorCode::NotFound));
    let client = &mut setup.clients[1].0;
    assert_eq!(client.status(documents[1]), Some(Status::Failed));
    let replica = client.replica(documents[1]).unwrap();
    assert_eq!(replica.drafts().len(), 1);

    // It can be put back, with its history and the change
    let mut copy = replica.confirmed().clone();
    client.create("back.binc", &mut copy).unwrap();
    client.set_path(documents[1], "back.binc");
    client.retry(documents[1]);
    setup.deliver_all();
    let client = &setup.clients[1].0;
    assert_eq!(client.status(documents[1]), Some(Status::Live));
    assert_eq!(client.replica(documents[1]).unwrap().drafts().len(), 0);

    // A channel that never existed is a mistake
    let connection = setup.clients[1].1;
    let submit = ClientMessage::Submit {
        channel: 100,
        transactions: vec![],
        places: vec![],
        revision: None,
    };
    let actions = setup.server.receive(connection, &submit.encode(1000));
    assert_eq!(refusal(&actions).code, ErrorCode::Malformed);
}

#[test]
fn the_trash_is_emptied_by_age() {
    let (mut setup, documents) = Setup::new(1);
    setup.server = std::mem::replace(&mut setup.server, Server::new(Memory::default(), "", "", 0))
        .with_trash(Some(10_000));
    for (time, is_there) in [(1_000_000, true), (1_009_000, true), (1_012_000, false)] {
        setup.server.set_time(time);
        setup.clients[0].0.delete("doc.binc", None);
        setup.deliver_all();
        let actions = setup.server.tick();
        setup.to_clients.extend(actions);
        setup.deliver_all();
        let status = setup.clients[0].0.status(documents[0]);
        assert_eq!(status == Some(Status::Live), is_there);
        assert_eq!(setup.server.storage().0.is_empty(), !is_there);
    }
}

/// What a client knows about a folder: the paths, and the revision of each document
fn known(setup: &Setup, i: usize, folder: FolderId) -> Vec<(String, u64)> {
    let entries = setup.clients[i].0.folder(folder).unwrap().iter();
    let entries = entries.map(|(path, entry)| {
        let change = entry.last_change.as_ref();
        (path.clone(), change.map_or(0, |c| c.revision))
    });
    entries.collect()
}

/// What the server does from time to time
fn tell(setup: &mut Setup, time: u64) {
    setup.server.set_time(time);
    let actions = setup.server.tell();
    setup.to_clients.extend(actions);
    setup.deliver_all();
}

#[test]
fn following_a_folder() {
    let (mut setup, documents) = Setup::new(2);
    let create = |setup: &mut Setup, path: &str| {
        let client = &mut setup.clients[0].0;
        assert!(client.create(path, &mut Document::default()).unwrap());
        setup.deliver_all();
    };
    create(&mut setup, "team/a.binc");
    let details = Details::LAST_CHANGE;
    let client = &mut setup.clients[1].0;
    let all = client.follow("", true, details);
    let team = client.follow("team", false, details);
    let new = client.follow("new/inner", true, details);
    assert!(client.folder(all).is_none());
    setup.deliver_all();
    let known = |setup: &Setup, folder| known(setup, 1, folder);
    let is = |path: &str, revision| (path.to_string(), revision);
    let a = is("team/a.binc", 3);
    assert_eq!(known(&setup, all), [is("doc.binc", 3), is("team", 0), a]);
    assert_eq!(known(&setup, team), [is("a.binc", 3)]);
    assert_eq!(known(&setup, new), []);
    let folders = |setup: &mut Setup| {
        let events = setup.events(1).into_iter();
        let folders = events.filter_map(|e| match e {
            Event::Folder(id) => Some(id),
            _ => None,
        });
        folders.collect::<Vec<_>>()
    };
    assert_eq!(folders(&mut setup), [all, team, new]);

    // The first change is told at once, and those after it together
    setup.edit(0, documents[0], |tx| tx.set_name(ROOT, "1"));
    setup.deliver_all();
    tell(&mut setup, 10_000);
    assert_eq!(known(&setup, all)[0], is("doc.binc", 5));
    assert_eq!(folders(&mut setup), [all]);
    for i in 0..3 {
        setup.edit(0, documents[0], |tx| tx.add_node(&format!("{i}"), ROOT));
        setup.deliver_all();
        tell(&mut setup, 10_100);
    }
    assert_eq!(folders(&mut setup), []);
    assert_eq!(setup.server.next_time(), Some(11_000));
    tell(&mut setup, 11_000);
    assert_eq!(folders(&mut setup), [all]);
    let revision = setup.stored().num_operations() as u64;
    assert_eq!(known(&setup, all)[0], is("doc.binc", revision));
    assert_eq!(setup.server.next_time(), None);

    // A folder is moved, with an open document in it, to where somebody waits for one
    let client = &mut setup.clients[0].0;
    client.move_to("team", None, "new/inner");
    setup.deliver_all();
    tell(&mut setup, 13_000);
    let inner = [is("new", 0), is("new/inner", 0), is("new/inner/a.binc", 3)];
    assert_eq!(known(&setup, all)[1..], inner);
    assert_eq!(known(&setup, team), []);
    assert_eq!(known(&setup, new), [is("a.binc", 3)]);

    // What is in the trash is only for those who follow that
    let trash = setup.clients[1].0.follow(".trash", true, Details::NONE);
    setup.clients[0].0.delete("new/inner/a.binc", None);
    setup.deliver_all();
    tell(&mut setup, 15_000);
    assert_eq!(known(&setup, new), []);
    let paths: Vec<_> = known(&setup, trash).into_iter().map(|(p, _)| p).collect();
    assert_eq!(paths.len(), 4, "{paths:?}");
    assert!(paths[3].ends_with("Z/new/inner/a.binc"));
    setup.clients[0].0.delete(".trash", None);
    setup.deliver_all();
    tell(&mut setup, 17_000);
    assert_eq!(known(&setup, trash), []);

    // Nothing comes after the end, and what was known stays over a lost connection
    let client = &mut setup.clients[1].0;
    client.unfollow(all);
    client.unfollow(trash);
    assert!(client.folder(all).is_none());
    setup.deliver_all();
    setup.events(1);
    create(&mut setup, "team/b.binc");
    tell(&mut setup, 19_000);
    assert_eq!(folders(&mut setup), [team]);
    let (client, connection) = &mut setup.clients[1];
    setup.server.disconnect(*connection);
    client.disconnected();
    create(&mut setup, "team/c.binc");
    tell(&mut setup, 21_000);
    assert_eq!(known(&setup, team), [is("b.binc", 3)]);
    let connection = setup.server.connect();
    setup.clients[1].1 = connection;
    setup.clients[1].0.connected();
    setup.deliver_all();
    assert_eq!(known(&setup, team), [is("b.binc", 3), is("c.binc", 3)]);
    // Only for the one that is different now
    assert_eq!(folders(&mut setup), [team]);

    // An invalid path, and too many of them
    let client = &mut setup.clients[1].0;
    client.follow("a//b", true, details);
    setup.deliver_all();
    let failed = |e: &Event| matches!(e, Event::FolderFailed { error, .. } if error.code == ErrorCode::InvalidPath);
    assert!(setup.events(1).iter().any(failed));
}
