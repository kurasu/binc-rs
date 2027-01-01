//! Who may do what (SP27). What somebody may not read must not exist for them, so some tests look at every byte that they get.

mod common;

use binc::document::Document;
use binc::node_id::NodeId;
use binc::operation::TransactionInfo;
use binc_protocol::client::{Client, DocumentId, Event, FolderId, Status};
use binc_protocol::message::{
    ClientMessage, Details, ErrorCode, LoginInfo, Presence, ServerMessage,
};
use binc_protocol::rights::{RIGHTS, Right, Rights, RightsConfig, Who};
use binc_protocol::server::{Action, ConnectionId, Person, Server};
use common::{KEEP, Memory};
use std::collections::BTreeMap;
use uuid::Uuid;

const ROOT: NodeId = NodeId::ROOT_NODE;

fn person(id: &str) -> Person {
    Person {
        id: id.to_string(),
        name: format!("Name of {id}"),
        groups: vec![format!("group of {id}"), "all".to_string()],
    }
}

fn login() -> LoginInfo {
    LoginInfo {
        issuer: "https://auth.example.com".to_string(),
        client_id: "binc".to_string(),
        scopes: "openid".to_string(),
        audience: "https://binc.example.com".to_string(),
    }
}

fn rights(all: &[(&str, Right)]) -> Document {
    let who = |name: &str| match name.split_once(' ') {
        Some(("group", _)) => Who::Group(name.to_string()),
        _ if name == "all" => Who::Group(name.to_string()),
        _ if name == "*" => Who::Everybody,
        _ => Who::Person(format!("Name of {name}")),
    };
    let all = all.iter().map(|(name, right)| (who(name), *right));
    Rights(all.collect()).to_document().unwrap()
}

fn document(name: &str) -> Document {
    let mut document = Document::default();
    document.get_or_assign_id().unwrap();
    let edit = document.transact(|tx| tx.set_name(ROOT, name));
    edit.unwrap();
    document
}

fn data(document: &Document) -> Vec<u8> {
    let mut data = vec![];
    document.write(&mut data).unwrap();
    data
}

fn operations(document: &Document) -> Vec<u8> {
    let mut data = vec![];
    let all = 0..document.num_operations();
    document.journal.write_operations(all, &mut data).unwrap();
    data
}

/// A server on which people do things one after the other
struct Setup {
    server: Server<Memory>,
    clients: Vec<(String, Client, ConnectionId)>,
    /// Everything that each of them has received
    received: Vec<Vec<u8>>,
    now: u64,
}

impl Setup {
    fn new(files: &[(&str, Document)], config: RightsConfig, people: &[&str]) -> Setup {
        let mut memory = Memory {
            4: true,
            ..Memory::default()
        };
        for (path, document) in files {
            memory.0.insert(path.to_string(), data(document));
            memory.keep_directories(path);
        }
        for id in ["reader", "writer", "manager"].iter().chain(people) {
            memory.2.add(id, &person(id).name);
        }
        let server = Server::new(memory, "test", "shared", 100_000);
        let mut setup = Setup {
            server: server.with_login(login()).with_rights(config),
            clients: vec![],
            received: vec![],
            now: 1_800_000_000_000,
        };
        setup.server.set_time(setup.now);
        people.iter().for_each(|id| _ = setup.add(id));
        setup
    }

    fn add(&mut self, id: &str) -> usize {
        let session = Uuid::from_u128(self.clients.len() as u128 + 1);
        let mut client = Client::new("test", id, session);
        client.connected();
        let connection = self.server.connect();
        self.clients.push((id.to_string(), client, connection));
        self.received.push(vec![]);
        self.deliver();
        self.clients.len() - 1
    }

