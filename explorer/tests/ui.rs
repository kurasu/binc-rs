//! The whole application in a window that isn't on the screen, with keys and the mouse.
//!
//! With `EXPLORER_PICTURES=<folder>`, each `picture` is written there, to look at.
#![cfg(target_os = "macos")]

use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::transaction::Transaction;
use binc_explorer::app::{self, Explorer};
use binc_explorer::icons::Icons;
use binc_explorer::places::{Place, Recent};
use binc_explorer::services::Services;
use binc_explorer::store::{ROOT, Store};
use binc_explorer::tree::node_title;
use binc_explorer::widgets::Marks;
use binc_login::Logins;
use binc_repo::{Repo, View};
use gpui::{
    Action, AnyWindowHandle, App, Context, Entity, Modifiers, MouseButton, Pixels, Point,
    VisualTestAppContext, Window, WindowHandle, point, prelude::*, px, size,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Test {
    cx: VisualTestAppContext,
    window: WindowHandle<Explorer>,
    app: Entity<Explorer>,
}

/// Everything that the tests write
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("binc-explorer-{}", std::process::id()))
}

fn example(name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/conventions/examples");
    let to = folder().join("examples");
    std::fs::create_dir_all(&to).unwrap();
    // Others in the same folder are the sources
    for name in ["tasks", "people", "assigned"] {
        let name = format!("{name}.binc");
        if !to.join(&name).exists() {
            std::fs::copy(from.join(&name), to.join(&name)).unwrap();
        }
    }
    to.join(format!("{name}.binc"))
}

impl Test {
    /// A window without a document, which has nothing from the user
    fn new() -> Test {
        Test::with_user("Tom Reed")
    }

    fn with_user(user: &str) -> Test {
        let platform = gpui_platform::current_platform(false);
        let mut cx = VisualTestAppContext::with_asset_source(platform, Arc::new(Icons));
        let own = folder().join(user);
        cx.update(|cx| {
            let logins = Logins::in_folder(own.join("logins"));
            let recent = Recent::new(Some(own.join("recent")));
            let storage = Some(own.join("documents"));
            app::init(Services::new(storage, logins, recent, user.into()), cx);
            cx.set_global(Marks::default());
        });
        let window = cx
            .open_offscreen_window(size(px(1180.), px(780.)), |window, cx| {
                cx.new(|cx| Explorer::new(window, cx))
            })
            .unwrap();
        let app = cx.update(|cx| window.entity(cx).unwrap());
        cx.update(|cx| app.update(cx, |app, cx| app.set_dark(false, cx)));
        let mut test = Test { cx, window, app };
        test.draw();
        test
    }

    fn open(path: &Path) -> Test {
        let mut test = Test::new();
        test.open_place(Place::Local(path.into()));
        test
    }

    fn open_place(&mut self, place: Place) {
        self.store(|store, cx| store.open(place, None, cx));
        self.wait("document", |store| {
            store.busy().is_none() && !store.shown().nodes().attribute_names.is_empty()
        });
        self.draw();
    }

    fn any(&self) -> AnyWindowHandle {
        self.window.into()
    }

    fn store<R>(&mut self, f: impl FnOnce(&mut Store, &mut Context<Store>) -> R) -> R {
        let app = self.app.clone();
        let result = self.cx.update(|cx| {
            let store = app.read(cx).parts.store.clone();
            store.update(cx, f)
        });
        self.draw();
        result
    }

    fn view(&mut self) -> View {
        self.read(|store| store.shown().clone())
    }

    fn read<R>(&mut self, f: impl FnOnce(&Store) -> R) -> R {
        let app = self.app.clone();
        self.cx.read(|cx| f(app.read(cx).parts.store.read(cx)))
    }

    fn transact<R>(
        &mut self,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> R {
        self.store(|store, cx| store.edit(cx, edit).unwrap())
    }

    fn keys(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.cx.simulate_keystrokes(self.any(), key);
            self.draw();
        }
    }

    fn write(&mut self, text: &str) {
        self.cx.simulate_input(self.any(), text);
        self.draw();
    }

    fn act(&mut self, action: impl Action) {
        self.cx.dispatch_action(self.any(), action);
        self.draw();
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let any = self.any();
        let draw = |_: gpui::AnyView, window: &mut Window, cx: &mut App| {
            cx.global_mut::<Marks>().0.clear();
            window.refresh();
            window.draw(cx).clear(cx);
        };
        self.cx.update_window(any, draw).unwrap();
        self.cx.run_until_parked();
    }

