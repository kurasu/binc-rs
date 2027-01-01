use super::*;
use binc::node_id::NodeId;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "../../../server/tests/proxy/mod.rs"]
mod proxy;

const LIMIT: Duration = Duration::from_secs(20);

/// The program without a terminal, and with a server that has some documents
struct Setup {
    app: App,
    events: Receiver<Event>,
    terminal: Terminal<TestBackend>,
    folder: std::path::PathBuf,
    server: Option<binc_server::Running>,
    top: String,
}

/// Nothing of the user is used
fn sources(folder: &std::path::Path) -> Sources {
    let logins = Logins::in_folder(folder.join("logins"));
    let repo = || Repo::new().with_tokens(Arc::new(logins.clone()));
    Sources {
        repo: repo(),
        documents: repo().with_storage(folder.join("documents")),
        is_stored: true,
        logins,
        recent: Recent::new(Some(folder.join("recent"))),
    }
}

impl Setup {
    fn new(name: &str) -> Setup {
        let name = format!("binc-tui-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let documents = folder.join("server");
        std::fs::create_dir_all(documents.join("recipes")).unwrap();
        let doc = Repo::new().create();
        doc.transact(|tx| {
            let node = tx.add_node("recipe", NodeId::ROOT_NODE)?;
            tx.set_name(node, "Tomato soup")
        })
        .unwrap();
        doc.save_as(documents.join("recipes/soups.binc")).unwrap();
        std::fs::write(documents.join("notes.txt"), "text").unwrap();

        let address = "127.0.0.1:0".parse().unwrap();
        let server = binc_server::start(binc_server::Config::new(documents, address)).unwrap();
        let (sender, events) = channel();
        Setup {
            app: App::new(sources(&folder), true, sender),
            events,
            terminal: Terminal::new(TestBackend::new(100, 20)).unwrap(),
            top: format!("binc://{}", server.address),
            folder,
            server: Some(server),
        }
    }

    fn screen(&mut self) -> String {
        self.terminal.draw(|frame| self.app.draw(frame)).unwrap();
        self.terminal.backend().to_string()
    }

    fn wait_for(&mut self, text: &str) {
        let end = Instant::now() + LIMIT;
        while !self.screen().contains(text) {
            assert!(Instant::now() < end, "no {text}: {}", self.screen());
            self.handle_next();
        }
    }

    fn wait_until(&mut self, is_reached: impl Fn(&App) -> bool) {
        let end = Instant::now() + LIMIT;
        while !is_reached(&self.app) {
            assert!(Instant::now() < end, "{}", self.screen());
            self.handle_next();
        }
    }

    fn handle_next(&mut self) {
        if let Ok(event) = self.events.recv_timeout(Duration::from_millis(50)) {
            self.app.handle(event);
        }
    }

    /// How the server is shown
    fn host(&self) -> String {
        self.top.replace("binc://", "")
    }

    fn type_text(&mut self, text: &str) {
        text.chars().for_each(|c| self.press(KeyCode::Char(c)));
    }

    fn press(&mut self, code: KeyCode) {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        self.app.handle(Event::Terminal(event::Event::Key(key)));
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.server = None;
        _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn browsing_a_server() {
    let mut s = Setup::new("browse");
    s.app.start(Place::parse(&s.top).unwrap());
    // The folder comes first, and its contents are next to it
    s.wait_for("▸ recipes/");
    s.wait_for("   soups.binc");
    s.press(KeyCode::Enter);
    let host = s.host();
    s.wait_for(&format!("{host} › recipes"));
    // A small document is received without asking
    s.wait_for("Tomato soup  recipe");
    s.press(KeyCode::Enter);
    s.wait_for("● live");
    s.wait_for("2 nodes");

    // Somebody else changes something
    let other = Repo::new();
    let doc = other.open(format!("{}/recipes/soups.binc", s.top)).unwrap();
    doc.wait(LIMIT).unwrap();
    doc.set_presence("bob", &[NodeId::new(1)]);
    s.wait_for("◆ bob");
    doc.transact(|tx| tx.set_name(NodeId::new(1), "Pumpkin soup"))
        .unwrap();
    s.wait_for("Pumpkin soup  recipe  ◆ bob");

    s.server = None;
    s.wait_for("○ no connection");
    s.press(KeyCode::Esc);
    s.wait_for("1 item");
    s.press(KeyCode::Left);
    // What was there before is still shown
    assert!(s.screen().contains("notes.txt"));
    s.press(KeyCode::Char('?'));
    assert!(s.screen().contains("Look inside, without opening"));
    s.press(KeyCode::Esc);
    assert!(!s.app.is_done && !s.screen().contains("Look inside, without opening"));
    s.press(KeyCode::Char('q'));
    assert!(s.app.is_done);
}

#[test]
fn starting_with_a_document() {
    let mut s = Setup::new("document");
    s.app
        .start(Place::parse(&format!("{}/recipes/soups.binc", s.top)).unwrap());
    s.wait_for("Tomato soup");
    s.press(KeyCode::Esc);
    s.wait_for("Tomato soup  recipe");
    s.app
        .start(Place::parse(&format!("{}/nothing", s.top)).unwrap());
    s.wait_for("there is nothing with this name");

    // The most important keys are always there
    for width in [100, 62, 50, 20] {
        s.app.error = None;
        s.terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
        let text = s.screen();
        assert!(text.contains("? help") && text.contains("q quit"), "{text}");
        assert!(text.contains("Tomato soup"), "{text}");
    }
    s.terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();

    // Local folders have sizes, and small documents are shown at once
    let local = s.folder.join("server/recipes");
    s.app.start(Place::parse(local.to_str().unwrap()).unwrap());
    // The header has the new place already while it is loading
    s.wait_until(|app| app.opening.is_none());
    s.wait_for(" B  now ");
    s.wait_for("Tomato soup  recipe");
    s.press(KeyCode::Left);
    s.wait_for("notes.txt");
    s.press(KeyCode::Down);
    s.wait_for("This is not a binc document");
}

#[test]
fn places() {
    let mut s = Setup::new("places");
    let host = s.host();
    // Nothing was used before, so there are only folders
    s.app.start(Place::Home);
    s.wait_for("this folder");
    assert!(!s.screen().contains(&host));
    s.press(KeyCode::Char('o'));
    s.type_text(&host);
    assert!(s.screen().contains(&format!("a path: {host}")));
    s.press(KeyCode::Enter);
    s.wait_for("▸ recipes/");
    s.press(KeyCode::Enter);
    s.wait_for(" B  now ");
    s.press(KeyCode::Enter);
    s.wait_for("● live");
    s.press(KeyCode::Char('p'));
    s.wait_for(&format!("soups.binc  {host} › recipes"));
    s.wait_for(&format!("▸ {host}  server"));

    // The next time they are there from the start, and a wide window always has them
    let (sender, events) = channel();
    s.app = App::new(sources(&s.folder), true, sender);
    s.events = events;
    s.app.start(Place::Home);
    s.wait_for(&format!("▸ {host}  server"));
    s.wait_for("recipes/");
    s.press(KeyCode::Down);
    s.press(KeyCode::Enter);
    s.wait_for("● live");
    s.press(KeyCode::Esc);
    s.wait_for("Places");
    s.press(KeyCode::Up);
    s.press(KeyCode::Enter);
    s.wait_for("▸ recipes/");
    assert!(!s.screen().contains("soups.binc  "));
    s.terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
    s.wait_for("╭ Places");
    let text = s.screen();
    assert!(text.contains("   soups.binc") && text.contains("notes.txt"));
    let row = text.lines().position(|l| l.contains("   soups.binc"));
    s.app.click(Position::new(5, row.unwrap() as u16));
    s.wait_for("● live");

    s.press(KeyCode::Char('p'));
    s.wait_for(&format!("soups.binc  {host} › recipes"));
    s.press(KeyCode::Char('/'));
    s.type_text("soup");
    s.press(KeyCode::Char('x'));
    s.press(KeyCode::Backspace);
    s.wait_for("/ soup");
    // Typing doesn't do anything else
    assert_eq!(s.app.folder.as_ref().unwrap().counts().0, 1);
    // The filter ends, and the selection stays
    s.press(KeyCode::Esc);
    s.press(KeyCode::Char('x'));
    s.wait_for("this folder");
    let end = Instant::now() + LIMIT;
    while s.app.sources.recent.load().len() > 1 {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(5));
    }
    s.app.error = None;
    s.press(KeyCode::Char('o'));
    s.type_text("binc://");
    s.press(KeyCode::Enter);
    s.wait_for("wrong host");
}

#[test]
fn searching() {
    let mut s = Setup::new("search");
    let documents = s.folder.join("server");
    for name in ["Alpha", "beta", "alphabet"] {
        std::fs::create_dir(documents.join(name)).unwrap();
    }
    let doc = Repo::new().create();
    doc.transact(|tx| {
        for name in ["One", "Two", "Three"] {
            let group = tx.add_node("", NodeId::ROOT_NODE)?;
            tx.set_name(group, name)?;
            for i in 0..100 {
                let node = tx.add_node("", group)?;
                tx.set_name(node, &format!("{name} {i}"))?;
                if i == 50 {
                    tx.add_comment(node, None, 0, "bob", "Is this a needle?")?;
                }
            }
        }
        Ok(())
    })
    .unwrap();
    doc.save_as(documents.join("large.binc")).unwrap();
    s.app.start(Place::parse(&s.top).unwrap());
    s.wait_for("▸ beta/");
    s.press(KeyCode::Char('/'));
    s.type_text("ALPHA");
    s.wait_for("2 of 6");
    assert!(!s.screen().contains("beta/"));
    s.press(KeyCode::Enter);
    s.wait_for("2 of 6 items");
    s.press(KeyCode::Esc);
    s.wait_for("▸ beta/");
    s.press(KeyCode::Char('/'));
    s.type_text("large");
    // There is only one
    s.press(KeyCode::Enter);
    s.wait_for("● live");
    s.wait_for("▸ Two  100");

    let selected = |s: &Setup| {
        let (_, tree) = s.app.document.as_ref().unwrap();
        tree.found()
    };
    s.press(KeyCode::Char('/'));
    s.type_text("needle");
    s.wait_for("Is this a needle?");
    s.wait_for("bob");
    s.wait_for("1 of 3");
    let text = s.screen();
    assert!(text.contains("• One 50"), "{text}");
    s.press(KeyCode::Down);
    assert_eq!(selected(&s), Some((Some(1), 3)));
    s.press(KeyCode::Enter);
    s.press(KeyCode::Char('n'));
    s.press(KeyCode::Char('n'));
    assert_eq!(selected(&s), Some((Some(0), 3)));
    s.press(KeyCode::Char('N'));
    s.wait_for("3 of 3");
    s.press(KeyCode::Esc);
    assert_eq!(selected(&s), None);
    // Cancelling it goes back to where it was
    s.press(KeyCode::Char('C'));
    s.press(KeyCode::Char('g'));
    s.press(KeyCode::Char('/'));
    s.type_text("two 7");
    s.wait_for("1 of 19");
    s.type_text("7xyz");
    s.wait_for("nothing found");
    s.press(KeyCode::Esc);
    assert!(s.screen().contains("▸ Two  100"));
}

#[test]
fn logging_in() {
    let mut s = Setup::new("login");
    let provider = fake_provider::Provider::start("127.0.0.1:0".parse().unwrap()).unwrap();
    s.server = None;
    let address = "127.0.0.1:0".parse().unwrap();
    let mut config = binc_server::Config::new(s.folder.join("server"), address);
    config.login = Some(binc_server::LoginConfig {
        issuer: provider.issuer.clone(),
        client_id: fake_provider::CLIENT_ID.to_string(),
        audience: fake_provider::AUDIENCE.to_string(),
        groups: vec!["binc".to_string()],
        users: vec![],
        groups_claim: "groups".to_string(),
        scopes: "openid profile groups offline_access".to_string(),
    });
    let server = binc_server::start(config).unwrap();
    s.top = format!("binc://{}", server.address);
    s.server = Some(server);
    let url = format!("{}/recipes/soups.binc", s.top);

    s.app.start(Place::parse(&url).unwrap());
    s.wait_for("wants you to log in at");
    assert!(s.screen().contains(&provider.issuer));
    // Not if this is the wrong place
    s.press(KeyCode::Esc);
    assert!(s.app.login.is_none() && s.app.document.is_none());

    s.app.start(Place::parse(&url).unwrap());
    s.wait_for("wants you to log in at");
    s.press(KeyCode::Enter);
    s.wait_for("Waiting for you to log in");
    // What the user would do in the browser
    let page = s.app.login.as_ref().unwrap().page().unwrap().to_string();
    reqwest::blocking::get(format!("{page}&login=bob")).unwrap();
    // It goes on with the document
    s.wait_for("● live");
    s.wait_for("Tomato soup");
    let (place, _) = s.app.document.as_ref().unwrap();
    assert_eq!(s.app.user(place), "bob");
    s.press(KeyCode::Esc);
    s.wait_for("soups.binc");
    // The server is a place now, and stays there as long as somebody is logged in
    s.press(KeyCode::Char('p'));
    let host = s.host();
    s.wait_for(&format!("▸ {host}  server"));
    s.press(KeyCode::Char('g'));
    s.press(KeyCode::Char('x'));
    s.wait_for("You are logged in there");
}

/// The server before needs a moment to end
fn start_again(config: impl Fn() -> binc_server::Config) -> binc_server::Running {
    let end = Instant::now() + LIMIT;
    loop {
        match binc_server::start(config()) {
            Ok(server) => return server,
            Err(e) => assert!(Instant::now() < end, "{e}"),
        }
        thread::sleep(Duration::from_millis(20));
    }
}

impl Setup {
    /// Another person at the same server
    fn second(&self) -> Setup {
        let folder = self.folder.join("second");
        std::fs::create_dir_all(&folder).unwrap();
        let (sender, events) = channel();
        Setup {
            app: App::new(sources(&folder), true, sender),
            events,
            terminal: Terminal::new(TestBackend::new(100, 20)).unwrap(),
            top: self.top.clone(),
            folder,
            server: None,
        }
    }

    fn start_server(&mut self) {
        let config = || {
            let address = self.host().parse().unwrap();
            binc_server::Config::new(self.folder.join("server"), address)
        };
        self.server = Some(start_again(config));
    }

    fn open(&mut self, name: &str) {
        let place = Place::parse(&format!("{}/{name}", self.top)).unwrap();
        self.app.start(place);
        self.wait_for("● live");
        // What is known about the document can be told before its contents are shown
        self.wait_until(|app| {
            app.document
                .as_ref()
                .is_some_and(|(_, tree)| tree.is_complete())
        });
    }

    fn enter(&mut self, text: &str) {
        self.type_text(text);
        self.press(KeyCode::Enter);
    }

    fn save(&mut self) {
        let key = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        self.app.handle(Event::Terminal(event::Event::Key(key)));
    }

    /// Nothing waits to be sent any more
    fn wait_until_sent(&mut self) {
        self.wait_until(|app| {
            let (_, tree) = app.document.as_ref().unwrap();
            !tree.has_pending()
        });
        self.wait_for("● live");
    }
}

/// Two people and a program with a window, while the server goes away and comes back
#[test]
fn editing_together() {
    let mut a = Setup::new("together");
    let mut b = a.second();
    let repo = Repo::new();
    let window = repo.open(format!("{}/recipes/soups.binc", a.top)).unwrap();
    for s in [&mut a, &mut b] {
        s.open("recipes/soups.binc");
        s.press(KeyCode::Down);
    }
    a.press(KeyCode::Char('a'));
    a.enter("Pumpkin soup");
    b.wait_for("• Pumpkin soup  recipe");
    b.press(KeyCode::Char('c'));
    b.type_text("Good!");
    b.save();
    a.wait_for("Pumpkin soup");
    a.press(KeyCode::Char('k'));
    a.wait_for("Good!");

    // Everybody goes on without the server
    a.server = None;
    a.wait_for("○ no connection");
    b.wait_for("○ no connection");
    a.press(KeyCode::Char('A'));
    a.enter("Onions");
    a.press(KeyCode::Tab);
    a.press(KeyCode::Char('a'));
    a.enter("count=2");
    a.press(KeyCode::Tab);
    b.press(KeyCode::Char('e'));
    b.enter(" with salt");
    b.press(KeyCode::Char('a'));
    b.enter("Leek soup");
    window
        .transact(|tx| tx.set_string(NodeId::ROOT_NODE, "from", "the window"))
        .unwrap();
    a.wait_for("2 changes wait");
    b.wait_for("2 changes wait");

    a.start_server();
    for s in [&mut a, &mut b] {
        for text in ["Tomato soup with salt", "Onions", "Leek soup"] {
            s.wait_for(text);
        }
        s.wait_until_sent();
        s.press(KeyCode::Char('g'));
        s.wait_for("the window");
    }
    // Ids were given by the server in the meantime, and the selection is still what it was
    b.press(KeyCode::Char('/'));
    b.enter("onions");
    b.press(KeyCode::Char('e'));
    b.enter(", red");
    a.wait_for("Onions, red");
    window.wait(LIMIT).unwrap();
    assert_eq!(a.tree_text(), b.tree_text());

    // Somebody who leaves without a connection gets the changes back
    a.server = None;
    b.wait_for("○ no connection");
    b.press(KeyCode::Char('e'));
    b.enter(" ones");
    b.wait_for("1 change waits");
    b.press(KeyCode::Char('q'));
    assert!(b.app.is_done);
    let words = b.app.last_words.clone().unwrap();
    assert!(
        words.starts_with("One change is only on this computer"),
        "{words}"
    );
    b.app.closing.wait();
    let (sender, events) = channel();
    b.app = App::new(sources(&b.folder), true, sender);
    b.events = events;
    a.start_server();
    assert!(a.screen().contains("r connect now"));
    a.press(KeyCode::Char('r'));
    b.open("recipes/soups.binc");
    a.wait_for("Onions, red ones");
}

impl Setup {
    /// All rows of the document
    fn tree_text(&mut self) -> String {
        let (place, _) = self.app.document.as_ref().unwrap();
        let doc = Repo::new().open(place.to_string()).unwrap();
        doc.wait(LIMIT).unwrap();
        let screen = self.screen();
        let count = doc.view().nodes().len();
        assert!(screen.contains(&format!("{count} nodes")), "{screen}");
        let rows = screen.lines().skip(2).take(count);
        // The selection of the other one is not a part of it
        let rows = rows.map(|l| {
            l.split("││")
                .next()
                .unwrap()
                .split('◆')
                .next()
                .unwrap()
                .trim_end()
        });
        rows.collect::<Vec<_>>().join("\n")
    }
}

#[test]
fn saving_files() {
    let mut s = Setup::new("saving");
    let folder = s.folder.join("mine");
    std::fs::create_dir(&folder).unwrap();
    s.app.start(Place::Local(folder.clone()));
    s.wait_until(|app| app.folder.is_some() && app.opening.is_none());
    s.press(KeyCode::Char('n'));
    s.enter("list");
    s.wait_until(|app| app.document.is_some());
    let path = folder.join("list.binc");
    assert!(path.exists());
    s.press(KeyCode::Char('a'));
    s.enter("Milk");
    s.wait_for("● not saved");

    // Nothing gets lost without a question
    s.press(KeyCode::Char('q'));
    s.wait_for("There are changes that are not in the file.");
    s.press(KeyCode::Esc);
    assert!(!s.app.is_done && s.app.document.is_some());
    s.save();
    s.wait_for(" Saved");
    assert!(!s.screen().contains("not saved"));
    s.press(KeyCode::Char('a'));
    s.enter("Bread");
    s.press(KeyCode::Esc);
    s.press(KeyCode::Char('s'));
    s.wait_until(|app| app.document.is_none());
    s.wait_for("list.binc");
    let doc = Repo::new();
    s.app.closing.wait();
    let doc = doc.open(&path).unwrap();
    assert_eq!(doc.view().nodes().len(), 3);
    assert_eq!(
        doc.log(100)
            .iter()
            .filter(|entry| entry.is_snapshot)
            .count(),
        2
    );

    // In use by another program, so the changes go to another file
    s.press(KeyCode::Enter);
    s.wait_until(|app| app.document.is_some());
    s.wait_for("open in another program");
    s.press(KeyCode::Char('x'));
    s.press(KeyCode::Char('j'));
    s.press(KeyCode::Char('x'));
    s.save();
    s.wait_for("Save as");
    s.type_text(path.to_str().unwrap());
    s.press(KeyCode::Enter);
    s.wait_for("there is a file with this name");
    s.save();
    s.wait_for("Save as");
    s.enter(folder.join("copy.binc").to_str().unwrap());
    s.wait_for("› copy.binc");
    s.press(KeyCode::Char('u'));
    s.press(KeyCode::Char('q'));
    s.press(KeyCode::Char('d'));
    assert!(s.app.is_done);
    s.app.closing.wait();
    let copy = Repo::new().open(folder.join("copy.binc")).unwrap();
    assert_eq!(copy.view().nodes().len(), 2);
    // A name that is there already
    drop(doc);
    s.app.is_done = false;
    s.app.start(Place::Local(folder));
    s.wait_for("list.binc");
    s.press(KeyCode::Char('n'));
    s.enter("list.binc");
    s.wait_for("exists");
}

/// Text from the clipboard is never a key
#[test]
fn pasting() {
    let mut s = Setup::new("pasting");
    s.open("recipes/soups.binc");
    s.press(KeyCode::Down);
    s.app
        .handle(Event::Terminal(event::Event::Paste("xq".into())));
    assert!(!s.app.is_done && s.screen().contains("Tomato soup"));
    s.press(KeyCode::Char('/'));
    s.app
        .handle(Event::Terminal(event::Event::Paste("tomato\n".into())));
    assert!(s.screen().contains("/ tomato"));
    s.press(KeyCode::Enter);
    s.press(KeyCode::Char('e'));
    s.app
        .handle(Event::Terminal(event::Event::Paste(" 2\n".into())));
    s.press(KeyCode::Enter);
    s.wait_for("• Tomato soup 2  recipe");
}

/// The answer of the server gets lost, and it has removed its history when the connection is back
#[test]
fn unclear_changes() {
    let mut s = Setup::new("unclear");
    s.server = None;
    let documents = s.folder.join("server");
    let config = || {
        let address = "127.0.0.1:0".parse().unwrap();
        let mut config = binc_server::Config::new(documents.clone(), address);
        config.tcp_address = Some(address);
        config.keep_history = Some(Duration::from_millis(1000));
        config.compaction_interval = Duration::from_millis(100);
        config
    };
    let server = start_again(config);
    let proxy = proxy::Proxy::start(server.tcp_address.unwrap());
    let other = Repo::new()
        .open(format!("binc://{}/recipes/soups.binc", server.address))
        .unwrap();
    other.wait(LIMIT).unwrap();
    s.top = format!("binc+tcp://127.0.0.1:{}", proxy.port);
    s.server = Some(server);

    s.open("recipes/soups.binc");
    s.press(KeyCode::Down);
    let set = |value: &AtomicBool, to| value.store(to, Ordering::Relaxed);
    set(&proxy.is_mute, true);
    s.press(KeyCode::Char('a'));
    s.enter("Leek soup");
    let has_leek = || other.view().nodes().len() == 3;
    let end = Instant::now() + LIMIT;
    while !has_leek() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(5));
    }
    set(&proxy.is_down, true);
    s.wait_for("○ no connection, 1 change waits");
    // Until the history with it is gone
    thread::sleep(Duration::from_millis(1500));
    set(&proxy.is_mute, false);
    set(&proxy.is_down, false);
    s.wait_for("Changes by you");
    assert!(
        s.screen()
            .contains("The connection was lost while a change was sent")
    );
    assert_eq!(s.screen().matches("• Leek soup").count(), 2);
    s.press(KeyCode::Esc);
    s.wait_for("Some changes wait for your decision. Press ! for that");
    s.press(KeyCode::Char('!'));
    s.wait_for("Changes by you");
    s.press(KeyCode::Char('d'));
    s.wait_until_sent();
    assert_eq!(s.screen().matches("• Leek soup").count(), 1);
    assert!(has_leek());
}