    fn act(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Send(to, message) => {
                    let i = self.clients.iter().position(|c| c.2 == to).unwrap();
                    self.received[i].extend(&message);
                    self.clients[i].1.receive(&message).unwrap();
                }
                Action::Check(connection, token) => {
                    let actions = self.server.checked(connection, Ok(person(&token)));
                    self.act(actions);
                }
                Action::Close(_) => panic!("closed"),
            }
        }
    }

    /// Everything that is on its way, until nothing is any more
    fn deliver(&mut self) {
        loop {
            let mut is_quiet = true;
            for i in 0..self.clients.len() {
                while let Some(message) = self.clients[i].1.next_message() {
                    is_quiet = false;
                    let actions = self.server.receive(self.clients[i].2, &message);
                    self.act(actions);
                }
            }
            self.now += 2000;
            self.server.set_time(self.now);
            let actions = self.server.tell();
            is_quiet &= actions.is_empty();
            self.act(actions);
            if is_quiet {
                return;
            }
        }
    }

    fn client(&mut self, id: &str) -> &mut Client {
        let found = self.clients.iter_mut().find(|c| c.0 == id);
        &mut found.unwrap().1
    }

    fn events(&mut self, id: &str) -> Vec<Event> {
        let client = self.client(id);
        std::iter::from_fn(|| client.next_event()).collect()
    }

    /// Whether it worked
    fn create(&mut self, id: &str, path: &str, document: &mut Document) -> Result<(), ErrorCode> {
        self.events(id);
        assert!(self.client(id).create(path, document).unwrap());
        self.deliver();
        self.result(id)
    }

    fn move_to(&mut self, id: &str, path: &str, new: &str) -> Result<(), ErrorCode> {
        self.events(id);
        assert!(self.client(id).move_to(path, None, new));
        self.deliver();
        self.result(id)
    }

    fn delete(&mut self, id: &str, path: &str) -> Result<(), ErrorCode> {
        self.events(id);
        assert!(self.client(id).delete(path, None));
        self.deliver();
        self.result(id)
    }

    fn result(&mut self, id: &str) -> Result<(), ErrorCode> {
        let mut results = self.events(id).into_iter().filter_map(|e| match e {
            Event::Created { result, .. }
            | Event::MovedTo { result, .. }
            | Event::Deleted { result, .. } => Some(result.map_err(|e| e.code)),
            _ => None,
        });
        results.next().unwrap()
    }

    fn list(&mut self, id: &str, path: &str) -> Result<Vec<String>, ErrorCode> {
        self.events(id);
        assert!(self.client(id).list(path, Details::ALL));
        self.deliver();
        let mut lists = self.events(id).into_iter().filter_map(|e| match e {
            Event::Listing { result, .. } => Some(result),
            _ => None,
        });
        let list = lists.next().unwrap();
        list.map(|l| l.into_iter().map(|e| e.name).collect())
            .map_err(|e| e.code)
    }

    fn open(&mut self, id: &str, path: &str) -> DocumentId {
        let document = self.client(id).open(path);
        self.deliver();
        document
    }

    fn names(&mut self, id: &str, folder: FolderId) -> Vec<String> {
        let entries = self.client(id).folder(folder).unwrap();
        entries.keys().cloned().collect()
    }

    /// Change the rights of a folder
    fn set(&mut self, id: &str, path: &str, name: &str, right: &str) -> Vec<Event> {
        let document = self.open(id, path);
        self.events(id);
        let edit = self
            .client(id)
            .transact(document, TransactionInfo::default(), |tx| {
                let node = tx.nodes().root().children.iter().copied();
                let mut nodes =
                    node.filter(|n| tx.nodes().get(*n).unwrap().get_name() == Some(name));
                let node = match nodes.next() {
                    Some(node) => node,
                    None => {
                        let node = tx.add_node("person", ROOT)?;
                        tx.set_name(node, name)?;
                        node
                    }
                };
                match right {
                    "" => tx.remove_node(node),
                    right => tx.set_string(node, "may", right),
                }
            });
        edit.unwrap();
        self.deliver();
        let events = self.events(id);
        self.client(id).close(document);
        self.deliver();
        events
    }
}

const WHO: [(&str, Right); 3] = [
    ("reader", Right::Read),
    ("writer", Right::Write),
    ("manager", Right::Manage),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Done,
    NotFound,
    NoRight,
    /// Has nothing to do with rights
    Any,
}

/// What should become of a message about something in a folder with rights. **New messages have to be added here.**
fn expected(message: &ClientMessage, right: Right) -> Outcome {
    let needs = |need: Right| match right {
        Right::None => Outcome::NotFound,
        right if right < need => Outcome::NoRight,
        _ => Outcome::Done,
    };
    match message {
        ClientMessage::List { .. } | ClientMessage::Open { .. } => needs(Right::Read),
        // What isn't there can be followed as well
        ClientMessage::Follow { .. } => Outcome::Done,
        ClientMessage::Create { .. } if right == Right::None => Outcome::NoRight,
        ClientMessage::Create { .. } => needs(Right::Write),
        ClientMessage::Move { path, .. } | ClientMessage::Delete { path, .. } => {
            let is_manage = path.ends_with(RIGHTS) || path.starts_with(".trash");
            let is_delete = matches!(message, ClientMessage::Delete { .. });
            let is_manage = is_manage && (is_delete || path.ends_with(RIGHTS));
            needs(if is_manage {
                Right::Manage
            } else {
                Right::Write
            })
        }
        // These need a channel, which only those have who may read
        ClientMessage::Submit { .. } => match right {
            Right::None => Outcome::Any,
            right if right < Right::Write => Outcome::NoRight,
            _ => Outcome::Done,
        },
        ClientMessage::Present { .. } | ClientMessage::Close { .. } => match right {
            Right::None => Outcome::Any,
            _ => Outcome::Done,
        },
        ClientMessage::Connect { .. } | ClientMessage::Unfollow { .. } => Outcome::Any,
    }
}