    fn is_drawn(&mut self, name: &str) -> bool {
        self.cx.read(|cx| cx.global::<Marks>().0.contains_key(name))
    }

    /// A part of an element, from 0 to 1 in both directions
    fn part_of(&mut self, name: &str, part: (f32, f32)) -> Point<Pixels> {
        self.draw();
        self.cx.read(|cx| {
            let marks = &cx.global::<Marks>().0;
            let bounds = marks.get(name).unwrap_or_else(|| {
                let mut names: Vec<_> = marks.keys().collect();
                names.sort();
                panic!("{name} is not there, only {names:?}")
            });
            point(
                bounds.left() + bounds.size.width * part.0,
                bounds.top() + bounds.size.height * part.1,
            )
        })
    }

    fn click(&mut self, name: &str) {
        let at = self.part_of(name, (0.5, 0.5));
        self.click_at(at, MouseButton::Left);
    }

    fn click_at(&mut self, at: Point<Pixels>, button: MouseButton) {
        let (any, none) = (self.any(), Modifiers::default());
        self.cx.simulate_mouse_move(any, at, None, none);
        self.draw();
        self.cx.simulate_mouse_down(any, at, button, none);
        self.cx.simulate_mouse_up(any, at, button, none);
        self.draw();
    }

    fn drag(&mut self, from: &str, to: &str, part: (f32, f32)) {
        let (any, none, left) = (self.any(), Modifiers::default(), MouseButton::Left);
        let (from, to) = (self.part_of(from, (0.3, 0.5)), self.part_of(to, part));
        self.cx.simulate_mouse_move(any, from, None, none);
        self.draw();
        self.cx.simulate_mouse_down(any, from, left, none);
        for i in 1..=5 {
            let at = from + (to - from) * (i as f32 / 5.);
            self.cx.simulate_mouse_move(any, at, Some(left), none);
            self.draw();
        }
        self.cx.simulate_mouse_up(any, to, left, none);
        self.draw();
    }

    /// Replace the text in a field, as with the keyboard
    fn fill(&mut self, name: &str, text: &str) {
        self.click(name);
        self.keys("cmd-a");
        self.write(text);
    }

    /// The rows of the tree, with a `-` for each level
    fn rows(&mut self) -> Vec<String> {
        self.read(|store| {
            let view = store.shown();
            let line = |row: &binc_view::tree::Row| {
                let title = node_title(view, view.get(row.id).unwrap());
                format!("{}{title}", "-".repeat(row.depth))
            };
            store.rows().iter().map(line).collect()
        })
    }

    fn value(&mut self, id: NodeId, name: &str) -> Option<AttributeValue> {
        let view = self.view();
        let key = view.nodes().attribute_names.get_index(name)?;
        view.get(id)?.get_attribute(key).cloned()
    }

    fn text(&mut self, id: NodeId, name: &str) -> String {
        self.value(id, name)
            .map_or(String::new(), |v| v.to_string())
    }

    fn typed(&mut self, id: NodeId, name: &str) -> String {
        let value = self.value(id, name).unwrap();
        format!("{} {value}", binc::attributes::attribute_type(&value))
    }

    fn name(&mut self, id: NodeId) -> String {
        let view = self.view();
        view.get(id)
            .and_then(|n| n.get_name())
            .unwrap_or("")
            .to_string()
    }

    /// For something that other threads do
    fn wait(&mut self, what: &str, mut is_there: impl FnMut(&Store) -> bool) {
        let start = Instant::now();
        while !self.read(&mut is_there) {
            assert!(start.elapsed() < Duration::from_secs(20), "no {what}");
            std::thread::sleep(Duration::from_millis(5));
            self.cx.run_until_parked();
        }
    }

    fn picture(&mut self, name: &str) {
        self.draw();
        if let Ok(folder) = std::env::var("EXPLORER_PICTURES") {
            let picture = self.cx.capture_screenshot(self.any()).unwrap();
            picture
                .save(PathBuf::from(folder).join(format!("{name}.png")))
                .unwrap();
        }
    }
}

fn node(index: usize) -> NodeId {
    NodeId::new(index)
}