/// Documents are renamed, deleted, put back and removed for good, here and by others (SP18)
#[test]
fn renaming_and_deleting() {
    let mut s = Setup::new("moving");
    let host = s.host();
    let at = |s: &Setup, path: &str| format!("{}/{path}", s.top);
    let other = Repo::new();
    s.app.start(Place::parse(&s.top).unwrap());
    s.wait_for("▸ recipes/");
    s.press(KeyCode::Enter);
    s.wait_for("   soups.binc");
    s.press(KeyCode::Char('R'));
    assert!(s.screen().contains("New name, or a path: soups.binc"));
    (0..5).for_each(|_| s.press(KeyCode::Backspace));
    s.enter("-old.binc");
    s.wait_for("It is recipes › soups-old.binc now");
    s.wait_for("   soups-old.binc");

    // Somebody else moves it while it is open
    s.press(KeyCode::Enter);
    s.wait_for("● live");
    let (old, new) = (at(&s, "recipes/soups-old.binc"), at(&s, "all/s.binc"));
    other.move_to(&old, None, &new).unwrap();
    s.wait_for(&format!("{host} › all › s.binc"));
    let recent = s.app.sources.recent.clone();
    let wanted = Place::parse(&new).unwrap();
    let end = Instant::now() + LIMIT;
    while recent.load().first() != Some(&wanted) {
        assert!(Instant::now() < end, "{:?}", recent.load());
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!recent.load().contains(&Place::parse(&old).unwrap()));

    // And deletes it, which doesn't stop anybody
    other.delete(&new, None).unwrap();
    s.wait_for("It is in the trash, and b puts it back");
    s.wait_for(&format!("{host} › trash › all › s.binc"));
    s.press(KeyCode::Down);
    s.press(KeyCode::Char('e'));
    s.enter(" 2");
    s.wait_for("Tomato soup 2");
    s.press(KeyCode::Char('b'));
    assert!(s.screen().contains("Put it back as: /all/s.binc"));
    s.enter("");
    s.wait_for(&format!("{host} › all › s.binc"));

    // An address from before leads there as well
    s.press(KeyCode::Char('p'));
    s.wait_for("Places");
    s.app
        .start(Place::parse(&at(&s, "recipes/soups.binc")).unwrap());
    s.wait_for("● live");
    s.wait_for(&format!("{host} › all › s.binc"));

    // Gone for good, but not here
    other.delete(&new, None).unwrap();
    other.delete(&at(&s, ".trash"), None).unwrap();
    s.wait_for("discard it");
    s.press(KeyCode::Esc);
    s.wait_for("Press ! to decide");
    s.press(KeyCode::Char('!'));
    s.press(KeyCode::Char('b'));
    s.enter("");
    s.wait_for("● live");
    s.wait_for("Tomato soup 2");

    // The trash of the server
    s.press(KeyCode::Char('p'));
    s.wait_for("Places");
    s.app.start(Place::parse(&at(&s, "all")).unwrap());
    s.wait_for("1 item");
    s.press(KeyCode::Char('x'));
    assert!(
        s.screen()
            .contains("Put s.binc into the trash of the server? y/n")
    );
    s.press(KeyCode::Char('n'));
    s.press(KeyCode::Char('x'));
    s.press(KeyCode::Char('y'));
    s.wait_for("s.binc is in the trash. T shows it");
    s.wait_for("Nothing is here yet");
    s.press(KeyCode::Char('T'));
    s.wait_for("   all/s.binc");
    s.wait_for("Tomato soup 2");
    s.press(KeyCode::Char('x'));
    assert!(s.screen().contains("Remove s.binc for good?"));
    s.press(KeyCode::Esc);
    s.press(KeyCode::Char('b'));
    s.enter("");
    s.wait_for("It is all › s.binc now");
    s.wait_for("Nothing is here yet");
    s.press(KeyCode::Esc);
    s.wait_for("notes.txt");
}