fn files() -> Vec<(&'static str, Document)> {
    vec![
        ("open.binc", document("open")),
        ("p/.rights.binc", rights(&WHO)),
        ("p/doc.binc", document("doc")),
        ("p/sub/deep.binc", document("deep")),
    ]
}

/// The answer to a message, and what else the client gets
fn send(
    server: &mut Server<Memory>,
    connection: ConnectionId,
    message: &ClientMessage,
) -> (ServerMessage, Vec<ServerMessage>) {
    let actions = server.receive(connection, &message.encode(7));
    let mut answers = vec![];
    let mut others = vec![];
    for action in actions {
        let Action::Send(to, bytes) = action else {
            panic!("{message:?}: {action:?}");
        };
        match ServerMessage::decode(&bytes).unwrap() {
            (7, Some(answer)) => answers.push(answer),
            (0, Some(other)) if to == connection => others.push(other),
            _ => {}
        }
    }
    (answers.pop().unwrap(), others)
}

#[test]
fn every_message_with_every_right() {
    let edit = |tx: &mut binc::transaction::Transaction| tx.set_name(ROOT, "changed");
    let connect = |server: &mut Server<Memory>, id: Option<&str>, token: &str| {
        let connection = server.connect();
        let message = ClientMessage::Connect {
            versions: (1, 9),
            client: "test".to_string(),
            token: token.to_string(),
            session: Uuid::from_u128(u128::from(connection)),
            number: 1,
        };
        server.receive(connection, &message.encode(1));
        if let Some(id) = id {
            server.checked(connection, Ok(person(id)));
        }
        connection
    };
    let people = [
        (Some("stranger"), Right::None),
        (None, Right::None),
        (Some("reader"), Right::Read),
        (Some("writer"), Right::Write),
        (Some("manager"), Right::Manage),
        // Who is only in the settings
        (Some("boss"), Right::Manage),
    ];
    for (id, right) in people {
        let token = id.unwrap_or("shared");
        let start = || {
            let config = RightsConfig {
                manager_users: vec!["boss".to_string()],
                ..RightsConfig::default()
            };
            let mut setup = Setup::new(&files(), config, &["manager"]);
            assert_eq!(setup.delete("manager", "p/sub"), Ok(()));
            let mut server = setup.server;
            let connection = connect(&mut server, id, token);
            (server, connection)
        };
        let server = start().0;
        let trash = server.storage().0.keys().find(|p| p.ends_with("deep.binc"));
        let trash = trash.unwrap().clone();
        let info = TransactionInfo {
            id: Some(Uuid::from_u128(5)),
            ..TransactionInfo::default()
        };
        let mut change = Document::default();
        change.transact_with(info, edit).unwrap();

        let path = |path: &str| path.to_string();
        let open = |path: &str| ClientMessage::Open {
            path: path.to_string(),
            id: None,
            revision: 0,
            hash: None,
        };
        let with_rights = rights(&[("writer", Right::Manage)]);
        let all_directories = ["p", "p/sub2", &trash[..trash.len() - "/deep.binc".len()]];
        let mut messages = vec![];
        for directory in [all_directories[0], all_directories[2]] {
            messages.push(ClientMessage::List {
                path: path(directory),
                details: Details::ALL,
            });
            messages.push(ClientMessage::Follow {
                path: path(directory),
                below: true,
                details: Details::ALL,
            });
        }
        for file in ["p/doc.binc", "p/.rights.binc", &trash] {
            messages.push(open(file));
            messages.push(ClientMessage::Delete {
                path: path(file),
                id: None,
            });
            messages.push(ClientMessage::Move {
                path: path(file),
                id: None,
                new_path: path(match file {
                    "p/.rights.binc" => "new/.rights.binc",
                    _ => "moved.binc",
                }),
            });
        }
        messages.push(ClientMessage::Create {
            path: path("p/new.binc"),
            operations: operations(&document("new")),
        });
        messages.push(ClientMessage::Create {
            path: path("p/sub2/.rights.binc"),
            operations: operations(&with_rights),
        });
        for path in ["p/doc.binc", "p/.rights.binc"] {
            // Only after `Open`, see below
            messages.push(open(path));
        }
        let count = messages.len();
        for (i, message) in messages.iter().enumerate() {
            let (mut server, connection) = start();
            let before = server.storage().0.clone();
            let (answer, others) = send(&mut server, connection, message);
            check(message, right, &answer, token);
            if right == Right::None {
                // The same as for what really isn't there, with the same text
                let hidden = |text: String| text.replace("p/", "q/").replace("\"p\"", "\"q\"");
                let mut other = files();
                other.retain(|(path, _)| !path.starts_with("p/"));
                let mut setup = Setup::new(&other, RightsConfig::default(), &[]);
                let connection = connect(&mut setup.server, id, token);
                if !matches!(message, ClientMessage::Create { .. }) {
                    let (real, _) = send(&mut setup.server, connection, message);
                    assert_eq!(hidden(format!("{real:?}")), hidden(format!("{answer:?}")));
                }
                assert!(others.is_empty(), "{token}: {message:?}: {others:?}");
            }
            if expected(message, right) != Outcome::Done {
                assert_eq!(server.storage().0, before, "{token}: {message:?}");
            }
            if i + 2 < count {
                continue;
            }

            // What can be done with a document that is open
            let ClientMessage::Open { path, .. } = message else {
                unreachable!()
            };
            let is_rights = path.ends_with(RIGHTS);
            let may = others.iter().find_map(|m| match m {
                ServerMessage::May { channel: 1, right } => Some(*right),
                _ => None,
            });
            let in_document = match is_rights && right < Right::Manage {
                true => right.min(Right::Read),
                false => right,
            };
            assert_eq!(may, Some(in_document).filter(|r| *r != Right::None));
            if right == Right::None {
                continue;
            }
            let messages = [
                ClientMessage::Submit {
                    channel: 1,
                    transactions: operations(&change),
                    places: vec![],
                    revision: None,
                },
                ClientMessage::Present {
                    channel: 1,
                    presence: Presence::default(),
                    revision: 0,
                },
                ClientMessage::Close { channel: 1 },
            ];
            for message in messages {
                let before = server.storage().0.clone();
                let (answer, _) = send(&mut server, connection, &message);
                check(&message, in_document, &answer, token);
                let is_changed = server.storage().0 != before;
                let is_submit = matches!(message, ClientMessage::Submit { .. });
                assert_eq!(is_changed, is_submit && in_document >= Right::Write);
            }
        }
    }
}