/// A document is made, edited with the keyboard and saved
fn typing() {
    let mut test = Test::new();
    test.picture("start");
    test.click("start New");
    assert_eq!(test.rows(), ["Document"]);
    test.keys("cmd-enter");
    test.write("First");
    test.keys("enter cmd-enter");
    test.write("Second");
    test.keys("enter cmd-shift-enter");
    test.write("Inside");
    test.keys("enter");
    assert_eq!(test.rows(), ["Document", "-First", "-Second", "--Inside"]);
    // The keys move the selection and the node
    test.keys("left");
    assert_eq!(test.read(Store::selected), node(2));
    test.keys("alt-up");
    assert_eq!(test.rows(), ["Document", "-Second", "--Inside", "-First"]);
    test.keys("left");
    assert_eq!(test.rows(), ["Document", "-Second", "-First"]);
    test.keys("right down alt-left");
    assert_eq!(test.rows(), ["Document", "-Second", "-Inside", "-First"]);
    test.keys("cmd-z");
    assert_eq!(test.rows(), ["Document", "-Second", "--Inside", "-First"]);
    test.keys("cmd-shift-z backspace");
    assert_eq!(test.rows(), ["Document", "-Second", "-First"]);
    assert_eq!(test.read(Store::selected), node(1));
    // Escape keeps the name
    test.keys("enter");
    test.write("Something else");
    test.keys("escape");
    assert_eq!(test.name(node(1)), "First");
    test.picture("typing");

    let path = folder().join("typing.binc");
    assert!(test.read(Store::would_lose_changes));
    test.store(|store, cx| store.save_as(path.clone(), cx));
    test.wait("file", |store| store.busy().is_none());
    assert!(!test.read(Store::has_unsaved_changes));
    let saved = Repo::new().list_with(folder(), binc_repo::Details::ALL);
    assert!(saved.unwrap().iter().any(|e| e.name == "typing.binc"));
    // The next save goes to the same file
    test.keys("enter");
    test.write("Changed");
    test.keys("enter cmd-s");
    test.wait("save", |store| {
        store.busy().is_none() && !store.has_unsaved_changes()
    });
    drop(test);
    let mut test = Test::open(&path);
    assert_eq!(test.rows(), ["Document", "-Second", "-Changed"]);
}

/// Every kind of value in the list of all values
fn values() {
    let mut test = Test::new();
    test.click("start New");
    let id = test.transact(|tx| {
        let id = tx.add_node("com.example.thing", ROOT)?;
        tx.set_name(id, "Everything")?;
        tx.set_string(id, "title", "A text")?;
        tx.set_bool(id, "is done", false)?;
        tx.set_attribute(id, "count", 7u8)?;
        tx.set_attribute(id, "ratio", 0.5f64)?;
        tx.set_attribute(id, "due", "2027-01-11".parse::<binc::time::Time>().unwrap())?;
        tx.set_attribute(id, "raw", (0..40u8).collect::<Vec<_>>())?;
        let table = binc::array::Array::new(&[3, 2], &[1f32, 2., 3., 4., 5., 6.]).unwrap();
        tx.set_attribute(id, "table", table)?;
        tx.set_attribute(id, "other", binc::source::Reference::here(ROOT))?;
        let mut png = std::io::Cursor::new(vec![]);
        let image = image::RgbaImage::from_fn(60, 40, |x, y| {
            image::Rgba([(x * 4) as u8, (y * 6) as u8, 200, 255])
        });
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = binc::attributes::Image::new(png.into_inner()).unwrap();
        tx.set_attribute(id, "picture", png)?;
        Ok(id)
    });
    test.keys("down");
    assert_eq!(test.read(Store::selected), id);
    std::thread::sleep(Duration::from_millis(200));
    test.picture("values");

    // Texts are stored with every key
    test.fill("field title", "Another");
    assert_eq!(test.text(id, "title"), "Another");
    // Numbers at the end, and they keep their type
    test.fill("field count", "300");
    assert_eq!(test.text(id, "count"), "7");
    test.keys("enter");
    test.picture("wrong number");
    assert_eq!(test.text(id, "count"), "7");
    test.fill("field count", "12");
    test.click("field ratio");
    assert_eq!(test.typed(id, "count"), "U8 12");
    test.keys("cmd-a");
    test.write("0.25");
    // Going to another node stores it as well
    test.click("node 0");
    assert_eq!(test.typed(id, "ratio"), "F64 0.25");
    test.click(&format!("node {id}"));
    test.click("field is done");
    assert_eq!(test.typed(id, "is done"), "Bool true");
    test.fill("field due", "2027-02-01 18:00[Europe/Berlin]");
    test.keys("enter");
    assert_eq!(test.text(id, "due"), "2027-02-01T18:00:00[Europe/Berlin]");
    test.fill("field name", "All of it");
    assert_eq!(test.name(id), "All of it");
    test.fill("field type", "com.example.other");
    test.keys("enter");
    let view = test.view();
    let kind = view.get(id).unwrap().type_id;
    assert_eq!(view.type_name(kind), "com.example.other");
    drop(view);
    test.keys("cmd-z");
    let view = test.view();
    let kind = view.get(id).unwrap().type_id;
    assert_eq!(view.type_name(kind), "com.example.thing");
    drop(view);

    // A new value
    test.click("add value");
    test.write("size");
    test.picture("new value");
    test.keys("enter");
    test.write("f32");
    test.keys("enter");
    assert_eq!(test.typed(id, "size"), "F32 0");
    test.keys("cmd-a");
    test.write("1.5");
    test.keys("enter");
    assert_eq!(test.typed(id, "size"), "F32 1.5");
    test.click("remove value title");
    assert!(test.value(id, "title").is_none());

    // Tags
    test.click("add tag");
    test.write("urgent");
    test.keys("enter");
    let has_tag = |test: &mut Test| test.view().get(id).unwrap().tags.len();
    assert_eq!(has_tag(&mut test), 1);
    test.store(|store, cx| store.toggle_tag(id, "urgent", cx));
    assert_eq!(has_tag(&mut test), 0);

    // An element of a table, once it is in sight
    test.transact(|tx| {
        for name in ["raw", "picture", "due", "is done"] {
            tx.remove_attribute(id, name)?;
        }
        Ok(())
    });
    test.click("cell 1 0");
    test.keys("cmd-a");
    test.write("9");
    test.picture("table");
    test.keys("enter");
    let Some(AttributeValue::Array(array)) = test.value(id, "table") else {
        panic!("no table");
    };
    assert_eq!(array.elements::<f32>().unwrap(), [1., 2., 9., 4., 5., 6.]);
}