#[test]
fn all_commands() {
    let mut s = Setup::new("commands");
    s.open("recipes/soups.binc");
    s.press(KeyCode::Down);
    s.press(KeyCode::Char(':'));
    s.type_text("name");
    let text = s.screen();
    assert!(
        text.contains("Change the name") && !text.contains("Undo"),
        "{text}"
    );
    // It does the same as the key
    s.press(KeyCode::Enter);
    s.wait_for("Name of Tomato soup");
    s.press(KeyCode::Esc);
    s.press(KeyCode::Char('?'));
    s.type_text("history");
    s.press(KeyCode::Enter);
    s.wait_for("History 1 / 1");
    s.press(KeyCode::Char(':'));
    s.type_text("back to now");
    s.press(KeyCode::Enter);
    assert!(!s.screen().contains("History"));
    // No typo does something
    s.press(KeyCode::Char(':'));
    s.type_text("qx");
    s.press(KeyCode::Enter);
    assert!(s.screen().contains("Nothing found"));
    s.press(KeyCode::Esc);
    assert!(!s.app.is_done && s.app.menu.is_none());
    // The list is longer than the window
    s.press(KeyCode::Char(':'));
    for _ in 0..100 {
        s.press(KeyCode::Down);
    }
    assert!(s.screen().contains("First and last"));
}