fn check(message: &ClientMessage, right: Right, answer: &ServerMessage, who: &str) {
    let outcome = match answer {
        ServerMessage::Error(e) => match e.code {
            ErrorCode::NotFound => {
                assert_eq!(e.moved, None);
                Outcome::NotFound
            }
            ErrorCode::NoRight => Outcome::NoRight,
            _ => panic!("{who}: {message:?}: {e:?}"),
        },
        ServerMessage::Accepted {
            rejected: Some(_), ..
        } => Outcome::NoRight,
        ServerMessage::Accepted { .. } => Outcome::Done,
        _ => Outcome::Done,
    };
    let expected = expected(message, right);
    if expected != Outcome::Any {
        assert_eq!(outcome, expected, "{who}: {message:?}: {answer:?}");
    }
}

#[test]
fn a_private_folder() {
    let people = ["ann", "ben", "cem"];
    let files = [("open/a.binc", document("a"))];
    let mut setup = Setup::new(&files, RightsConfig::default(), &people);
    let mut follows = BTreeMap::new();
    for id in people {
        for (path, below) in [
            ("", true),
            ("", false),
            ("open", false),
            ("open/secret", true),
        ] {
            let follow = setup.client(id).follow(path, below, Details::ALL);
            follows.insert((id, path, below), follow);
        }
    }
    setup.deliver();
    let path = "open/secret/.rights.binc";
    let mut only_ann = rights(&[("ann", Right::Manage)]);
    assert_eq!(setup.create("ann", path, &mut only_ann), Ok(()));
    let mut secret = document("secret");
    assert_eq!(
        setup.create("ann", "open/secret/secret.binc", &mut secret),
        Ok(())
    );
    assert_eq!(setup.list("ann", "open").unwrap(), ["a.binc", "secret"]);
    let top = follows[&("ann", "", true)];
    let all = [
        "open",
        "open/a.binc",
        "open/secret",
        "open/secret/secret.binc",
    ];
    assert_eq!(setup.names("ann", top), all);

    let is_secret = |setup: &Setup, i: usize| {
        let text = b"secret";
        !setup.received[i].windows(text.len()).any(|w| w == text)
    };
    for id in ["ben", "cem"] {
        assert_eq!(setup.list(id, "open").unwrap(), ["a.binc"]);
        assert_eq!(setup.names(id, follows[&(id, "", true)]), all[..2]);
    }
    // Ben comes in, and a name in another way of writing is the same
    setup.events("ben");
    setup.set("ann", path, "NAME OF BEN", "read");
    assert_eq!(setup.names("ben", follows[&("ben", "", true)]), all);
    let inside = follows[&("ben", "open/secret", true)];
    assert_eq!(setup.names("ben", inside), ["secret.binc"]);
    let document = setup.open("ben", "open/secret/secret.binc");
    assert_eq!(setup.client("ben").right(document), Some(Right::Read));
    // He can't change anything
    let edit = |tx: &mut binc::transaction::Transaction| tx.set_name(ROOT, "changed");
    let info = TransactionInfo::default();
    setup.events("ben");
    setup
        .client("ben")
        .transact(document, info.clone(), edit)
        .unwrap();
    setup.deliver();
    let events = setup.events("ben");
    assert!(events.iter().any(|e| matches!(e, Event::Rejected { .. })));
    assert_eq!(setup.delete("ben", "open/secret"), Err(ErrorCode::NoRight));
    // Nor can others take the folder above it away
    assert_eq!(setup.delete("cem", "open"), Err(ErrorCode::NoRight));
    assert_eq!(
        setup.move_to("cem", "open", "away"),
        Err(ErrorCode::NoRight)
    );

    setup.set("ann", path, "NAME OF BEN", "write");
    assert_eq!(setup.client("ben").right(document), Some(Right::Write));
    setup.client("ben").transact(document, info, edit).unwrap();
    setup.deliver();
    assert!(setup.server.storage().0["open/secret/secret.binc"].ends_with(b"changed"));

    // And is out again
    setup.events("ben");
    setup.set("ann", path, "NAME OF BEN", "");
    assert_eq!(setup.client("ben").status(document), Some(Status::Failed));
    let events = setup.events("ben");
    let is_told =
        |e: &Event| matches!(e, Event::Failed { error, .. } if error.code == ErrorCode::NoRight);
    assert!(events.iter().any(is_told), "{events:?}");
    assert_eq!(setup.names("ben", follows[&("ben", "", true)]), all[..2]);
    assert!(setup.names("ben", inside).is_empty());
    assert!(
        !setup
            .names("ben", follows[&("ben", "open", false)])
            .contains(&"secret".to_string())
    );

    // Ann moves a document there that others have open
    let open = setup.open("cem", "open/a.binc");
    setup.events("cem");
    assert_eq!(
        setup.move_to("ann", "open/a.binc", "open/secret/a.binc"),
        Ok(())
    );
    assert_eq!(setup.client("cem").status(open), Some(Status::Failed));
    assert_eq!(setup.client("cem").path(open), Some("open/a.binc"));
    assert_eq!(
        setup.move_to("ann", "open/secret/a.binc", "open/b.binc"),
        Ok(())
    );
    assert_eq!(setup.list("cem", "open").unwrap(), ["b.binc"]);
    assert_eq!(setup.delete("ann", "open/secret"), Ok(()));
    assert_eq!(setup.list("cem", ".trash").unwrap(), [] as [&str; 0]);
    assert_eq!(setup.list("ann", ".trash").unwrap().len(), 1);
    // Cem has never heard of it
    assert!(is_secret(&setup, 2));
    assert!(!is_secret(&setup, 1));
}

