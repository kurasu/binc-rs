//! Runs the real server program, with clients that use `binc_repo`

mod proxy;

use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::node_id::NodeId;
use binc::operation::{Operation, TransactionInfo};
use binc::source::Reference;
use binc::text::{Inherit, Selection, Text, TextId, TextPosition};
use binc_protocol::message::{ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage};
use binc_repo::{
    Details, DocHandle, DocumentUrl, Entry, Error, Event, FollowedFolder, Kind, Location, Notice,
    Repo, ServerStatus,
};
use binc_server::{Config, start};
use proxy::Proxy;
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

const ROOT: NodeId = NodeId::ROOT_NODE;
const LIMIT: Duration = Duration::from_secs(20);

/// On macOS, a program that is started while another thread opens a socket or a file can inherit it, and then it
/// keeps the port in use, or the file locked. So only one of these is done at a time.
static SPAWN: Mutex<()> = Mutex::new(());

/// A port that nothing else gets before the server does. The system would choose one from the range that it also
/// uses for connections, such as those of other tests.
fn free_port() -> u16 {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let first = std::process::id() as usize * 50;
    loop {
        let next = first + NEXT.fetch_add(1, Ordering::Relaxed);
        let port = (10_000 + next % 20_000) as u16;
        let _lock = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// The server program with a folder of its own
struct Server {
    process: Option<Child>,
    folder: PathBuf,
    port: u16,
    tcp_port: u16,
    arguments: Vec<&'static str>,
}

impl Server {
    fn new(arguments: &[&'static str]) -> Server {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("binc-live-{}-{count}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(folder.join("server")).unwrap();
        let mut server = Server {
            process: None,
            folder,
            port: free_port(),
            tcp_port: free_port(),
            arguments: arguments.to_vec(),
        };
        server.start();
        server
    }

    fn start(&mut self) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_binc-server"));
        command
            .arg(self.folder.join("server"))
            .args(["--listen", &format!("127.0.0.1:{}", self.port)])
            .args(["--listen-tcp", &format!("127.0.0.1:{}", self.tcp_port)])
            .args(&self.arguments)
            .env("RUST_LOG", "off")
            .env_remove("BINC_TOKEN")
            .stdout(Stdio::null());
        let lock = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
        self.process = Some(command.spawn().unwrap());
        drop(lock);
        let start = Instant::now();
        while TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(start.elapsed() < LIMIT, "the server doesn't start");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Without any warning
    fn kill(&mut self) {
        if let Some(mut process) = self.process.take() {
            process.kill().unwrap();
            process.wait().unwrap();
        }
    }

    fn url(&self, path: &str) -> String {
        format!("binc://127.0.0.1:{}/{path}", self.port)
    }

    /// Put an empty document on the server
    fn create(&self, path: &str) -> String {
        let url = self.url(path);
        Repo::new().create().upload(&url).unwrap();
        url
    }

    fn stored(&self, path: &str) -> Document {
        let file = fs::read(self.folder.join("server").join(path)).unwrap();
        Document::read(&mut file.as_slice()).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn open(repo: &Repo, url: &str) -> DocHandle {
    let doc = repo.open(url).unwrap();
    doc.wait(LIMIT).unwrap();
    doc
}

fn add(doc: &DocHandle, name: &str) -> NodeId {
    doc.transact(|tx| {
        let node = tx.add_node("item", ROOT)?;
        tx.set_name(node, name)?;
        Ok(node)
    })
    .unwrap()
}

fn names(doc: &DocHandle) -> Vec<String> {
    let view = doc.view();
    let children = view.root().children.iter();
    children
        .map(|id| view.get(*id).unwrap().get_name().unwrap().to_string())
        .collect()
}

fn wait_until(what: &str, is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < LIMIT, "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn status(doc: &DocHandle) -> ServerStatus {
    match doc.location() {
        Location::Server { status, .. } => status,
        other => panic!("{other:?}"),
    }
}

#[test]
fn edit_together() {
    let server = Server::new(&[]);
    let url = server.create("folder/ä b.binc");
    let first = open(&Repo::new(), &url);
    let tcp = url.replace("binc://", "binc+tcp://");
    let tcp = tcp.replace(&server.port.to_string(), &server.tcp_port.to_string());
    let second = open(&Repo::new(), &tcp);
    let events = second.subscribe();

    let a = add(&first, "a");
    assert_eq!(names(&first), ["a"]);
    wait_until("the other one sees it", || names(&second) == ["a"]);
    assert!(events.try_iter().any(|e| e == Event::Changed));
    add(&second, "b");
    wait_until("both have the same", || names(&first) == ["a", "b"]);
    // The first id was temporary
    first.transact(|tx| tx.set_name(a, "c")).unwrap();
    first.wait(LIMIT).unwrap();
    assert!(!first.has_unsaved_changes());
    wait_until("the new name", || names(&second) == ["c", "b"]);
    // Only what was done there
    second.undo();
    wait_until("undo", || names(&first) == ["c"]);
    second.redo();
    wait_until("redo", || names(&first) == ["c", "b"]);

    let entries = Repo::new().list(&server.url("folder")).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "ä b.binc");
    assert_eq!(Repo::new().list(&server.url("")).unwrap().len(), 1);
    assert_eq!(entries[0].file, None);

    // A copy is a document of its own
    let path = server.folder.join("copy.binc");
    first.save_as(&path).unwrap();
    let copy = Repo::new().open(&path).unwrap();
    assert_eq!(names(&copy), ["c", "b"]);
    assert!(matches!(copy.upload(&url), Err(Error::Server(_))));
    let new = server.url("copy.binc");
    copy.upload(&new).unwrap();
    copy.upload(&new).unwrap(); // as if the answer had been lost
    assert_eq!(names(&open(&Repo::new(), &new)), ["c", "b"]);
}

#[test]
fn people() {
    let mut server = Server::new(&[]);
    let url = server.create("a.binc");
    let (first, second) = (open(&Repo::new(), &url), open(&Repo::new(), &url));
    let events = first.subscribe();
    let seen = |doc: &DocHandle| -> Vec<(String, Vec<usize>)> {
        let ids = |p: &binc_repo::Presence| p.nodes.iter().map(|id| id.index()).collect();
        doc.people()
            .iter()
            .map(|p| (p.name.clone(), ids(p)))
            .collect()
    };
    first.set_presence("ann", &[ROOT]);
    let node = add(&second, "new");
    second.set_presence("bob", &[node]);
    let bob = || vec![("bob".to_string(), vec![1])];
    wait_until("ann sees bob", || seen(&first) == bob());
    wait_until("bob sees ann", || {
        seen(&second) == [("ann".to_string(), vec![0])]
    });
    assert!(events.try_iter().any(|e| e == Event::People));

    server.kill();
    wait_until("nobody without a connection", || seen(&first).is_empty());
    server.start();
    wait_until("bob is back", || seen(&first) == bob());
    drop(second);
    wait_until("bob has left", || seen(&first).is_empty());
}

/// Two people type in the same text at the same time (SP19)
#[test]
fn typing_together() {
    let mut server = Server::new(&[]);
    let url = server.create("a.binc");
    let (first, second) = (open(&Repo::new(), &url), open(&Repo::new(), &url));
    first
        .transact(|tx| tx.set_attribute(ROOT, "text", Text::from("one two")))
        .unwrap();
    let find = |doc: &DocHandle| {
        let view = doc.view();
        let nodes = view.nodes();
        let attribute = nodes.attribute_names.get_index("text")?;
        let text = TextId::attribute(ROOT, attribute);
        Some((text, text.string_in(nodes)?))
    };
    first.wait(LIMIT).unwrap();
    wait_until("the text", || find(&second).is_some());
    for (doc, name, head) in [(&first, "ann", 3), (&second, "bob", 7)] {
        doc.set_presence(name, &[]);
        let (text, _) = find(doc).unwrap();
        doc.set_selection(Some(Selection::cursor(TextPosition { text, at: head })));
    }
    let type_word = |doc: &DocHandle, word: &str| {
        for letter in word.split_inclusive(|_: char| true) {
            doc.transact(|tx| {
                let head = tx.selection().unwrap().head.at;
                tx.splice_text(ROOT, "text", head, 0, letter, Inherit::Before)
            })
            .unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| type_word(&first, " and a half"));
        scope.spawn(|| type_word(&second, " or three"));
    });
    let expected = "one and a half two or three";
    for (doc, own, other) in [(&first, 14, 27), (&second, 27, 14)] {
        wait_until("both have the same", || find(doc).unwrap().1 == expected);
        let shown = doc.shown();
        assert_eq!(
            (shown.selection, shown.people),
            (doc.selection(), doc.people())
        );
        assert_eq!(doc.selection().unwrap().head.at, own);
        wait_until("the cursor of the other one", || {
            let people = doc.people();
            let selection = people.first().and_then(|p| p.selection);
            selection.is_some_and(|s| s.head.at == other)
        });
    }

    // Without a connection
    server.kill();
    type_word(&first, "!");
    type_word(&second, "?");
    server.start();
    let expected = "one and a half! two or three?";
    for (doc, own) in [(&first, 15), (&second, 29)] {
        wait_until("both have the same", || find(doc).unwrap().1 == expected);
        assert_eq!(doc.selection().unwrap().head.at, own);
    }
}

#[test]
fn work_without_a_connection() {
    let mut server = Server::new(&[]);
    let url = server.create("a.binc");
    let repo = || Repo::new().with_storage(server.folder.join("client"));
    let doc = open(&repo(), &url);
    add(&doc, "a");
    doc.wait(LIMIT).unwrap();

    let other_repo = repo();
    let other = open(&other_repo, &url);
    assert_eq!(other.notice(), Some(Notice::NotStored));
    drop(other);

    let folder = server.folder.join("client");
    server.kill();
    wait_until("noticing", || {
        matches!(status(&doc), ServerStatus::Offline(_))
    });
    let b = add(&doc, "b");
    assert!(doc.has_unsaved_changes());
    drop(doc);

    // In another run of the program, still without the server
    let repo = || Repo::new().with_storage(&folder);
    let doc = repo().open(&url).unwrap();
    assert_eq!(names(&doc), ["a", "b"]);
    assert_eq!(doc.notice(), None);
    let c = add(&doc, "c");
    assert_ne!(b, c);
    assert!(doc.wait(LIMIT).is_err());
    drop(doc);

    server.start();
    let doc = open(&repo(), &url);
    assert_eq!(names(&doc), ["a", "b", "c"]);
    let stored = server.stored("a.binc");
    assert_eq!(stored.find_roots().len(), 3);
    assert_eq!(stored.node_count(), 4);
}

fn who(doc: &DocHandle, node: NodeId) -> Reference {
    let view = doc.view();
    let key = view.nodes().attribute_names.get_index("who").unwrap();
    match view.get(node).unwrap().get_attribute(key) {
        Some(AttributeValue::Reference(reference)) => reference.clone(),
        other => panic!("{other:?}"),
    }
}

/// A plan refers to people in another document on the same server (SP17)
#[test]
fn sources() {
    let mut server = Server::new(&[]);
    let people_url = server.create("team/people.binc");
    let plan_url = server.create("plans/plan.binc");
    let storage = server.folder.join("storage");
    let address_book = open(&Repo::new(), &people_url);
    let walter = add(&address_book, "Walter");
    address_book.wait(LIMIT).unwrap();
    let walter = address_book.view().resolve(walter);

    // Two people add the source at the same time, together with a node and a reference to it
    let repo = Repo::new().with_storage(&storage);
    let ann = open(&repo, &plan_url);
    let bob = open(&Repo::new(), &plan_url);
    let tasks: Vec<NodeId> = [&ann, &bob]
        .into_iter()
        .map(|doc| {
            let source = doc.add_source(&address_book, "People").unwrap();
            doc.transact(|tx| {
                let task = tx.add_node("task", ROOT)?;
                tx.set_name(task, "task")?;
                tx.set_attribute(task, "who", Reference::to(source, walter, "Walter"))?;
                tx.set_attribute(ROOT, "who", Reference::here(task))?;
                Ok(task)
            })
            .unwrap()
        })
        .collect();
    for doc in [&ann, &bob] {
        doc.wait(LIMIT).unwrap();
        wait_until("both tasks are there", || names(doc).len() == 2);
        let view = doc.view();
        let sources: Vec<_> = view.nodes().sources().collect();
        assert_eq!(sources.len(), 1);
        assert_eq!(
            (sources[0].0, sources[0].1.address.as_str()),
            (1, "../team/people.binc")
        );
    }
    for (doc, task) in [(&ann, tasks[0]), (&bob, tasks[1])] {
        assert_eq!(who(doc, task), Reference::to(1, walter, "Walter"));
    }
    assert_eq!(who(&ann, ROOT), who(&bob, ROOT));
    assert!(ann.view().get(who(&ann, ROOT).node).is_some());

    // The plan sees what the address book does
    let source = ann.open_source(1).unwrap();
    source.wait(LIMIT).unwrap();
    let name = |view: binc_repo::View| view.get(walter).unwrap().name.clone().unwrap();
    assert_eq!(name(source.view().unwrap()), "Walter");
    address_book
        .transact(|tx| tx.set_name(walter, "Walter Sobchak"))
        .unwrap();
    wait_until("the new name is there", || {
        name(source.view().unwrap()) == "Walter Sobchak"
    });

    // Without a connection, both are still there after the program has started again
    std::thread::sleep(Duration::from_millis(1500));
    server.kill();
    drop((ann, source, repo));
    let repo = Repo::new().with_storage(&storage);
    let ann = repo.open(&plan_url).unwrap();
    let source = ann.open_source(1).unwrap();
    assert_eq!(name(source.view().unwrap()), "Walter Sobchak");

    // The folder of the server as files, with the same relative address
    let plan = Repo::new().open(server.folder.join("server/plans/plan.binc"));
    let plan = plan.unwrap();
    let place = plan.source_place(1).unwrap();
    assert!(place.is_elsewhere, "it is not below the folder of the plan");
    plan.repo()
        .allow_source(&place.target.to_string(), true)
        .unwrap();
    let source = plan.open_source(1).unwrap();
    assert_eq!(name(source.view().unwrap()), "Walter Sobchak");
}

#[test]
fn program_is_killed() {
    // This is the program
    if let Ok(url) = std::env::var("BINC_TEST_URL") {
        let folder = std::env::var("BINC_TEST_FOLDER").unwrap();
        let doc = Repo::new().with_storage(folder).open(&url).unwrap();
        if doc.view().root().children.is_empty() {
            doc.wait(LIMIT).unwrap();
        }
        for i in 0..10 {
            add(&doc, &i.to_string());
        }
        std::thread::sleep(Duration::from_secs(1));
        std::process::abort();
    }

    let mut server = Server::new(&[]);
    let url = server.create("a.binc");
    let folder = server.folder.join("client");
    let run = || {
        let program = std::env::current_exe().unwrap();
        let mut command = Command::new(program);
        command
            .args(["program_is_killed", "--exact"])
            .env("BINC_TEST_URL", &url)
            .env("BINC_TEST_FOLDER", &folder)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        assert!(!command.status().unwrap().success());
    };
    run();
    server.kill();
    // The copy of the document was not saved, but it is known that the changes were sent
    let doc = Repo::new().with_storage(&folder).open(&url).unwrap();
    assert!(!doc.has_unsaved_changes());
    drop(doc);
    server.start();
    let doc = open(&Repo::new().with_storage(&folder), &url);
    assert_eq!(names(&doc).len(), 10);
    drop(doc);
    server.kill();
    run();
    server.start();
    let doc = open(&Repo::new().with_storage(&folder), &url);
    let expected: Vec<String> = (0..20).map(|i| (i % 10).to_string()).collect();
    assert_eq!(names(&doc), expected);
}

/// The server uses this to ignore messages of old connections that arrive late
#[test]
fn session_survives() {
    // A server that is started in the meantime could keep the stored copy locked for a moment
    let _lock = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let folder = std::env::temp_dir().join(format!("binc-session-{}", std::process::id()));
    let connect = || {
        let url = format!("binc+tcp://{address}/a.binc");
        let doc = Repo::new().with_storage(&folder).open(url).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let mut size = [0];
        stream.read_exact(&mut size).unwrap();
        let mut message = vec![0; size[0].into()];
        stream.read_exact(&mut message).unwrap();
        drop(doc);
        match ClientMessage::decode(&message).unwrap() {
            (
                _,
                Some(ClientMessage::Connect {
                    session, number, ..
                }),
            ) => (session, number),
            other => panic!("{other:?}"),
        }
    };
    let (session, first) = connect();
    let (same, second) = connect();
    let (still_same, third) = connect();
    assert_eq!([same, still_same], [session; 2]);
    assert!(first < second && second < third, "{first} {second} {third}");
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn not_let_in() {
    let server = Server::new(&["--token", "secret"]);
    let url = server.url("a.binc");
    let repo = Repo::new();
    assert!(repo.create().upload(&url).is_err());
    let doc = repo.open(&url).unwrap();
    assert!(doc.wait(LIMIT).is_err());
    assert_eq!(status(&doc), ServerStatus::Failed("wrong token".into()));
    let edit = doc.transact(|tx| tx.add_node("a", ROOT));
    assert!(matches!(edit, Err(Error::NotReceived)));

    // Also while the document is still open with the old token
    repo.set_token("secret");
    let doc = repo.open(&url).unwrap();
    assert!(doc.wait(LIMIT).is_err());
    let ServerStatus::Failed(reason) = status(&doc) else {
        panic!("there is no document yet");
    };
    assert_ne!(reason, "wrong token");
    repo.create().upload(&url).unwrap();
    doc.retry();
    doc.wait(LIMIT).unwrap();
    add(&doc, "a");

    // Without a token, it has to be asked for explicitly when others can reach the server
    let output = Command::new(env!("CARGO_BIN_EXE_binc-server"))
        .arg(&server.folder)
        .args(["--listen", "0.0.0.0:0"])
        .env_remove("BINC_TOKEN")
        .output()
        .unwrap();
    assert!(!output.status.success());
    // Only one server at a time
    let output = Command::new(env!("CARGO_BIN_EXE_binc-server"))
        .arg(server.folder.join("server"))
        .args(["--listen", "127.0.0.1:0"])
        .output()
        .unwrap();
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("another server"), "{error}");
}

fn send(stream: &mut TcpStream, message: &ClientMessage, request: u64) {
    let message = message.encode(request);
    stream
        .write_all(&binc_protocol::frame::encode(&message))
        .unwrap();
}

#[test]
fn bad_clients_only_hurt_themselves() {
    let server = Server::new(&[]);
    let url = server.create("a.binc");
    let doc = open(&Repo::new(), &url);
    doc.transact(|tx| tx.set_string(ROOT, "text", &"x".repeat(12 << 20)))
        .unwrap();
    doc.wait(LIMIT).unwrap();

    let connect = |port| {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream
    };
    let answer = |bytes: &[u8]| {
        let mut stream = connect(server.tcp_port);
        stream.write_all(bytes).unwrap();
        let mut answer = vec![];
        // The server closes the connection
        let _ = stream.read_to_end(&mut answer);
        answer
    };
    // A message that is much too large, one of zeros, and the wrong first one
    assert_eq!(answer(&[0xf0, 0xff, 0xff, 0xff, 0xff]), Vec::<u8>::new());
    assert!(!answer(&[4, 0, 0, 0, 0]).is_empty());
    let list = ClientMessage::List {
        path: String::new(),
        details: Details::NONE,
    };
    let reply = answer(&binc_protocol::frame::encode(&list.encode(1)));
    let (_, message) = ServerMessage::decode(&reply[1..]).unwrap();
    assert!(matches!(message, Some(ServerMessage::Error(e)) if e.code == ErrorCode::Malformed));

    // Web pages from elsewhere, and other addresses
    let http = |path: &str, origin: &str| {
        let mut stream = connect(server.port);
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: binc\r\nOrigin: {origin}\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let mut answer = [0; 12];
        stream.read_exact(&mut answer).unwrap();
        String::from_utf8(answer[9..].to_vec()).unwrap()
    };
    assert_eq!(http("/binc", "http://localhost:8080"), "101");
    assert_eq!(http("/binc", "https://evil.com"), "403");
    assert_eq!(http("/other", "http://localhost:8080"), "404");

    // One that asks for a lot, but doesn't read it
    let mut greedy = connect(server.tcp_port);
    let hello = ClientMessage::Connect {
        versions: (PROTOCOL_VERSION, PROTOCOL_VERSION),
        client: String::new(),
        token: String::new(),
        session: Uuid::new_v4(),
        number: 1,
    };
    send(&mut greedy, &hello, 1);
    let start = Instant::now();
    for request in 2.. {
        let open = ClientMessage::Open {
            path: "a.binc".to_string(),
            id: None,
            revision: 0,
            hash: None,
        };
        let message = binc_protocol::frame::encode(&open.encode(request));
        if greedy.write_all(&message).is_err() {
            break;
        }
        assert!(start.elapsed() < LIMIT, "the server keeps the connection");
        std::thread::sleep(Duration::from_millis(10));
    }

    // Nobody else noticed anything
    assert_eq!(status(&doc), ServerStatus::Live);
    add(&doc, "a");
    doc.wait(LIMIT).unwrap();
}

/// The answer to a change is lost, and when the client comes back, the server has no history from before that. The
/// program can be closed in the meantime.
#[test]
fn answer_is_lost_and_history_removed() {
    for is_closed in [false, true] {
        let name = format!("binc-unclear-{is_closed}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(folder.join("server")).unwrap();
        let mut config = Config::new(folder.join("server"), ([127, 0, 0, 1], 0).into());
        config.tcp_address = Some(([127, 0, 0, 1], 0).into());
        config.keep_history = Some(Duration::from_millis(1000));
        config.compaction_interval = Duration::from_millis(100);
        let running = start(config).unwrap();
        let proxy = Proxy::start(running.tcp_address.unwrap());
        let direct = format!("binc://{}/a.binc", running.address);
        Repo::new().create().upload(&direct).unwrap();
        let stored = || {
            let file = fs::read(folder.join("server/a.binc")).unwrap();
            Document::read(&mut file.as_slice()).unwrap()
        };

        let url = format!("binc+tcp://127.0.0.1:{}/a.binc", proxy.port);
        let repo = || Repo::new().with_storage(folder.join("client"));
        let mut doc = open(&repo(), &url);
        add(&doc, "first");
        doc.wait(LIMIT).unwrap();
        proxy.is_mute.store(true, Ordering::Relaxed);
        add(&doc, "sent");
        wait_until("the change is stored", || stored().find_roots().len() == 2);
        proxy.is_down.store(true, Ordering::Relaxed);
        wait_until("noticing", || {
            matches!(status(&doc), ServerStatus::Offline(_))
        });
        add(&doc, "not sent");
        if is_closed {
            drop(doc);
            doc = repo().open(&url).unwrap();
        }
        assert_eq!(names(&doc), ["first", "sent", "not sent"]);
        assert_eq!(doc.unclear(), 0);

        let other = open(&Repo::new(), &direct);
        wait_until("everything is removed", || {
            let document = stored();
            document.journal.beginning() == document.num_operations()
        });
        let events = doc.subscribe();
        proxy.is_mute.store(false, Ordering::Relaxed);
        proxy.is_down.store(false, Ordering::Relaxed);
        doc.retry();
        wait_until("the question", || doc.unclear() == 1);
        assert!(matches!(doc.wait(LIMIT), Err(Error::Unclear)));
        assert!(events.try_iter().any(|e| e == Event::Unclear));
        // It is there twice, so the user can see what to do
        assert_eq!(names(&doc), ["first", "sent", "sent", "not sent"]);
        assert_eq!(stored().find_roots().len(), 2);

        doc.discard_unclear();
        doc.wait(LIMIT).unwrap();
        assert_eq!(names(&doc), ["first", "sent", "not sent"]);
        wait_until("the other one sees it", || names(&other) == names(&doc));
        drop((doc, other, running));
        fs::remove_dir_all(&folder).unwrap();
    }
}

/// The server removes the history again and again, while everyone edits
#[test]
fn history_is_removed() {
    let folder = std::env::temp_dir().join(format!("binc-history-{}", std::process::id()));
    fs::create_dir_all(folder.join("server")).unwrap();
    let mut config = Config::new(folder.join("server"), ([127, 0, 0, 1], 0).into());
    config.keep_history = Some(Duration::from_millis(300));
    config.compaction_interval = Duration::from_millis(200);
    let running = start(config).unwrap();
    let url = format!("binc://{}/a.binc", running.address);
    Repo::new().create().upload(&url).unwrap();

    const COUNT: usize = 100;
    let docs: Vec<DocHandle> = (0..3).map(|_| open(&Repo::new(), &url)).collect();
    let events: Vec<_> = docs.iter().map(DocHandle::subscribe).collect();
    std::thread::scope(|scope| {
        for (i, doc) in docs.iter().enumerate() {
            scope.spawn(move || {
                for n in 0..COUNT {
                    add(doc, &format!("{i}/{n}"));
                    std::thread::sleep(Duration::from_millis(20));
                }
                wait_until("everything is sent", || {
                    if doc.unclear() > 0 {
                        doc.send_again();
                    }
                    doc.wait(LIMIT).is_ok()
                });
            });
        }
    });
    let is_problem = |e: &Event| matches!(e, Event::Rejected { .. });
    assert!(
        !events
            .iter()
            .flat_map(|e| e.try_iter())
            .any(|e| is_problem(&e))
    );
    let stored = || {
        let file = fs::read(folder.join("server/a.binc")).unwrap();
        Document::read(&mut file.as_slice()).unwrap()
    };
    // Now that nobody edits any more, all of the history gets old
    wait_until("everything is removed", || {
        let document = stored();
        document.journal.beginning() == document.num_operations()
    });
    let expected = binc::dump::dump_tree(&stored().nodes);
    for doc in &docs {
        wait_until("connecting again", || {
            doc.wait(LIMIT).is_ok() && binc::dump::dump_tree(doc.view().nodes()) == expected
        });
    }
    for doc in &docs {
        let mut all = names(doc);
        let own = |all: &[String], i: usize| -> Vec<String> {
            let own = all.iter().filter(|n| n.starts_with(&format!("{i}/")));
            own.cloned().collect()
        };
        for i in 0..docs.len() {
            let expected: Vec<_> = (0..COUNT).map(|n| format!("{i}/{n}")).collect();
            assert_eq!(own(&all, i), expected);
        }
        all.dedup();
        assert_eq!(all.len(), COUNT * docs.len());
    }
    drop(docs);
    drop(running);
    fs::remove_dir_all(&folder).unwrap();
}

/// The addresses in the trash, without the time
fn trash(repo: &Repo, server: &Server) -> Vec<String> {
    let trash = repo.trash(&server.url("")).unwrap();
    let mut paths: Vec<_> = trash.iter().map(|t| t.url.without_trash().path).collect();
    paths.sort();
    paths
}

fn path(doc: &DocHandle) -> String {
    match doc.location() {
        Location::Server { url, .. } => DocumentUrl::parse(&url).unwrap().path,
        other => panic!("{other:?}"),
    }
}

/// Documents are moved, deleted and put back while others have them open (SP18)
#[test]
fn documents_move() {
    let mut server = Server::new(&[]);
    let url = server.create("team/plan.binc");
    let repo = Repo::new();
    let anna = open(&repo, &url);
    add(&anna, "a");
    anna.wait(LIMIT).unwrap();
    let events = anna.subscribe();

    // Sources are found from the new place as well
    let people = open(&repo, &server.create("team/people.binc"));
    let source = anna.add_source(&people, "People").unwrap();
    anna.wait(LIMIT).unwrap();
    let old = anna.location();
    let id = anna.view().id();
    let walter = Repo::new();
    walter
        .move_to(&url, id, &server.url("old/plans/plan.binc"))
        .unwrap();
    // The answer may have been lost
    walter
        .move_to(&url, id, &server.url("old/plans/plan.binc"))
        .unwrap();
    wait_until("the document moves", || {
        path(&anna) == "old/plans/plan.binc"
    });
    assert!(events.try_iter().any(|e| e == Event::Moved));
    assert_eq!(anna.correct_sources(&old).unwrap(), 1);
    assert_eq!(anna.correct_sources(&anna.location()).unwrap(), 0);
    let address = |doc: &DocHandle| {
        let view = doc.view();
        let (_, source) = view.nodes().sources().next().unwrap();
        source.address.clone()
    };
    assert_eq!(address(&anna), "../../team/people.binc");
    anna.wait(LIMIT).unwrap();

    // The old address leads there, and both are the same document in one program
    let late = open(&walter, &url);
    assert_eq!(path(&late), "old/plans/plan.binc");
    let again = open(&walter, &server.url("old/plans/plan.binc"));
    add(&late, "b");
    assert_eq!(names(&again), ["a", "b"]);
    late.wait(LIMIT).unwrap();

    // Not over something else, not elsewhere, and not another document
    let other = server.create("other.binc");
    let moved = |result| match result {
        Err(Error::Server(text)) => text,
        result => panic!("{result:?}"),
    };
    let in_use = moved(walter.move_to(&other, None, &server.url("team/people.binc")));
    assert!(in_use.contains("already"), "{in_use}");
    let elsewhere = walter.move_to(&other, None, "binc://localhost:1/other.binc");
    assert!(matches!(elsewhere, Err(Error::Address(_))));
    let wrong = walter.delete(&other, id);
    assert!(matches!(wrong, Err(Error::NotFound(_))), "{wrong:?}");
    match walter.delete(&url, id) {
        Err(Error::Moved(url)) => assert_eq!(url, server.url("old/plans/plan.binc")),
        result => panic!("{result:?}"),
    }

    // A folder goes to the trash, and everybody still works in it
    walter.delete(&server.url("old"), None).unwrap();
    wait_until("it is in the trash", || {
        anna.is_in_trash() && late.is_in_trash()
    });
    add(&anna, "c");
    anna.wait(LIMIT).unwrap();
    wait_until("others see it", || names(&late) == ["a", "b", "c"]);
    let place = anna.source_place(source).unwrap().target.to_string();
    assert_eq!(place, server.url("team/people.binc"));
    walter.delete(&other, None).unwrap();
    assert_eq!(trash(&repo, &server), ["old/plans/plan.binc", "other.binc"]);
    let time = repo.trash(&url).unwrap()[0].time.unwrap();
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
    assert!(time <= now && time + 60_000 > now);

    // All of this is known after the server was killed
    server.kill();
    server.start();
    let late = open(&Repo::new(), &url);
    assert!(late.is_in_trash() && !late.is_gone());
    late.restore(None).unwrap();
    anna.retry();
    wait_until("it is back", || path(&anna) == "old/plans/plan.binc");
    assert_eq!(names(&late), ["a", "b", "c"]);
    assert_eq!(trash(&repo, &server), ["other.binc"]);
}

/// Changes that were made without a connection are not lost, whatever happened to the document
#[test]
fn documents_are_gone() {
    let server = Server::new(&[]);
    let stored = server.folder.join("client");
    let repo = || Repo::new().with_storage(&stored);
    let files = |extension: &str| {
        let files = fs::read_dir(&stored).unwrap();
        let paths = files.map(|f| f.unwrap().path());
        paths
            .filter(|p| p.extension().unwrap() == extension)
            .count()
    };
    let url = server.create("a/plan.binc");
    let walter = Repo::new();
    let proxy = Proxy::start(([127, 0, 0, 1], server.port).into());
    let through = |path: &str| format!("binc://127.0.0.1:{}/{path}", proxy.port);

    let doc = open(&repo(), &through("a/plan.binc"));
    add(&doc, "a");
    doc.wait(LIMIT).unwrap();
    proxy.is_down.store(true, Ordering::Relaxed);
    wait_until("noticing", || status(&doc) != ServerStatus::Live);
    walter
        .move_to(&url, None, &server.url("b/plan.binc"))
        .unwrap();
    add(&doc, "b");
    // The program ends before it hears of it
    drop(doc);
    assert_eq!((files("pending"), files("binc")), (1, 1));
    proxy.is_down.store(false, Ordering::Relaxed);
    let doc = open(&repo(), &through("a/plan.binc"));
    assert_eq!(
        (path(&doc).as_str(), names(&doc)),
        ("b/plan.binc", vec!["a".to_string(), "b".to_string()])
    );
    assert_eq!(server.stored("b/plan.binc").node_count(), 3);
    drop(doc);
    // The copy has moved as well, so it can be read under the new address without a connection
    assert_eq!((files("pending"), files("binc")), (1, 1));
    proxy.is_down.store(true, Ordering::Relaxed);
    let doc = repo().open(through("b/plan.binc")).unwrap();
    assert_eq!(names(&doc), ["a", "b"]);
    add(&doc, "c");
    walter.delete(&server.url("b/plan.binc"), None).unwrap();
    walter.delete(&server.url(".trash"), None).unwrap();
    proxy.is_down.store(false, Ordering::Relaxed);
    doc.retry();
    wait_until("it is gone", || doc.is_gone());
    assert!(matches!(doc.wait(LIMIT), Err(Error::NotFound(_))));
    assert_eq!(names(&doc), ["a", "b", "c"]);
    // Also after a restart
    drop(doc);
    let doc = repo().open(through("b/plan.binc")).unwrap();
    wait_until("it is gone", || doc.is_gone());
    assert_eq!(names(&doc), ["a", "b", "c"]);

    // Something else is there now, and that isn't touched
    server.create("b/plan.binc");
    assert!(matches!(doc.restore(None), Err(Error::Server(_))));
    doc.restore(Some(&through("back.binc"))).unwrap();
    doc.wait(LIMIT).unwrap();
    assert!(!doc.is_gone());
    let back = server.stored("back.binc");
    assert_eq!((back.node_count(), back.id()), (4, doc.view().id()));
    assert!(doc.log(10).len() > 3);

    walter.delete(&server.url("back.binc"), None).unwrap();
    walter.delete(&server.url(".trash"), None).unwrap();
    wait_until("it is gone", || doc.is_gone());
    add(&doc, "d");
    doc.discard();
    assert!(!doc.is_gone() && names(&doc).is_empty());
    drop(doc);
    let doc = repo().open(through("back.binc")).unwrap();
    assert!(matches!(doc.wait(LIMIT), Err(Error::NotFound(_))));
    assert!(!doc.is_gone());
}

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        // SplitMix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % end as u64) as usize
    }
}

/// Eight clients edit two documents, while the server is killed again and again
#[test]
fn server_is_killed() {
    const CLIENTS: usize = 8;
    let duration = std::env::var("BINC_SECONDS").map_or(5, |s| s.parse().unwrap());
    let mut server = Server::new(&[]);
    let paths = ["a.binc", "b.binc"];
    let urls = paths.map(|path| server.create(path));
    let is_over = AtomicBool::new(false);
    let folder = server.folder.clone();

    /// Returns the messages of the transactions, those that were rejected, and the documents
    fn client(
        i: usize,
        repo: impl Fn() -> Repo,
        url: &str,
        is_over: &AtomicBool,
    ) -> (Vec<String>, usize, DocHandle) {
        let mut random = Random(i as u64);
        let mut doc = open(&repo(), url);
        let mut events = vec![doc.subscribe()];
        let mut made = vec![];
        // Some programs are closed and opened again
        let is_closed_sometimes = i.is_multiple_of(4);
        while !is_over.load(Ordering::Relaxed) {
            let message = format!("client {i}, change {}", made.len());
            let info = TransactionInfo {
                message: message.clone(),
                ..Default::default()
            };
            let result = doc.transact_with(info, |tx| {
                let nodes: Vec<NodeId> = tx.nodes().nodes().map(|n| n.id).collect();
                let mut pick = || nodes[random.below(nodes.len())];
                let (node, other) = (pick(), pick());
                // Those that are closed might miss that something is rejected, so nothing is
                match if is_closed_sometimes {
                    0
                } else {
                    random.below(8)
                } {
                    0..=2 => _ = tx.add_node("item", ROOT)?,
                    3 => _ = tx.insert_node("item", node, 0)?,
                    4 => tx.set_name(node, &message)?,
                    5 => tx.set_string(node, "text", &message)?,
                    6 => tx.move_node(node, other, 0)?,
                    _ => tx.remove_node(node)?,
                }
                Ok(())
            });
            if result.is_ok() {
                made.push(message);
            }
            std::thread::sleep(Duration::from_millis(random.below(30) as u64));
            if is_closed_sometimes && random.below(50) == 0 {
                drop(doc);
                doc = repo().open(url).unwrap();
                events.push(doc.subscribe());
            }
        }
        wait_until("everything is sent", || doc.wait(LIMIT).is_ok());
        let is_rejected = |e: &Event| matches!(e, Event::Rejected { .. });
        let rejected = events.iter().flat_map(|e| e.try_iter());
        (made, rejected.filter(is_rejected).count(), doc)
    }

    let clients: Vec<_> = std::thread::scope(|scope| {
        let clients: Vec<_> = (0..CLIENTS)
            .map(|i| {
                let folder = folder.join(i.to_string());
                let (url, is_over) = (&urls[i % 2], &is_over);
                let repo = move || Repo::new().with_storage(&folder);
                scope.spawn(move || client(i, repo, url, is_over))
            })
            .collect();
        let mut random = Random(0);
        let start = Instant::now();
        let mut count = 0;
        while start.elapsed() < Duration::from_secs(duration) {
            std::thread::sleep(Duration::from_millis(300 + random.below(1000) as u64));
            server.kill();
            count += 1;
            // Sometimes it is away for longer
            std::thread::sleep(Duration::from_millis(random.below(4) as u64 / 3 * 1000));
            server.start();
        }
        is_over.store(true, Ordering::Relaxed);
        println!("killed {count} times");
        clients.into_iter().map(|c| c.join().unwrap()).collect()
    });

    for (d, path) in paths.iter().enumerate() {
        let stored = server.stored(path);
        let mut messages = vec![];
        for operation in stored.journal.operations() {
            if let Operation::Transaction { info, .. } = operation {
                messages.push(info.message.clone());
            }
        }
        for (i, (made, rejected, doc)) in clients.iter().enumerate().skip(d).step_by(2) {
            let own = messages
                .iter()
                .filter(|m| m.starts_with(&format!("client {i},")));
            let own: Vec<_> = own.collect();
            println!("client {i}: {} made, {rejected} rejected", made.len());
            // Each one is stored once and in order, or the user was told that it isn't
            assert_eq!(own.len() + rejected, made.len(), "client {i}");
            assert_eq!(own.iter().collect::<BTreeSet<_>>().len(), own.len());
            let mut rest = made.iter();
            assert!(own.iter().all(|m| rest.any(|n| n == *m)), "client {i}");

            let dump = |nodes: &binc::node_store::NodeStore| binc::dump::dump_tree(nodes);
            let expected = dump(&stored.nodes);
            wait_until("the same document", || dump(doc.view().nodes()) == expected);
        }
    }
}

#[test]
fn lists_with_details() {
    let mut server = Server::new(&[]);
    let folder = server.folder.join("server");
    fs::create_dir(folder.join("folder")).unwrap();
    fs::write(folder.join("text"), "12345").unwrap();
    let doc = Repo::new().create();
    doc.transact(|tx| tx.set_string(ROOT, "binc.type", "urn:x"))
        .unwrap();
    doc.upload(&server.url("a.binc")).unwrap();

    let repo = Repo::new();
    let list = |repo: &Repo, path: &str| -> Vec<Entry> {
        let mut entries = repo.list_with(path, Details::ALL).unwrap();
        entries.sort();
        entries
    };
    let url = server.url("");
    let entries = list(&repo, &url);
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a.binc", "folder", "text"]);
    let Some(Kind::Document { id, document_type }) = &entries[0].kind else {
        panic!("{entries:?}");
    };
    assert!(id.is_some());
    assert_eq!(document_type.as_deref(), Some("urn:x"));
    assert_eq!(entries[1].kind, Some(Kind::Unknown));
    assert_eq!(entries[2].kind, Some(Kind::Other));
    let file = entries[2].file.unwrap();
    assert!(file.size == 5 && file.time > 1_700_000_000_000);
    // It is the same for a folder here
    assert_eq!(list(&repo, folder.to_str().unwrap()), entries);

    // Somebody changes it, and it isn't remembered from before
    let doc = open(&repo, &server.url("a.binc"));
    doc.transact(|tx| tx.set_string(ROOT, "binc.type", "urn:other"))
        .unwrap();
    doc.wait(LIMIT).unwrap();
    let Some(Kind::Document { document_type, .. }) = &list(&repo, &url)[0].kind else {
        panic!("not a document");
    };
    assert_eq!(document_type.as_deref(), Some("urn:other"));

    // Many at once, on the same connection
    std::thread::scope(|scope| {
        for i in 0..20 {
            let (list, repo, url) = (&list, &repo, &url);
            let folder = server.url("folder");
            scope.spawn(move || match i % 2 {
                0 => assert_eq!(list(repo, url).len(), 3),
                _ => assert_eq!(list(repo, &folder), []),
            });
        }
    });
    let missing = repo.list_with(server.url("missing"), Details::ALL);
    assert!(matches!(missing, Err(Error::NotFound(_))));
    // The connection is lost, and there is a new one
    server.kill();
    assert!(repo.list(&url).is_err());
    server.start();
    assert_eq!(list(&repo, &url).len(), 3);
    server.kill();
    server.start();
    assert_eq!(list(&repo, &url).len(), 3);
}

#[test]
fn following_folders() {
    let mut server = Server::new(&[]);
    let here = server.folder.join("server");
    let repo = Repo::new();
    let create = |path: &str| {
        let doc = Repo::new().create();
        doc.upload(&server.url(path)).unwrap();
    };
    create("chat/a/1.binc");
    let details = Details::LAST_CHANGE;
    let folder = repo.follow(server.url("chat"), true, details).unwrap();
    let missing = repo.follow(server.url("later"), false, details).unwrap();
    // The same for a folder here
    let local = repo.follow(here.join("chat"), true, details).unwrap();
    let paths = |folder: &FollowedFolder| -> Vec<String> {
        let entries = folder.entries().unwrap_or_default();
        entries.keys().cloned().collect()
    };
    let wait = |what: &str, folder: &FollowedFolder, expected: &[&str]| {
        wait_until(what, || paths(folder) == expected);
    };
    wait("the first list", &folder, &["a", "a/1.binc"]);
    wait("the first list here", &local, &["a", "a/1.binc"]);
    wait_until("there is none", || missing.entries().is_some());
    assert_eq!(folder.status(), ServerStatus::Live);
    let changes = folder.subscribe();

    // Somebody else changes a document, and only the time of the last change tells
    let revision = |folder: &FollowedFolder| {
        let entries = folder.entries().unwrap();
        entries["a/1.binc"].last_change.as_ref().unwrap().revision
    };
    let before = revision(&folder);
    let doc = open(&Repo::new(), &server.url("chat/a/1.binc"));
    add(&doc, "new");
    wait_until("the change", || revision(&folder) > before);
    wait_until("the change here", || revision(&local) == revision(&folder));
    assert!(changes.try_recv().is_ok());
    create("chat/b/1.binc");
    create("later/x.binc");
    wait("a new folder", &folder, &["a", "a/1.binc", "b", "b/1.binc"]);
    wait("it is there now", &missing, &["x.binc"]);
    repo.delete(&server.url("chat/a"), None).unwrap();
    wait("a folder is gone", &folder, &["b", "b/1.binc"]);
    wait("it is gone here", &local, &["b", "b/1.binc"]);

    // The server was away, and something has changed meanwhile
    server.kill();
    wait_until("no connection", || {
        matches!(folder.status(), ServerStatus::Offline(_))
    });
    assert_eq!(paths(&folder), ["b", "b/1.binc"]);
    fs::create_dir(here.join("chat/c")).unwrap();
    server.start();
    wait("connected again", &folder, &["b", "b/1.binc", "c"]);
}
