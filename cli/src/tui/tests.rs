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
            app: App::new(
                Repo::new(),
                Logins::in_folder(folder.join("logins")),
                sender,
            ),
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
            if let Ok(event) = self.events.recv_timeout(Duration::from_millis(50)) {
                self.app.handle(event);
            }
        }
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
    s.wait_for("127.0.0.1 › recipes");
    // A document isn't received without asking
    s.wait_for("Press space to look inside");
    s.press(KeyCode::Char(' '));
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
    s.wait_for("Press space to look inside");
    s.app
        .start(Place::parse(&format!("{}/nothing", s.top)).unwrap());
    s.wait_for("there is nothing with this name");

    // The most important keys are always there
    for width in [100, 62, 50, 20] {
        s.app.error = None;
        s.terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
        let text = s.screen();
        assert!(text.contains("? help") && text.contains("q quit"), "{text}");
        assert!(text.contains("Press space"), "{text}");
    }
    s.terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();

    // Local folders have sizes, and small documents are shown at once
    let local = s.folder.join("server/recipes");
    s.app.start(Place::parse(local.to_str().unwrap()).unwrap());
    s.wait_for(" B  now ");
    s.wait_for("Tomato soup  recipe");
    s.press(KeyCode::Left);
    s.wait_for("notes.txt");
    s.press(KeyCode::Down);
    s.wait_for("This is not a binc document");
}