#[test]
fn what_the_server_refuses() {
    let people = ["ann", "ben"];
    let boss = RightsConfig {
        manager_groups: vec!["group of boss".to_string()],
        ..RightsConfig::default()
    };
    let files = [("open/a.binc", document("a"))];
    let mut setup = Setup::new(&files, boss, &["ann", "ben", "boss"]);
    let invalid = Err(ErrorCode::InvalidDocument);
    let ann = [("ann", Right::Manage)];
    for document in [
        &mut document("no rights"),
        &mut rights(&[]),
        &mut rights(&[("ann", Right::Write)]),
        // Somebody else could take the name
        &mut rights(&[("ann", Right::Manage), ("dora", Right::Read)]),
    ] {
        assert_eq!(setup.create("ann", "new/.rights.binc", document), invalid);
    }
    assert_eq!(
        setup.create("ann", "new/.rights.binc", &mut rights(&ann)),
        Ok(())
    );
    // A folder that is there belongs to those who may manage it
    for path in ["open/.rights.binc", ".rights.binc"] {
        let result = setup.create("ann", path, &mut rights(&ann));
        assert_eq!(result, Err(ErrorCode::NoRight));
    }
    let mut all = rights(&[("boss", Right::Manage), ("group of ben", Right::Write)]);
    assert_eq!(setup.create("boss", ".rights.binc", &mut all), Ok(()));
    // It counts for what is in the folder, but not where there is a nearer one
    assert_eq!(setup.list("ann", "").unwrap(), ["new"]);
    assert_eq!(setup.list("ben", "").unwrap(), ["open"]);
    assert_eq!(setup.list("ann", "open"), Err(ErrorCode::NotFound));

    // Changes that lock everybody out, or that say what nobody understands
    let rejected = |events: Vec<Event>| {
        let mut reasons = events.into_iter().filter_map(|e| match e {
            Event::Rejected { reason, .. } => Some(reason),
            _ => None,
        });
        reasons.next()
    };
    let path = "new/.rights.binc";
    for (name, right) in [
        ("Name of ann", "read"),
        ("Name of ann", ""),
        ("Name of ben", "everything"),
        ("Name of ben", "add"),
        ("Somebody", "read"),
    ] {
        let before = setup.server.storage().0[path].clone();
        assert!(
            rejected(setup.set("ann", path, name, right)).is_some(),
            "{name}: {right}"
        );
        assert_eq!(setup.server.storage().0[path], before);
    }
    assert_eq!(
        rejected(setup.set("ann", path, "Name of ben", "read")),
        None
    );
    for id in people {
        assert!(setup.list(id, "new").is_ok());
    }
    // The name can't change
    let result = setup.move_to("ann", path, "new/other.binc");
    assert_eq!(result, Err(ErrorCode::InvalidPath));
}