/// Dragging, the menu of a node, and columns
fn mouse() {
    let mut test = Test::open(&example("tasks"));
    test.click("node 1");
    test.keys("right");
    let rows = |test: &mut Test| test.rows();
    let names = [
        "Document",
        "-Spring party",
        "--Book a room",
        "--Send invitations",
        "--Buy balloons",
        "--Hire a band",
        "--Order a cake",
        "--Choose the music",
        "--Tell the neighbours",
        "--Decorate",
        "-Garden",
    ];
    assert_eq!(rows(&mut test), names);
    // Into another node, and before it
    test.drag("node 8", "node 14", (0.3, 0.5));
    test.click("node 14");
    test.keys("right");
    let end = [
        "--Decorate",
        "-Garden",
        "--Water the flowers",
        "--Hire a band",
    ];
    assert_eq!(rows(&mut test)[8..], end);
    test.drag("node 8", "node 2", (0.3, 0.1));
    assert_eq!(rows(&mut test)[2..4], ["--Hire a band", "--Book a room"]);
    test.drag("node 8", "node 6", (0.3, 0.9));
    assert_eq!(
        rows(&mut test)[3..5],
        ["--Send invitations", "--Hire a band"]
    );
    // Not into itself
    let before = rows(&mut test);
    test.drag("node 1", "node 6", (0.3, 0.5));
    assert_eq!(rows(&mut test), before);

    let at = test.part_of("node 8", (0.3, 0.5));
    test.click_at(at, MouseButton::Right);
    test.picture("menu of a node");
    test.click("choice Remove");
    assert!(!rows(&mut test).contains(&"--Hire a band".to_string()));
    assert_eq!(test.read(Store::selected), node(7));

    // Names are edited in the row with two clicks
    test.keys("cmd-3");
    test.picture("columns");
    test.click("node 2");
    test.keys("right");
    assert_eq!(test.read(Store::selected), node(3));
    test.keys("down left up");
    assert_eq!(test.read(Store::selected), node(2));
    test.picture("columns of a task");
    test.drag("node 7", "node 2", (0.3, 0.1));
    let view = test.view();
    assert_eq!(view.get(node(1)).unwrap().children[0], node(7));
    drop(view);
    test.act(app::ShowColumns);
    assert_eq!(rows(&mut test)[2], "--Buy balloons");
}

