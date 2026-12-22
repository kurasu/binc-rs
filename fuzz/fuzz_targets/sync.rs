#![no_main]
//! Neither the server nor a client may panic, whatever they receive

use binc::document::Document;
use binc::place::Place;
use binc_protocol::client::Client;
use binc_protocol::message::{ClientMessage, Entry, PROTOCOL_VERSION, ServerMessage};
use binc_protocol::server::{ListRequest, Server, Storage};
use libfuzzer_sys::fuzz_target;
use std::io;
use uuid::Uuid;

struct OneFile(Vec<u8>);

impl Storage for OneFile {
    fn list(&mut self, _: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        Some(Ok(vec![]))
    }
    fn create(&mut self, _: &str, data: &[u8]) -> io::Result<()> {
        self.0 = data.to_vec();
        Ok(())
    }
    fn read(&mut self, _: &str) -> io::Result<Vec<u8>> {
        Ok(self.0.clone())
    }
    fn append(&mut self, _: &str, data: &[u8]) -> io::Result<()> {
        self.0.extend(data);
        Ok(())
    }
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn truncate(&mut self, _: &str, length: u64) -> io::Result<()> {
        self.0.truncate(length as usize);
        Ok(())
    }

    fn replace(&mut self, _: &str, data: &[u8]) -> io::Result<()> {
        self.0 = data.to_vec();
        Ok(())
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
    let mut server = Server::new(OneFile(vec![]), "", "", 1000);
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
    let mut client = Client::new("", "", session);
    client.connected();
    client.open("a");
    let connected = ServerMessage::Connected {
        version: PROTOCOL_VERSION,
        server: String::new(),
        max_size: 1000,
        operations: vec![],
    };
    client.receive(&connected.encode(1)).unwrap();

    let mut rest = data;
    while let Some((size, tail)) = rest.split_first() {
        let (message, tail) = tail.split_at(tail.len().min(usize::from(*size)));
        rest = tail;
        server.receive(connection, message);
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
    let before = Document::read(&mut server.storage().0.as_slice()).unwrap();
    let mut server = server.with_history(Some(1));
    server.set_time(1 << 40);
    server.tick();
    let after = Document::read(&mut server.into_storage().0.as_slice()).unwrap();
    assert_eq!(before.nodes.root().children, after.nodes.root().children);
});