#[test]
fn in_the_trash() {
    let people = ["ann", "ben", "boss"];
    let config = RightsConfig {
        manager_users: vec!["boss".to_string()],
        ..RightsConfig::default()
    };
    let ann = [("ann", Right::Manage), ("ben", Right::Read)];
    let files = [
        ("p/.rights.binc", rights(&ann)),
        ("p/a.binc", document("a")),
        ("p/b.binc", document("b")),
        ("open/c.binc", document("c")),
        ("open/d.binc", document("d")),
    ];
    let mut setup = Setup::new(&files, config, &people);
    let trash = |setup: &mut Setup, id: &str| {
        let times = setup.list(id, ".trash").unwrap();
        let of = |time: &String| {
            let directory = format!(".trash/{time}");
            setup.list(id, &directory).unwrap().pop().unwrap()
        };
        let mut items: Vec<_> = times.iter().map(of).collect();
        items.dedup();
        (times, items)
    };
    assert_eq!(setup.delete("ann", "p/a.binc"), Ok(()));
    assert_eq!(setup.delete("ben", "open/c.binc"), Ok(()));
    let (times, _) = trash(&mut setup, "ben");
    assert_eq!(times.len(), 2);
    let (a, c) = (
        format!(".trash/{}/p/a.binc", times[0]),
        format!(".trash/{}/open/c.binc", times[1]),
    );
    assert_eq!(setup.move_to("ben", &a, "a.binc"), Err(ErrorCode::NoRight));
    assert_eq!(setup.delete("ben", &a), Err(ErrorCode::NoRight));
    // Ben loses the right, also for what is in the trash
    setup.set("ann", "p/.rights.binc", "Name of ben", "");
    assert_eq!(trash(&mut setup, "ben").0, times[1..]);
    assert_eq!(setup.move_to("ben", &a, "a.binc"), Err(ErrorCode::NotFound));
    // For what has no rights, somebody has to manage everything
    assert_eq!(setup.delete("ben", &c), Err(ErrorCode::NoRight));
    assert_eq!(setup.delete("ann", ".trash"), Err(ErrorCode::NoRight));
    assert_eq!(setup.move_to("ben", &c, "open/c.binc"), Ok(()));

    // The folder goes as well, and its rights go along
    assert_eq!(setup.delete("ann", "p"), Ok(()));
    assert_eq!(trash(&mut setup, "ann").0.len(), 2);
    assert_eq!(trash(&mut setup, "ben").0.len(), 0);
    let times = trash(&mut setup, "ann").0;
    assert_eq!(setup.delete("ann", &format!(".trash/{}", times[1])), Ok(()));
    // Another folder with the same name doesn't change who could read the other document
    assert_eq!(
        setup.create("ben", "p/new.binc", &mut document("new")),
        Ok(())
    );
    // Now nobody knows that any more
    assert_eq!(trash(&mut setup, "ann").0.len(), 0);
    assert_eq!(setup.list("ben", ".trash").unwrap().len(), 0);
    assert_eq!(setup.list("boss", ".trash").unwrap().len(), 1);
    assert_eq!(setup.delete("boss", ".trash"), Ok(()));
    assert_eq!(setup.list("boss", ".trash").unwrap().len(), 0);
}