/// From a plan to a person in another document, and back (SP17)
#[test]
fn following_references() {
    use binc::source::Reference;
    let mut s = Setup::new("references");
    let folder = s.folder.join("files");
    std::fs::create_dir_all(folder.join("team")).unwrap();
    let new = |path: &str| {
        let doc = Repo::new().create();
        crate::commands::files::set_new_id(&doc).unwrap();
        doc.save_as(folder.join(path)).unwrap();
        doc
    };
    let (people, plan) = (new("people.binc"), new("team/plan.binc"));
    let add = |doc: &DocHandle, name: &str| {
        let added = doc.transact(|tx| {
            let node = tx.add_node("", NodeId::ROOT_NODE)?;
            tx.set_name(node, name)?;
            Ok(node)
        });
        added.unwrap()
    };
    add(&people, "Priya");
    let walter = add(&people, "Walter Sobchak");
    let source = plan.add_source(&people, "People").unwrap();
    let task = add(&plan, "Book a room");
    let other = add(&plan, "Pay");
    plan.transact(|tx| {
        tx.set_attribute(task, "after", Reference::here(other))?;
        tx.set_attribute(task, "who", Reference::to(source, walter, "Walter"))
    })
    .unwrap();
    people.save().unwrap();
    plan.save().unwrap();
    drop((people, plan));

    s.app.start(Place::Local(folder.join("team/plan.binc")));
    s.wait_for("Book a room");
    s.wait_for("source 1  People");
    s.press(KeyCode::Down);
    let screen = s.screen();
    assert!(screen.contains("Pay (#2)"), "{screen}");
    assert!(screen.contains("Walter (People#2)"), "{screen}");
    // In the same document
    s.press(KeyCode::Tab);
    s.press(KeyCode::Enter);
    assert!(s.screen().contains(" Pay ─"), "{}", s.screen());

    // The other one isn't below the folder of this one, so it is only opened after a yes
    s.press(KeyCode::Up);
    s.press(KeyCode::Tab);
    s.press(KeyCode::Down);
    s.press(KeyCode::Char('f'));
    s.wait_for("Another document");
    s.press(KeyCode::Esc);
    assert!(!s.screen().contains("Another document"));
    s.press(KeyCode::Enter);
    s.press(KeyCode::Enter);
    s.wait_for("files › people.binc");
    s.wait_for(" Walter Sobchak ─");
    // Back to the same node
    s.press(KeyCode::Esc);
    s.wait_for("team › plan.binc");
    s.wait_for(" Book a room ─");

    // A new value, whose node is found in the other document
    s.press(KeyCode::Tab);
    s.press(KeyCode::Down);
    s.press(KeyCode::Char('e'));
    s.wait_for("People#2");
    s.press(KeyCode::Backspace);
    s.type_text("/Priya");
    s.press(KeyCode::Enter);
    s.wait_for("Priya (People#1)");
    s.press(KeyCode::Char('e'));
    s.type_text("2");
    s.press(KeyCode::Enter);
    s.wait_for("there is no node 12");
    // One in this document
    s.press(KeyCode::Char('a'));
    s.type_text("next:reference=/Pay");
    s.press(KeyCode::Enter);
    s.wait_for("next   Pay (#2)");

    // Without the file, one stays where one was
    std::fs::remove_file(folder.join("people.binc")).unwrap();
    s.press(KeyCode::Up);
    s.press(KeyCode::Enter);
    s.wait_for("Not saved");
    s.press(KeyCode::Char('s'));
    s.wait_for("No such file");
    s.wait_for(" Book a room ─");
    s.press(KeyCode::Esc);
    s.wait_until(|app| app.document.is_none());
}
