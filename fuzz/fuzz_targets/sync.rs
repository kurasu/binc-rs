#![no_main]
//! Neither the server nor a client may panic, whatever they receive

use binc::document::Document;
use binc::place::Place;
use binc_protocol::client::Client;
use binc_protocol::directory::names_in;
use binc_protocol::message::{ClientMessage, Details, Entry, Kind, PROTOCOL_VERSION, ServerMessage};
use binc_protocol::people::People;
use binc_protocol::moves::{Moves, after_move, is_below};
use binc_protocol::rights::{RIGHTS, Right, Rights, Who};
use binc_protocol::server::{ListRequest, Server, Storage};
use libfuzzer_sys::fuzz_target;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use uuid::Uuid;

#[derive(Default)]
struct Files {
    files: BTreeMap<String, Vec<u8>>,
    moves: Moves,
    people: People,
    had_rights: bool,
}

impl Files {
    fn file(&mut self, path: &str) -> io::Result<&mut Vec<u8>> {
        self.files.get_mut(path).ok_or(io::ErrorKind::NotFound.into())
    }

    fn below(&self, path: &str) -> Vec<String> {
        let paths = self.files.keys().filter(|p| is_below(p, path));
        paths.cloned().collect()
    }
}

impl Storage for Files {
    fn list(&mut self, list: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        let names = names_in(self.files.keys().map(String::as_str), &list.path, list.below);
        let entry = |(name, is_directory)| Entry { name, is_directory, ..Entry::default() };
        Some(Ok(names.into_iter().map(entry).collect()))
    }
    fn create(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        if !self.below(path).is_empty() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.files.insert(path.to_string(), data.to_vec());
        Ok(())
    }
    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.file(path).cloned()
    }
    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        self.file(path)?.extend(data);
        Ok(())
    }
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn truncate(&mut self, path: &str, length: u64) -> io::Result<()> {
        self.file(path)?.truncate(length as usize);
        Ok(())
    }
    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        *self.file(path)? = data.to_vec();
        Ok(())
    }
    fn find(&mut self, path: &str, _: Details) -> io::Result<Option<Entry>> {
        if let Some(data) = self.files.get(path) {
            let document = Document::read(&mut data.as_slice()).ok();
            let id = document.and_then(|document| document.id());
            let kind = Some(Kind::Document { id, document_type: None });
            return Ok(Some(Entry { kind, ..Entry::default() }));
        }
        let directory = Entry { is_directory: true, ..Entry::default() };
        Ok((!self.below(path).is_empty()).then_some(directory))
    }
    fn rename(&mut self, path: &str, new: &str) -> io::Result<()> {
        if !self.below(new).is_empty() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        for old in self.below(path) {
            let data = self.files.remove(&old).unwrap();
            self.files.insert(after_move(&old, path, new).unwrap(), data);
        }
        self.moves.add(path, new);
        Ok(())
    }
    fn remove(&mut self, path: &str) -> io::Result<()> {
        for old in self.below(path) {
            self.files.remove(&old);
        }
        let files = &self.files;
        self.moves.forget(|path| files.keys().any(|p| is_below(p, path)));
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
        let names = self.files.keys().filter_map(|path| path.strip_prefix(".trash/")?.split('/').next());
        let names: BTreeSet<_> = names.map(str::to_string).collect();
        Ok(names.into_iter().collect())
    }
    fn rights(&mut self) -> Vec<String> {
        let is_rights = |path: &&String| path.ends_with(RIGHTS);
        self.files.keys().filter(is_rights).cloned().collect()
    }
    fn had_rights(&self) -> bool {
        self.had_rights
    }
    fn note_rights(&mut self) -> io::Result<()> {
        self.had_rights = true;
        Ok(())
    }
}