#[test]
fn without_any_rights() {
    let files = [("a/x.binc", document("x")), ("a/y.binc", document("y"))];
    let mut setup = Setup::new(&files, RightsConfig::default(), &["ann", "ben"]);
    // Everybody can do everything, also with what others have deleted
    assert_eq!(setup.delete("ann", "a/x.binc"), Ok(()));
    assert_eq!(setup.delete("ann", "a"), Ok(()));
    let times = setup.list("ben", ".trash").unwrap();
    assert_eq!(times.len(), 2);
    assert_eq!(setup.delete("ben", &format!(".trash/{}", times[1])), Ok(()));
    let x = format!(".trash/{}/a/x.binc", times[0]);
    assert_eq!(setup.move_to("ben", &x, "x.binc"), Ok(()));
    assert_eq!(setup.delete("ben", "x.binc"), Ok(()));
    assert_eq!(setup.delete("ben", ".trash"), Ok(()));
    let document = setup.create("ben", "b/z.binc", &mut document("z"));
    assert_eq!(document, Ok(()));
    let document = setup.open("ann", "b/z.binc");
    assert_eq!(setup.client("ann").right(document), Some(Right::Write));

    // Or only read, if the settings say so
    let config = RightsConfig {
        default: Right::Read,
        ..RightsConfig::default()
    };
    let mut setup = Setup::new(&files, config, &["ann"]);
    assert_eq!(setup.delete("ann", "a/x.binc"), Err(ErrorCode::NoRight));
    assert_eq!(setup.list("ann", "a").unwrap().len(), 2);
}

#[test]
fn a_damaged_document_lets_nobody_in() {
    let config = RightsConfig {
        manager_users: vec!["boss".to_string()],
        ..RightsConfig::default()
    };
    let files = [
        ("p/.rights.binc", document("no rights")),
        ("p/a.binc", document("a")),
    ];
    let mut setup = Setup::new(&files, config, &["ann", "boss"]);
    assert_eq!(setup.list("ann", "p"), Err(ErrorCode::NotFound));
    assert_eq!(setup.list("ann", "").unwrap(), [] as [&str; 0]);
    assert_eq!(setup.list("boss", "p").unwrap(), ["a.binc"]);
}

struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % count as u64) as usize
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len())]
    }
}

/// People do anything that they can think of. Whoever follows folders must always know the same as somebody who comes new, and
/// the same as the rights say.
#[test]
fn followers_know_what_they_may() {
    let seeds = std::env::var("BINC_SEEDS").map_or(60, |s| s.parse().unwrap());
    let one = std::env::var("BINC_SEED").ok().map(|s| s.parse().unwrap());
    for seed in one.map_or(1..seeds + 1, |seed: u64| seed..seed + 1) {
        println!("seed {seed}");
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        for _ in 0..8 {
            random.below(2);
        }
        follow_with(&mut random);
    }
}