/// The form for tasks changes only what it should
fn tasks() {
    let mut test = Test::open(&example("tasks"));
    test.store(|store, cx| store.expand_all(cx));
    test.picture("tree of tasks");
    test.click("node 2");
    test.picture("task");
    test.click("choice of status 2");
    test.click("choice Done");
    assert_eq!(test.text(node(2), "status"), "completed");
    assert_ne!(test.text(node(2), "completed"), "");
    assert_eq!(test.text(node(2), "com.example.color"), "red");
    test.click("choice of status 2");
    test.click("choice Open");
    assert!(test.value(node(2), "status").is_none());
    assert!(test.value(node(2), "completed").is_none());
    // Smaller ones can be finished in the list
    test.click("done 4");
    assert_eq!(test.text(node(4), "status"), "completed");
    test.fill("field due", "2027-03-02 10:00");
    test.keys("enter");
    assert_eq!(test.text(node(2), "due"), "2027-03-02T10:00:00");
    test.fill("field due", "soon");
    test.keys("enter");
    test.picture("wrong time");
    assert_eq!(test.text(node(2), "due"), "2027-03-02T10:00:00");
    test.keys("escape cmd-a backspace enter");
    assert!(test.value(node(2), "due").is_none());
    test.click("add task");
    test.write("Pay for it");
    test.keys("enter");
    let new = test.read(Store::selected);
    assert_eq!(test.name(new), "Pay for it");
    assert_ne!(test.text(new, "uid"), "");

    // What is unknown is shown, and stays
    test.click("node 12");
    test.picture("unknown status");
    assert_eq!(test.text(node(12), "status"), "waiting");
    test.click("node 13");
    test.picture("unknown times");
    assert_eq!(test.text(node(13), "due"), "tomorrow");
    test.click("tab All values");
    test.picture("all values of a task");
    assert!(test.is_drawn("field due"));
}

/// The form for people, and references to them
fn people() {
    let mut test = Test::open(&example("people"));
    test.store(|store, cx| store.expand_all(cx));
    test.click("node 2");
    test.fill("field organization", "Reed and Sons");
    assert_eq!(test.text(node(2), "organization"), "Reed and Sons");
    test.fill("field birthday", "--05-02");
    test.keys("enter");
    assert_eq!(test.text(node(2), "birthday"), "--05-02");
    test.picture("person");
    test.click("add contact");
    let contact = *test.view().get(node(2)).unwrap().children.last().unwrap();
    assert_eq!(test.text(contact, "kind"), "email");
    test.click(&format!("remove {contact}"));
    assert_eq!(test.view().get(node(2)).unwrap().children.len(), 4);
    drop(test);

    let mut test = Test::open(&example("assigned"));
    test.store(|store, cx| store.expand_all(cx));
    test.click("node 9");
    test.picture("assigned");
    let AttributeValue::Reference(old) = test.value(node(9), "assignee").unwrap() else {
        panic!("no reference");
    };
    assert_eq!(test.read(|store| store.name_of(&old)), "Walter Sobchak");
    // Somebody from the same document
    test.click("choose assignee");
    test.write("lena");
    test.picture("choose a person");
    test.keys("enter");
    let AttributeValue::Reference(new) = test.value(node(9), "assignee").unwrap() else {
        panic!("no reference");
    };
    assert_eq!((new.source, new.node), (None, node(1)));
    assert_eq!(new.name, "Lena Fischer");
    // Somebody new
    test.click("add participant");
    test.write("Nora Lind");
    test.keys("enter");
    let last = *test.view().get(node(9)).unwrap().children.last().unwrap();
    assert_eq!(test.name(last), "Nora Lind");
    let AttributeValue::Reference(person) = test.value(last, "person").unwrap() else {
        panic!("no reference");
    };
    assert_eq!(test.name(person.node), "Nora Lind");
    test.click(&format!("choice of reply {last}"));
    test.click("choice Declined");
    assert_eq!(test.text(last, "reply"), "declined");
    // Following a link in the same document
    test.store(|store, cx| store.select(person.node, cx));
    test.picture("new person");
}

fn main() {
    let all: [(&str, fn()); 5] = [
        ("typing", typing),
        ("values", values),
        ("mouse", mouse),
        ("tasks", tasks),
        ("people", people),
    ];
    let wanted: Vec<_> = std::env::args().skip(1).collect();
    std::fs::create_dir_all(folder()).unwrap();
    for (name, test) in all {
        if wanted.is_empty() || wanted.iter().any(|w| w == name) {
            test();
            println!("{name}: ok");
        }
    }
    std::fs::remove_dir_all(folder()).unwrap();
}