/// Moves and deletes that work, which would rarely be found
fn move_or_delete(byte: u8, server: &Server<Files>) -> ClientMessage {
    let paths = ["a", "b/a", "b", "c/b"];
    let now = server.storage().files.keys().next();
    let path = match byte & 3 {
        0 => ".trash".to_string(),
        1 => paths[usize::from(byte >> 2 & 3)].to_string(),
        _ => now.map_or("a", String::as_str).to_string(),
    };
    let new_path = paths[usize::from(byte >> 4 & 3)].to_string();
    match byte & 64 {
        0 => ClientMessage::Move { path, id: None, new_path },
        _ => ClientMessage::Delete { path, id: None },
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok((request, Some(message))) = ClientMessage::decode(data) {
        let copy = ClientMessage::decode(&message.encode(request)).unwrap();
        assert_eq!(copy, (request, Some(message)));
    }
    if let Ok((request, Some(message))) = ServerMessage::decode(data) {
        let copy = ServerMessage::decode(&message.encode(request)).unwrap();
        assert_eq!(copy, (request, Some(message)));
    }

    // The first byte of each part is its size
    let mut server = Server::new(Files::default(), "", "", 1000);
    let connection = server.connect();
    let session = Uuid::from_u128(1);
    let connect = ClientMessage::Connect {
        versions: (PROTOCOL_VERSION, PROTOCOL_VERSION),
        client: String::new(),
        token: String::new(),
        session,
        number: 1,
    };
    let path = "a".to_string();
    let open = ClientMessage::Open {
        path: path.clone(),
        id: None,
        revision: 0,
        hash: None,
    };
    let mut document = Document::default();
    document.get_or_assign_id().unwrap();
    let mut operations = vec![];
    let range = 0..document.num_operations();
    document.journal.write_operations(range, &mut operations).unwrap();
    let create = ClientMessage::Create { path, operations };
    for message in [connect, create, open] {
        server.receive(connection, &message.encode(1));
    }
    // Half of them have a folder with rights, and a channel for those
    if let Some(byte) = data.first() && byte & 1 == 1 {
        let all = [Right::None, Right::Read, Right::Write, Right::Manage];
        let right = all[usize::from(byte >> 1 & 3)];
        let group = Who::Group("group".to_string());
        let rights = Rights(vec![(group, Right::Manage), (Who::Everybody, right)]);
        let rights = rights.to_document().unwrap();
        let mut operations = vec![];
        let range = 0..rights.num_operations();
        rights.journal.write_operations(range, &mut operations).unwrap();
        let path = format!("b/{RIGHTS}");
        let create = ClientMessage::Create { path: path.clone(), operations };
        let open = ClientMessage::Open { path, id: None, revision: 0, hash: None };
        for message in [create, open] {
            server.receive(connection, &message.encode(1));
        }
    }
    let mut client = Client::new("", "", session);
    client.connected();
    client.open("a");
    let connected = ServerMessage::Connected {
        version: PROTOCOL_VERSION,
        server: String::new(),
        max_size: 1000,
        operations: vec![],
        names: vec![],
    };
    client.receive(&connected.encode(1)).unwrap();

    let mut rest = data;
    while let Some((size, tail)) = rest.split_first() {
        let (message, tail) = tail.split_at(tail.len().min(usize::from(*size)));
        rest = tail;
        server.receive(connection, message);
        if let [byte] = message {
            let message = move_or_delete(*byte, &server);
            server.receive(connection, &message.encode(3));
        }
        // It can also be operations, which would otherwise rarely be found
        let transactions = message.to_vec();
        let submit = ClientMessage::Submit {
            channel: 1,
            transactions,
            places: message.iter().map(|b| Place::from_number(u64::from(*b))).collect(),
            revision: Some(1),
        };
        server.receive(connection, &submit.encode(2));
        let _ = client.receive(message);
    }

    // Whatever the server has stored can be read again, also after it has removed some history
    let read = |storage: &Files| -> Vec<_> {
        let documents = storage.files.values().map(|data| Document::read(&mut data.as_slice()).unwrap());
        documents.map(|document| document.nodes.root().children.clone()).collect()
    };
    let before = read(server.storage());
    let mut server = server.with_history(Some(1));
    server.set_time(1 << 40);
    server.tick();
    assert_eq!(before, read(&server.into_storage()));
});
