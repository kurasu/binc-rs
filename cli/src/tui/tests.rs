use super::*;
use binc::node_id::NodeId;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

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
    Sources {
        repo: Repo::new().with_tokens(std::sync::Arc::new(logins.clone())),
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
    s.wait_for("1 items");
    s.press(KeyCode::Left);
    // What was there before is still shown
    assert!(s.screen().contains("notes.txt"));
    s.press(KeyCode::Char('?'));
    assert!(s.screen().contains("Look inside, without opening"));
    s.press(KeyCode::Char('q'));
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