fn follow_with(random: &mut Random) {
    let people = ["ann", "ben", "cem"];
    let config = RightsConfig {
        manager_users: match random.below(2) {
            0 => vec!["cem".to_string()],
            _ => vec![],
        },
        ..RightsConfig::default()
    };
    let folders = ["a", "a/b", "a/b/c", "d", "d/b"];
    let mut files: Vec<(String, Document)> = vec![];
    for folder in folders.iter().chain(&[""]) {
        let path = |name: &str| match *folder {
            "" => name.to_string(),
            folder => format!("{folder}/{name}"),
        };
        files.push((path("x.binc"), document(folder)));
        if random.below(3) == 0 {
            files.push((path(RIGHTS), random_rights(random)));
        }
    }
    let files: Vec<_> = files.iter().map(|(p, d)| (p.as_str(), d.clone())).collect();
    let mut setup = Setup::new(&files, config, &people);
    let wanted = [
        ("", true),
        ("", false),
        ("a", false),
        ("a/b", true),
        ("d/b", false),
        (".trash", true),
    ];
    let mut follows = vec![];
    for id in people {
        for (path, below) in wanted {
            let follow = setup.client(id).follow(path, below, Details::ALL);
            follows.push((id, path, below, follow));
        }
    }
    let mut open = vec![];
    setup.deliver();
    for _ in 0..25 {
        let id = *random.of(&people);
        let all = setup
            .server
            .storage()
            .0
            .keys()
            .filter(|p| !p.ends_with(KEEP));
        let all: Vec<String> = all.cloned().collect();
        // Also the folders that they are in
        let path = match all.is_empty() {
            true => "x.binc".to_string(),
            false => random.of(&all).clone(),
        };
        let path = match random.below(3) {
            0 => path
                .rsplit_once('/')
                .map_or(path.as_str(), |p| p.0)
                .to_string(),
            _ => path,
        };
        let folder = *random.of(&folders);
        let what = match random.below(8) {
            0 => {
                let name = format!("{folder}/{}.binc", random.below(3));
                let result = setup.create(id, &name, &mut document("new"));
                format!("create {name}: {result:?}")
            }
            1 => {
                let name = format!("{folder}/{RIGHTS}");
                let result = setup.create(id, &name, &mut random_rights(random));
                format!("create {name}: {result:?}")
            }
            2 | 3 => {
                let name = match path.ends_with(RIGHTS) {
                    true => format!("{folder}/{RIGHTS}"),
                    false => format!("{folder}/{}", path.rsplit('/').next().unwrap()),
                };
                let result = setup.move_to(id, &path, &name);
                format!("move {path} to {name}: {result:?}")
            }
            4 => format!("delete {path}: {:?}", setup.delete(id, &path)),
            5 => {
                open.push((id, setup.open(id, &path)));
                format!("open {path}")
            }
            _ => {
                let rights = all.iter().filter(|p| p.ends_with(RIGHTS));
                let rights: Vec<_> = rights.cloned().collect();
                if rights.is_empty() {
                    continue;
                }
                let path = random.of(&rights).clone();
                let who = format!("Name of {}", random.of(&people));
                let right = *random.of(&["", "read", "write", "manage"]);
                if setup
                    .list(id, path.rsplit_once('/').map_or("", |p| p.0))
                    .is_err()
                {
                    continue;
                }
                let document = setup.open(id, &path);
                let can_change = setup.client(id).right(document) == Some(Right::Manage);
                setup.client(id).close(document);
                if can_change {
                    setup.set(id, &path, &who, right);
                }
                format!("{who} may {right:?} in {path}")
            }
        };
        println!("{id}: {what}");
        setup.deliver();
        for (id, path, below, follow) in follows.clone() {
            let fresh = setup.client(id).follow(path, below, Details::ALL);
            setup.deliver();
            let (old, new) = (setup.names(id, follow), setup.names(id, fresh));
            assert_eq!(old, new, "{id} follows {path:?}, below: {below}");
            setup.client(id).unfollow(fresh);
            setup.deliver();
        }
        for (id, document) in open.clone() {
            if setup.client(id).status(document) != Some(Status::Live) {
                continue;
            }
            let path = setup.client(id).path(document).unwrap().to_string();
            let right = setup.client(id).right(document);
            let fresh = setup.open(id, &path);
            let is_open = setup.client(id).status(fresh) == Some(Status::Live);
            assert!(is_open, "{id} can't open {path} again");
            assert_eq!(setup.client(id).right(fresh), right, "{id}: {path}");
            setup.client(id).close(fresh);
            setup.deliver();
        }
    }
}

fn random_rights(random: &mut Random) -> Document {
    let all = [Right::Read, Right::Write, Right::Manage];
    let mut list = vec![(*random.of(&["ann", "ben", "cem"]), Right::Manage)];
    for who in ["ann", "ben", "cem", "*"] {
        if random.below(3) == 0 {
            list.push((who, *random.of(&all)));
        }
    }
    rights(&list)
}
