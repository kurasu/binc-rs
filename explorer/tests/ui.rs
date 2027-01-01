//! The whole application in a window that isn't on the screen, with keys and the mouse.
//!
//! With `EXPLORER_PICTURES=<folder>`, each `picture` is written there, to look at.
#![cfg(target_os = "macos")]

use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::node_id::NodeId;
use binc::transaction::Transaction;
use binc_explorer::app::{self, Explorer};
use binc_explorer::frame::{Pretended, Request};
use binc_explorer::icons::Icons;
use binc_explorer::places::{Place, Recent};
use binc_explorer::services::Services;
use binc_explorer::store::{ROOT, Store};
use binc_explorer::tree::node_title;
use binc_explorer::values::set_from_file;
use binc_explorer::widgets::Marks;
use binc_login::Logins;
use binc_repo::{Location, Repo, Right, Rights, View, Who};
use gpui::{
    Action, AnyWindowHandle, App, Context, Entity, Modifiers, MouseButton, MouseDownEvent, Pixels,
    Point, ResizeEdge, Tiling, VisualTestAppContext, Window, WindowButton, WindowButtonLayout,
    WindowHandle, point, prelude::*, px, size,
};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct Test {
    cx: VisualTestAppContext,
    window: WindowHandle<Explorer>,
    app: Entity<Explorer>,
}

/// Everything takes much less, also on a busy computer
const LIMIT: Duration = Duration::from_secs(8);

/// Everything that the tests write
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("binc-explorer-{}", std::process::id()))
}

fn example(name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/conventions/examples");
    let to = folder().join("examples");
    std::fs::create_dir_all(&to).unwrap();
    // Others in the same folder are the sources
    for name in [
        "tasks",
        "people",
        "assigned",
        "events",
        "repeating",
        "bookmarks",
    ] {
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
        // It can have been closed
        let _ = self.cx.update_window(any, draw);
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

    fn right_click(&mut self, name: &str) {
        let at = self.part_of(name, (0.3, 0.5));
        self.click_at(at, MouseButton::Right);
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
            if start.elapsed() > LIMIT {
                let known = self.read(|s| (s.failed.clone(), s.messages.clone()));
                panic!("no {what}, {known:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
            self.cx.run_until_parked();
        }
    }

    /// For something in a panel that another thread reads
    fn wait_for(&mut self, name: &str) {
        let start = Instant::now();
        while !self.is_drawn(name) {
            if start.elapsed() > LIMIT {
                self.picture("missing");
                panic!("no {name}");
            }
            std::thread::sleep(Duration::from_millis(5));
            self.draw();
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
        tx.set_attribute_with_unit(id, "ratio", 0.5f64, "Cel")?;
        tx.set_decimal(id, "price", "12.50".parse().unwrap(), "EUR")?;
        let prices = binc::array::Array::new(&[2], &[1999i64, 50]).unwrap();
        tx.set_attribute_with_unit(id, "prices", prices, binc::unit::Unit::new("EUR", 2))?;
        tx.set_attribute(id, "due", "2027-01-11".parse::<binc::time::Time>().unwrap())?;
        tx.set_attribute(id, "raw", (0..40u8).collect::<Vec<_>>())?;
        let table = binc::array::Array::new(&[3, 2], &[1f32, 2., 3., 4., 5., 6.]).unwrap();
        tx.set_attribute_with_unit(id, "table", table, "m/s")?;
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
    image_files(&mut test, id);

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
    // 20 is never 0.20, and nothing is cut off
    test.fill("field price", "19.999");
    test.keys("enter");
    assert_eq!(test.typed(id, "price"), "I64 1250");
    test.picture("too many digits");
    test.fill("field price", "20");
    test.keys("enter");
    assert_eq!(test.typed(id, "price"), "I64 2000");
    test.click("field ratio");
    assert_eq!(test.typed(id, "count"), "U8 12");
    test.keys("cmd-a");
    test.write("0.25");
    // Going to another node stores it as well
    test.click("node 0");
    assert_eq!(test.typed(id, "ratio"), "F64 0.25");
    let view = test.view();
    assert_eq!(
        view.nodes().node(id).unwrap().unit("ratio"),
        Some(&"Cel".into())
    );
    drop(view);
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
    test.write("9");
    test.picture("table");
    test.keys("enter");
    let Some(AttributeValue::Array(array)) = test.value(id, "table") else {
        panic!("no table");
    };
    assert_eq!(array.elements::<f32>().unwrap(), [1., 2., 9., 4., 5., 6.]);
}

/// Tables that are larger than the window, and than the memory
fn tables() {
    use binc::array::Array;
    let mut test = Test::new();
    test.click("start New");
    let id = test.transact(|tx| {
        let id = tx.add_node("measurement", ROOT)?;
        tx.set_name(id, "Temperatures")?;
        let large = Array::zeros(binc::array::ElementType::F32, &[1_000_000_000_000, 300])?;
        tx.set_attribute(id, "large", large)?;
        Ok(id)
    });
    test.store(|store, cx| store.select(id, cx));
    let array = |test: &mut Test, name: &str| match test.value(id, name) {
        Some(AttributeValue::Array(array)) => array,
        _ => panic!("no array"),
    };
    // Typing in an element, and going on with the keys
    test.click("cell 2 1");
    test.write("1.5");
    test.keys("tab");
    test.write("2.5");
    test.keys("enter");
    test.write("nothing");
    test.keys("enter");
    test.picture("table wrong");
    test.keys("escape");
    let large = array(&mut test, "large");
    assert_eq!(large.get::<f32>(&[2, 1]), Some(1.5));
    assert_eq!(large.get::<f32>(&[2, 2]), Some(2.5));
    // The last row and the last column
    test.keys("cmd-down cmd-right");
    assert!(test.is_drawn("cell 999999999999 299"));
    assert!(!test.is_drawn("cell 2 1"));
    test.write("7");
    test.keys("enter");
    let large = array(&mut test, "large");
    assert_eq!(large.get::<f32>(&[999_999_999_999, 299]), Some(7.));
    // Somewhere else, with the position and with the scroll bar
    test.click("position");
    test.fill("input Position", "1000000000000, 0");
    test.click("accept");
    assert!(test.is_drawn("accept"), "it is outside");
    test.fill("input Position", "123456789, 10");
    test.click("accept");
    assert!(test.is_drawn("cell 123456789 10"));
    let top = test.part_of("scroll 0", (0.5, 0.01));
    test.click_at(top, MouseButton::Left);
    assert!(test.is_drawn("cell 0 10"));
    // All of it would be more than any computer has
    test.click("cell 2 10");
    test.keys("cmd-a backspace cmd-c");
    let large = array(&mut test, "large");
    assert_eq!(large.get::<f32>(&[2, 1]), Some(1.5));
    test.picture("table too large");
    // In the place of the tree
    test.click("enlarge");
    assert!(!test.is_drawn("node 1"));
    test.keys("cmd-up cmd-left down down right");
    test.picture("table large");
    test.write("4");
    test.keys("enter");
    assert_eq!(array(&mut test, "large").get::<f32>(&[2, 1]), Some(4.));
    test.keys("cmd-z");
    assert_eq!(array(&mut test, "large").get::<f32>(&[2, 1]), Some(1.5));
    test.keys("escape");
    assert!(test.is_drawn("node 1"));

    // More dimensions, rows, and the clipboard
    test.transact(|tx| {
        tx.remove_attribute(id, "large")?;
        let numbers: Vec<u16> = (0..2 * 30 * 5).collect();
        tx.set_attribute(id, "layers", Array::new(&[2, 30, 5], &numbers)?)
    });
    assert!(test.is_drawn("cell 0 0"));
    test.click("Next 0");
    test.click("cell 1 1");
    test.keys("shift-down shift-right cmd-c");
    let copied = test.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("156\t157\n161\t162"));
    test.picture("table layers");
    test.click("cell 4 2");
    test.keys("right cmd-v");
    let layers = array(&mut test, "layers");
    assert_eq!(layers.get::<u16>(&[1, 5, 4]), Some(162));
    assert_eq!(layers.get::<u16>(&[0, 5, 4]), Some(29));
    // It doesn't fit there
    test.keys("right cmd-v");
    assert_eq!(layers.to_bytes(), array(&mut test, "layers").to_bytes());
    test.right_click("cell 4 4");
    test.picture("menu of a table");
    test.click("choice Add a row below");
    assert_eq!(array(&mut test, "layers").size(), [2, 31, 5]);
    test.right_click("cell 5 4");
    test.click("choice Remove the column");
    let layers = array(&mut test, "layers");
    assert_eq!(layers.size(), [2, 31, 4]);
    assert_eq!(layers.get::<u16>(&[1, 5, 3]), Some(0));
    assert_eq!(layers.get::<u16>(&[1, 6, 3]), Some(161));
    // Somebody else adds a row while one types
    test.click("cell 2 2");
    test.write("5");
    test.transact(|tx| tx.cut_array(id, "layers", 1, 0..1));
    test.keys("enter");
    assert_eq!(array(&mut test, "layers").get::<u16>(&[1, 2, 2]), Some(167));
    test.picture("table changed");
    test.keys("enter");
    assert_eq!(array(&mut test, "layers").get::<u16>(&[1, 2, 2]), Some(5));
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

/// The form for events, their rules, and single times that are different
fn events() {
    let mut test = Test::open(&example("repeating"));
    test.store(|store, cx| store.expand_all(cx));
    // A single time is known by when it is, not by its status
    assert_eq!(test.rows()[4], "--Mon 2026-03-23 10:00");
    test.click("node 1");
    test.picture("event");
    // Moving it moves the times that are different as well
    test.fill("field start", "2026-03-17 11:00[Europe/Berlin]");
    test.keys("enter");
    assert_eq!(
        test.text(node(1), "start"),
        "2026-03-17T11:00:00[Europe/Berlin]"
    );
    assert_eq!(
        test.text(node(4), "of"),
        "2026-03-24T11:00:00[Europe/Berlin]"
    );
    assert_eq!(
        test.text(node(5), "of"),
        "2026-03-31T11:00:00[Europe/Berlin]"
    );
    test.keys("escape");
    test.act(app::Undo);
    assert_eq!(
        test.text(node(1), "start"),
        "2026-03-16T10:00:00[Europe/Berlin]"
    );
    assert_eq!(test.text(node(4), "of"), "2026-03-23T10:00:00");

    // Another rule keeps the end
    test.click("choice of repeat 1");
    test.click("choice Every day");
    assert_eq!(test.text(node(1), "repeat"), "FREQ=DAILY;COUNT=4");
    test.click("end of the rule");
    test.click("choice On a day…");
    test.write("2026-04-02");
    test.picture("end of a rule");
    test.keys("enter");
    // In UTC, after summer time has begun
    assert_eq!(
        test.text(node(1), "repeat"),
        "FREQ=DAILY;UNTIL=20260402T080000Z"
    );
    test.click("end of the rule");
    test.click("choice There is no end");
    assert_eq!(test.text(node(1), "repeat"), "FREQ=DAILY");
    test.click("choice of repeat 1");
    test.click("choice Never");
    assert!(test.value(node(1), "repeat").is_none());

    // One time is cancelled, and another one gets a different place
    test.click("node 13");
    let before = test.view().get(node(13)).unwrap().children.len();
    test.click("cancel time 0");
    let change = *test.view().get(node(13)).unwrap().children.last().unwrap();
    assert_eq!(test.text(change, "of"), "2026-01-07");
    assert_eq!(test.text(change, "status"), "cancelled");
    test.click("change time 0");
    let change = test.read(Store::selected);
    assert_eq!(test.text(change, "of"), "2026-01-14");
    let after = test.view().get(node(13)).unwrap().children.len();
    assert_eq!(after, before + 2);
    test.fill("field location", "Church");
    assert_eq!(test.text(change, "location"), "Church");
    test.picture("different time");
    test.click("event");
    assert_eq!(test.read(Store::selected), node(13));
    test.picture("event with different times");

    // There is no location this time, or the one of the event
    test.click("node 5");
    test.click("field location");
    test.keys("cmd-a backspace");
    test.click("none location");
    assert_eq!(test.text(node(5), "location"), "");
    assert!(test.value(node(5), "location").is_some());
    test.click("none location");
    assert!(test.value(node(5), "location").is_none());

    // The weekdays of a rule move along
    test.click("node 22");
    test.fill("field start", "2026-09-04 18:00[Europe/Berlin]");
    test.keys("enter");
    let rule = test.text(node(22), "repeat");
    assert_eq!(rule, "FREQ=WEEKLY;BYDAY=WE;COUNT=3");
    // But no rule says "the day before the last Friday"
    test.click("node 25");
    let start = "2026-01-30T12:00:00[Europe/Berlin]";
    assert_eq!(test.text(node(25), "start"), start);
    test.fill("field start", "2026-01-29 12:00[Europe/Berlin]");
    test.keys("enter");
    test.picture("days that stay");
    assert_eq!(test.text(node(25), "start"), start);
    assert_eq!(test.text(node(25), "repeat"), "FREQ=MONTHLY;BYDAY=-1FR");
    test.fill("field start", "2026-01-30 13:00[Europe/Berlin]");
    test.keys("enter");
    let start = "2026-01-30T13:00:00[Europe/Berlin]";
    assert_eq!(test.text(node(25), "start"), start);

    // What can't be read is shown, and stays
    test.click("node 27");
    test.picture("unknown rule");
    test.fill("field start", "2026-01-04 20:00");
    test.keys("enter");
    assert_eq!(test.text(node(27), "repeat"), "every full moon");
    assert!(!test.is_drawn("end of the rule"));
    test.store(|store, cx| store.select(node(28), cx));
    test.picture("an event that never takes place");
    test.store(|store, cx| store.select(node(9), cx));
    test.picture("a change of a wrong time");
}

/// One time and all that follow, and rules that aren't usual
fn rules() {
    let mut test = Test::new();
    test.click("start New");
    let at = |text: &str| text.parse::<binc::time::Time>().unwrap();
    let id = test.transact(|tx| {
        let id = tx.add_node("binc.event", ROOT)?;
        tx.set_name(id, "Choir")?;
        tx.set_string(id, "location", "Church")?;
        // Far away, so that the day of the test doesn't matter
        tx.set_attribute(id, "start", at("2090-01-27T19:00[Europe/Berlin]"))?;
        Ok(id)
    });
    test.store(|store, cx| store.select(id, cx));
    let rule = |test: &mut Test, id| test.text(id, "repeat");
    let open = |test: &mut Test| {
        test.click("choice of repeat 1");
        test.click("choice Another rule…");
    };
    open(&mut test);
    test.picture("rule dialog");
    test.click("rule last");
    test.click("rule Friday");
    test.picture("rule last Friday");
    test.click("accept");
    assert_eq!(rule(&mut test, id), "FREQ=MONTHLY;BYDAY=-1FR");
    test.picture("event with last Friday");

    // It starts with what is there
    open(&mut test);
    test.click("rule year");
    test.click("rule day from Monday to Friday");
    test.click("rule Mar");
    test.fill("input interval", "2");
    test.picture("rule for years");
    test.keys("enter");
    let text = "FREQ=YEARLY;INTERVAL=2;BYMONTH=3;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1";
    assert_eq!(rule(&mut test, id), text);
    test.picture("event with a long rule");
    open(&mut test);
    test.click("rule months");
    test.click("rule Days");
    test.fill("input days of the month", "1, 40");
    test.click("accept");
    assert!(test.is_drawn("accept"), "there is no day 40");
    test.picture("rule with a wrong day");
    test.fill("input days of the month", "1, last");
    test.fill("input interval", "1");
    test.click("accept");
    assert_eq!(rule(&mut test, id), "FREQ=MONTHLY;BYMONTHDAY=1,-1");
    open(&mut test);
    test.click("rule week");
    test.click("rule Mon");
    test.picture("rule for weeks");
    test.click("accept");
    // The start is on a Friday
    assert_eq!(rule(&mut test, id), "FREQ=WEEKLY;BYDAY=MO,FR");
    open(&mut test);
    test.keys("escape");
    assert!(!test.is_drawn("accept"));

    // One time is cancelled, and everything from the one before it gets another place
    test.transact(|tx| tx.set_string(id, "repeat", "FREQ=WEEKLY;COUNT=6"));
    assert!(!test.is_drawn("change from time 0"));
    test.click("cancel time 3");
    test.click("change from time 2");
    let new = test.read(Store::selected);
    assert_ne!(new, id);
    assert_eq!(rule(&mut test, id), "FREQ=WEEKLY;UNTIL=20900203T180000Z");
    assert_eq!(rule(&mut test, new), "FREQ=WEEKLY;COUNT=4");
    assert_eq!(
        test.text(new, "start"),
        "2090-02-10T19:00:00[Europe/Berlin]"
    );
    assert_eq!(test.text(new, "location"), "Church");
    assert_eq!(test.view().get(new).unwrap().children.len(), 1);
    test.fill("field location", "School");
    test.picture("event from one time on");
    assert_eq!(test.text(id, "location"), "Church");
    test.keys("escape");
    test.act(app::Undo);
    test.act(app::Undo);
    assert_eq!(rule(&mut test, id), "FREQ=WEEKLY;COUNT=6");
    assert!(test.view().get(new).is_none());
}

/// Days that are chosen and not typed
fn calendar() {
    let today = binc_explorer::services::today().unwrap();
    let mut test = Test::new();
    test.click("start New");
    let at = |text: &str| text.parse::<binc::time::Time>().unwrap();
    let (event, person, other) = test.transact(|tx| {
        let event = tx.add_node("binc.event", ROOT)?;
        tx.set_attribute(event, "start", at("2027-01-27T19:00[Europe/Berlin]"))?;
        tx.set_string(event, "repeat", "FREQ=WEEKLY")?;
        let person = tx.add_node("binc.person", ROOT)?;
        let other = tx.add_node("thing", ROOT)?;
        tx.set_attribute(other, "built", at("2027-01-27"))?;
        tx.set_attribute(other, "length", at("PT1H"))?;
        Ok((event, person, other))
    });
    test.store(|store, cx| store.select(event, cx));
    test.click("calendar start");
    test.picture("calendar");
    test.click("Next month");
    test.click("day 2027-02-10");
    let start = "2027-02-10T19:00:00[Europe/Berlin]";
    assert_eq!(test.text(event, "start"), start);
    assert!(!test.is_drawn("years"));
    // With the keys, and what was typed before counts
    test.fill("field start", "2027-05-31 08:00");
    test.click("calendar start");
    test.keys("pagedown right down enter");
    assert_eq!(test.text(event, "start"), "2027-07-08T08:00:00");
    test.click("calendar start");
    test.keys("left escape");
    assert_eq!(test.text(event, "start"), "2027-07-08T08:00:00");

    test.click("end of the rule");
    test.click("choice On a day…");
    test.click("Next month");
    test.click("years");
    test.click("year 2028");
    test.picture("calendar for the end of a rule");
    let month = test
        .cx
        .update(|_| binc_explorer::services::today().unwrap());
    let (_, month, _) = month.date().unwrap();
    let month = month % 12 + 1;
    test.click(&format!("day 2028-{month:02}-15"));
    test.picture("end of a rule on a day");
    test.click("accept");
    let rule = test.text(event, "repeat");
    assert!(rule.starts_with("FREQ=WEEKLY;UNTIL=2028"), "{rule}");

    test.store(|store, cx| store.select(person, cx));
    test.click("calendar birthday");
    test.click("Earlier years");
    test.click("Earlier years");
    test.picture("calendar for a birthday");
    test.click("year 1985");
    let (_, month, _) = today.date().unwrap();
    test.click(&format!("day 1985-{month:02}-03"));
    let birthday = format!("Time 1985-{month:02}-03");
    assert_eq!(test.typed(person, "birthday"), birthday);

    test.store(|store, cx| store.select(other, cx));
    assert!(!test.is_drawn("calendar length"));
    test.click("calendar built");
    test.click("today");
    assert_eq!(test.text(other, "built"), today.to_string());
}

/// Tasks, people and events can be added anywhere, but in a document of another application only after a question
fn adding() {
    let mut test = Test::new();
    test.click("start New");
    let root = |test: &mut Test, choice: &str| {
        let at = test.part_of("node 0", (0.5, 0.5));
        test.click_at(at, MouseButton::Right);
        test.click(choice);
    };
    root(&mut test, "choice Add event inside");
    test.write("Choir");
    test.keys("enter");
    let new = test.read(Store::selected);
    assert_eq!(test.name(new), "Choir");
    assert_ne!(test.text(new, "uid"), "");
    test.picture("new event");

    test.transact(|tx| tx.set_string(ROOT, "binc.type", "https://example.com/drawing"));
    let count = test.view().nodes().len();
    root(&mut test, "choice Add task inside");
    test.picture("question about another application");
    test.keys("escape");
    assert_eq!(test.view().nodes().len(), count);
    root(&mut test, "choice Add task inside");
    test.click("answer Add");
    test.write("Draw");
    test.keys("enter");
    let new = test.read(Store::selected);
    assert_eq!(test.name(new), "Draw");
    // Now it has one, and the next one is added at once
    root(&mut test, "choice Add task inside");
    assert_eq!(test.view().nodes().len(), count + 2);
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

/// The form for bookmarks, what can be opened, and links in tasks
fn bookmarks() {
    let mut test = Test::open(&example("bookmarks"));
    test.store(|store, cx| store.expand_all(cx));
    test.picture("tree of bookmarks");
    test.click("node 2");
    test.picture("bookmark");
    test.click("open 2");
    let last = |test: &mut Test| {
        let last = test
            .cx
            .update(|cx| cx.global::<Services>().not_opened.clone());
        last.lock().unwrap().take().unwrap_or_default()
    };
    let opened = last(&mut test);
    assert_eq!(opened, "https://example.com/soup?day=monday&for=2#salt");
    test.fill("field url", "https://example.com@example.net/leek");
    assert_eq!(
        test.text(node(2), "url"),
        "https://example.com@example.net/leek"
    );
    test.picture("bookmark that leads elsewhere");
    assert_eq!(test.text(node(2), "com.example.color"), "red");
    test.click("node 1");
    test.fill("field text", "For the weekend");
    assert_eq!(test.text(node(1), "text"), "For the weekend");
    test.picture("folder of bookmarks");
    let at = test.part_of("node 1", (0.5, 0.5));
    test.click_at(at, MouseButton::Right);
    test.click("choice Add folder inside");
    test.write("Soups");
    test.keys("enter");
    let soups = test.read(Store::selected);
    assert_eq!(test.name(soups), "Soups");
    let view = test.view();
    let kind = view.type_name(view.get(soups).unwrap().type_id);
    assert_eq!(kind, "binc.folder");
    drop(view);
    // One without a name
    let rows = test.rows();
    assert!(
        rows.iter()
            .any(|r| r.contains("https://example.net/bücher")),
        "{rows:?}"
    );

    // These are never opened, and this one only after a question
    for id in [19, 20, 24, 25] {
        test.click(&format!("node {id}"));
        assert!(!test.is_drawn(&format!("open {id}")));
    }
    test.picture("unknown values of a bookmark");
    test.click("node 19");
    test.picture("bookmark of a script");
    test.click("node 21");
    test.click("open 21");
    test.picture("question about an address");
    test.click("answer Cancel");
    assert_eq!(last(&mut test), "");
    test.click("open 21");
    test.click("answer Open");
    assert_eq!(last(&mut test), "mailto:walter@example.com");

    test.click("node 23");
    assert!(!test.is_drawn("open 23"));
    test.picture("bookmark without a scheme");
    test.click("complete address");
    assert_eq!(test.text(node(23), "url"), "https://example.com/soup");
    assert!(test.is_drawn("open 23"));

    // The links of a task
    test.click("node 8");
    test.picture("task with links");
    test.click("open 9");
    assert_eq!(last(&mut test), "https://example.net/cabins?beds=4");
    test.click("add link");
    test.write("Map");
    test.keys("enter");
    let new = test.read(Store::selected);
    assert_eq!(test.name(new), "Map");
    assert_eq!(test.view().get(new).unwrap().parent, Some(node(8)));
    assert!(matches!(
        test.value(new, "added"),
        Some(AttributeValue::Time(_))
    ));
    test.fill("field url", "https://example.org/map");
    assert_eq!(test.text(new, "url"), "https://example.org/map");
    test.click("node 8");
    test.click("remove 10");
    assert!(test.view().get(node(10)).is_none());
    for id in [13, 15] {
        test.click(&format!("node {id}"));
        test.picture(&format!("links of {id}"));
        assert!(test.is_drawn(&format!("open {}", id + 1)));
    }
}

/// A comment is written, answered, changed, resolved and removed
fn comments() {
    let mut test = Test::open(&example("tasks"));
    test.store(|store, cx| store.expand_all(cx));
    test.click("node 6");
    test.click("comment");
    test.write("Do we have all addresses?");
    // A text that isn't sent stays with its node
    test.click("node 7");
    test.picture("comment on another node");
    test.click("node 6");
    test.click("comment");
    test.keys("end");
    test.write(" And stamps?");
    test.click("send comment");
    let all = |test: &mut Test| {
        let view = test.view();
        let comments = view.nodes().comments_on(node(6));
        comments.cloned().collect::<Vec<_>>()
    };
    let first = all(&mut test)[0].clone();
    assert_eq!(first.text, "Do we have all addresses? And stamps?");
    assert_eq!(first.author, "Tom Reed");
    test.click(&format!("Answer {}", first.id));
    test.write("Yes");
    test.picture("answer");
    test.click("send comment");
    let answer = all(&mut test)[1].clone();
    assert_eq!(answer.parent, Some(first.id));
    test.click(&format!("Edit {}", answer.id));
    test.keys("cmd-a");
    test.write("Yes, all of them");
    test.click("send comment");
    assert_eq!(all(&mut test)[1].text, "Yes, all of them");
    test.picture("comments");
    test.click(&format!("Remove {}", answer.id));
    assert!(all(&mut test)[1].is_removed);
    test.click(&format!("Resolve {}", first.id));
    assert!(all(&mut test)[0].is_resolved);
    assert!(!test.is_drawn(&format!("Reopen {}", first.id)));
    test.click("resolved");
    test.click(&format!("Reopen {}", first.id));
    assert!(!all(&mut test)[0].is_resolved);
}

/// Earlier states, and what a transaction has changed
fn history() {
    let path = folder().join("history.binc");
    let mut test = Test::new();
    test.click("start New");
    for name in ["One", "Two", "Three"] {
        test.keys("cmd-enter");
        test.write(name);
        test.keys("enter");
    }
    test.act(app::AddSnapshot);
    test.write("Numbers");
    test.picture("name of a snapshot");
    test.keys("enter");
    test.transact(|tx| tx.remove_node(node(2)));
    test.store(|store, cx| store.save_as(path.clone(), cx));
    test.wait("file", |store| store.busy().is_none());

    test.click("button history");
    let log = test.read(Store::log);
    let at = log
        .iter()
        .position(|e| e.info.message == "Numbers")
        .unwrap();
    assert!(log[at].is_snapshot);
    test.click(&format!("entry {at}"));
    let is_found = |store: &Store| store.earlier().is_some_and(|e| e.past.is_some());
    test.wait("state", is_found);
    test.picture("snapshot");
    assert_eq!(test.rows(), ["Document", "-One", "-Two", "-Three"]);
    // Nothing can be changed there
    test.keys("cmd-enter backspace");
    assert_eq!(test.rows().len(), 4);
    let count = test.read(Store::log).len();
    assert_eq!(count, log.len());
    // What is different now
    test.click(&format!("entry {}", at + 1));
    test.wait("next state", |store| {
        is_found(store) && store.shown().get(node(2)).is_none()
    });
    test.picture("what a transaction changed");
    let past = |store: &Store| {
        let past = store.earlier().unwrap().past.as_ref().unwrap();
        past.differences
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
    };
    assert_eq!(test.read(past), [node(2)]);
    // With the slider to the start
    let at = test.part_of("slider", (0., 0.5));
    test.click_at(at, MouseButton::Left);
    test.wait("first state", |store| {
        is_found(store) && store.rows().len() == 1
    });
    test.click("notice Back to now");
    assert_eq!(test.rows(), ["Document", "-One", "-Three"]);
    assert!(test.read(Store::is_editable));
}

/// Finding, the list of commands, and the question before changes are lost
/// As with GNOME and Wayland, where programs draw the title bar
fn title_bar() {
    let mut test = Test::open(&example("tasks"));
    assert!(!test.is_drawn("window close") && !test.is_drawn("edge Top"));
    let pretend = |test: &mut Test, tiling, layout| {
        test.cx.update(|cx| {
            cx.set_global(Pretended {
                tiling,
                layout,
                controls: Default::default(),
                asked: vec![],
            })
        });
        test.draw();
    };
    let asked = |test: &mut Test| {
        let asked = |cx: &mut App| std::mem::take(&mut cx.global_mut::<Pretended>().asked);
        test.cx.update(asked)
    };
    pretend(&mut test, Tiling::default(), None);
    test.picture("title bar");

    // The bar moves the window, but what is in it doesn't
    let (any, none, left) = (test.any(), Modifiers::default(), MouseButton::Left);
    let free = test.part_of("toolbar", (0.5, 0.5));
    test.click_at(free, left);
    assert_eq!(asked(&mut test), []);
    test.drag("toolbar", "node 14", (0.5, 0.5));
    assert_eq!(asked(&mut test), [Request::Move]);
    test.drag("search", "node 14", (0.5, 0.5));
    test.drag("button undo", "node 14", (0.5, 0.5));
    test.drag("node 1", "toolbar", (0.5, 0.5));
    assert_eq!(asked(&mut test), []);
    test.click_at(free, MouseButton::Right);
    assert_eq!(asked(&mut test), [Request::Menu(free)]);
    for click_count in [1, 2] {
        let down = MouseDownEvent {
            button: left,
            position: free,
            modifiers: none,
            click_count,
            first_mouse: false,
        };
        test.cx.simulate_event(any, down);
        test.cx.simulate_mouse_up(any, free, left, none);
    }
    assert_eq!(asked(&mut test), [Request::Maximize]);

    test.click("window minimize");
    test.click("window maximize");
    assert_eq!(asked(&mut test), [Request::Minimize, Request::Maximize]);
    test.click("edge Left");
    test.click("edge BottomRight");
    let edges = [ResizeEdge::Left, ResizeEdge::BottomRight];
    assert_eq!(asked(&mut test), edges.map(Request::Resize));

    // Inside of the margin and the border
    let before = test.part_of("toolbar", (0., 0.));
    assert_eq!(before, point(px(11.), px(11.)));

    // At the left half of the screen, with the buttons where somebody wants them
    let layout = WindowButtonLayout {
        left: [Some(WindowButton::Close), None, None],
        right: [Some(WindowButton::Maximize), None, None],
    };
    let half = Tiling {
        right: false,
        ..Tiling::tiled()
    };
    pretend(&mut test, half, Some(layout));
    assert!(test.is_drawn("edge Right") && !test.is_drawn("edge Left"));
    assert!(!test.is_drawn("window minimize"));
    test.act(app::SwitchColors);
    test.picture("title bar at the side");
    pretend(&mut test, Tiling::tiled(), None);
    assert!(!test.is_drawn("edge Right"));
    assert_eq!(test.part_of("toolbar", (0., 0.)), point(px(0.), px(0.)));
    test.picture("title bar maximized");

    // Closing asks about changes, as everywhere
    pretend(&mut test, Tiling::default(), None);
    test.transact(|tx| tx.set_name(node(1), "Summer party"));
    test.click("window close");
    test.picture("title bar question");
    test.click("answer Don't save");
    assert!(test.cx.update_window(any, |_, _, _| {}).is_err());
}

fn commands() {
    let mut test = Test::open(&example("tasks"));
    test.keys("cmd-f");
    test.write("ro");
    test.wait("matches", |store| !store.is_searching());
    let found = test.read(|store| store.search.found.clone());
    assert_eq!(found, [node(2), node(4), node(6), node(13)]);
    assert_eq!(test.read(Store::selected), found[0]);
    test.keys("enter");
    assert_eq!(test.read(Store::selected), found[1]);
    test.picture("search");
    test.keys("enter enter enter");
    assert_eq!(test.read(Store::selected), found[0]);
    test.keys("escape");
    assert!(test.read(|store| store.search.found.is_empty()));

    test.keys("cmd-shift-p");
    test.picture("commands");
    test.write("remove no");
    test.keys("enter");
    assert!(test.view().get(found[0]).is_none());
    // The window stays open until somebody has decided
    assert!(test.read(Store::would_lose_changes));
    test.keys("cmd-w");
    test.picture("question");
    test.click("answer Cancel");
    test.keys("cmd-w");
    test.click("answer Save");
    let any = test.any();
    let start = Instant::now();
    while test.cx.update_window(any, |_, _, _| {}).is_ok() {
        assert!(start.elapsed() < LIMIT, "still open");
        test.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(test);
    let mut test = Test::open(&example("tasks"));
    assert!(test.view().get(found[0]).is_none());
}

/// Photos gives HEIC images names that end in `.jpeg`
fn image_files(test: &mut Test, id: NodeId) {
    let own = folder().join("images");
    std::fs::create_dir_all(&own).unwrap();
    let (png, heic) = (own.join("a.png"), own.join("photo.jpeg"));
    let blue = image::RgbImage::from_pixel(64, 48, image::Rgb([0, 0, 255]));
    blue.save(&png).unwrap();
    let mut sips = std::process::Command::new("/usr/bin/sips");
    sips.args(["-s", "format", "heic"]).arg(&png).arg("--out");
    assert!(sips.arg(&heic).output().unwrap().status.success());
    assert_eq!(&std::fs::read(&heic).unwrap()[4..12], b"ftypheic");
    let set = |test: &mut Test, path: &Path| {
        let (name, path) = ("photo".to_string(), path.to_path_buf());
        test.store(|store, cx| set_from_file(store, id, name, path, true, cx));
        test.wait("a message", |store| !store.messages.is_empty());
    };
    set(test, &heic);
    let photo = test.value(id, "photo");
    let Some(AttributeValue::Image(photo)) = photo else {
        panic!("{photo:?}");
    };
    assert_eq!(photo.format_name(), "JPEG");
    test.picture("converted image");
    test.store(|store, _| store.messages.clear());

    // What is no image stays out, and the reason can be copied
    let wrong = own.join("wrong.jpeg");
    std::fs::write(&wrong, "<html>").unwrap();
    set(test, &wrong);
    let message = test.read(|store| store.messages[0].clone());
    assert!(
        message.starts_with("wrong.jpeg can't be used: "),
        "{message}"
    );
    test.click("copy message");
    let copied = test.cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied, Some(message));
    test.picture("message");
    test.store(|store, _| store.messages.clear());
    test.keys("cmd-z");
}

/// Files that are damaged or not from this version, XML, and folders
fn files() {
    let example = example("people");
    // The end of the second transaction is missing
    let doc = Repo::new().open(&example).unwrap();
    doc.transact(|tx| tx.set_name(node(2), "Walter S."))
        .unwrap();
    doc.save().unwrap();
    drop(doc);
    let bytes = std::fs::read(&example).unwrap();
    let own = folder().join("files");
    std::fs::create_dir_all(own.join("inside")).unwrap();
    std::fs::write(own.join("torn.binc"), &bytes[..bytes.len() - 5]).unwrap();
    let mut test = Test::open(&own.join("torn.binc"));
    test.picture("torn");
    assert!(!test.read(|store| store.messages.is_empty()));
    drop(test);
    // An operation that nobody knows
    let mut unknown = bytes.clone();
    // Its id is written upside down, and there are two bytes in it
    unknown.extend([255 - 0x60, 2, 1, 2]);
    std::fs::write(own.join("unknown.binc"), unknown).unwrap();
    let mut test = Test::open(&own.join("unknown.binc"));
    test.picture("unknown");
    assert!(!test.read(Store::is_editable));
    drop(test);
    std::fs::write(own.join("nothing.binc"), "This is not a document").unwrap();
    let mut test = Test::new();
    test.store(|store, cx| store.open(Place::Local(own.join("nothing.binc")), None, cx));
    test.wait("reason", |store| store.failed.is_some());
    test.picture("not a document");

    // XML, which is put into a new document
    let xml = own.join("list.xml");
    std::fs::write(
        &xml,
        r#"<list title="Plants"><plant>Rose</plant><plant/></list>"#,
    )
    .unwrap();
    test.click("start New");
    test.store(|store, cx| store.import(xml, cx));
    test.wait("import", |store| store.busy().is_none());
    test.store(|store, cx| store.expand_all(cx));
    test.picture("xml");
    assert_eq!(test.read(|store| store.rows().len()), 5);
    assert!(test.read(Store::can_undo));

    // The folders at the left
    let mut test = Test::new();
    let browser = test.app.clone();
    let place = Place::Local(own.clone());
    test.cx
        .update(|cx| browser.update(cx, |app, cx| app.show_folder(place, cx)));
    test.wait_for("item inside");
    test.picture("folder");
    test.click("item torn.binc");
    test.wait("document", |store| store.doc().is_some());
    test.click("item inside");
    test.wait_for("folder above");
    test.click("folder above");
    test.wait_for("item torn.binc");
}

fn is_live(store: &Store) -> bool {
    let live = |s: &binc_repo::ServerStatus| matches!(s, binc_repo::ServerStatus::Live);
    match store.location() {
        Location::Server {
            status, pending, ..
        } => live(status) && *pending == 0,
        _ => false,
    }
}

fn server_config(name: &str) -> binc_server::Config {
    let files = folder().join(name);
    std::fs::create_dir_all(&files).unwrap();
    binc_server::Config::new(files, "127.0.0.1:0".parse().unwrap())
}

/// A folder in which somebody else decides who may do what (SP27)
fn rights() {
    let server = binc_server::start(server_config("rights")).unwrap();
    let folder = format!("binc://{}/team", server.address);
    // Nobody has logged in here, so the group is only there because somebody must be able to change the rights
    let group = (Who::Group("group".to_string()), Right::Manage);
    let set = |repo: &Repo, right| {
        let rights = Rights(vec![(Who::Everybody, right), group.clone()]);
        repo.set_rights(&folder, &rights).unwrap();
    };
    let repo = Repo::new();
    set(&repo, Right::Manage);
    let address = format!("{folder}/tasks.binc");
    let doc = repo.open(example("tasks").to_str().unwrap()).unwrap();
    doc.upload(&address).unwrap();

    let mut test = Test::new();
    test.keys("cmd-k");
    test.fill("input Address", &address);
    test.click("accept");
    test.wait("document on the server", |store| {
        is_live(store) && store.is_editable()
    });
    test.store(|store, cx| store.expand_all(cx));
    set(&repo, Right::Read);
    test.wait("the right", |store| !store.is_editable());
    test.picture("only for reading");
    let text = test.read(|store| store.refusal());
    assert_eq!(text, Some("You may only read this document."));
    test.click("node 6");
    let name = test.name(node(6));
    test.keys("backspace");
    test.keys("f2");
    test.write("x");
    test.keys("enter");
    assert_eq!(test.name(node(6)), name);
}

/// Uploading, folders on a server, and two people in one document
fn servers() {
    let mut config = server_config("server");
    let server = binc_server::start(config.clone()).unwrap();
    config.address = server.address;
    let url = format!("binc://{}", server.address);

    let mut test = Test::open(&example("tasks"));
    test.act(app::Upload);
    test.picture("upload");
    test.fill("input Address", &format!("{url}/team/tasks.binc"));
    test.keys("enter");
    test.wait("document on the server", |store| {
        is_live(store) && store.shown().nodes().len() > 1
    });
    test.store(|store, cx| store.expand_all(cx));

    // Somebody else connects, and looks for it
    let mut other = Test::with_user("Lena Fischer");
    other.keys("cmd-k");
    other.picture("connect");
    other.fill("input Address", &url);
    other.click("accept");
    other.wait_for("item team");
    other.picture("folder of a server");
    other.click("item team");
    other.wait_for("item tasks.binc");
    other.click("item tasks.binc");
    other.wait("document", is_live);
    other.store(|store, cx| store.expand_all(cx));
    other.click("node 7");
    test.wait("the other one", |store| {
        store.people().iter().any(|p| p.nodes == [node(7)])
    });
    test.picture("somebody else");
    assert_eq!(
        test.read(|store| store.people()[0].name.clone()),
        "Lena Fischer"
    );

    // Both see all changes. New nodes get other ids when the server confirms them.
    test.click("node 6");
    test.keys("cmd-enter");
    test.write("Buy stamps");
    test.wait("the confirmation", is_live);
    test.write(" and glue");
    test.keys("enter");
    test.wait("the confirmation", is_live);
    let now = test.read(Store::selected);
    assert!(now.index() < 1 << 31, "{now} is only known here");
    assert_eq!(test.name(now), "Buy stamps and glue");
    other.wait("the new one", |store| {
        store
            .shown()
            .get(now)
            .is_some_and(|n| n.get_name() == Some("Buy stamps and glue"))
    });
    other.click(&format!("node {now}"));
    other.fill("field due", "2027-02-10");
    other.keys("enter");
    other.wait("the confirmation", is_live);
    test.wait("the due date", |store| {
        let nodes = store.shown().nodes();
        nodes
            .attribute_names
            .get_index("due")
            .is_some_and(|due| nodes.get(now).unwrap().get_attribute(due).is_some())
    });
    test.picture("changed by somebody else");
    // The selected node disappears
    other.click("node 7");
    test.click("node 7");
    other.keys("backspace");
    test.wait("the end of the node", |store| {
        store.shown().get(node(7)).is_none()
    });
    assert!(test.read(|store| store.shown().get(store.selected()).is_some()));

    // The server is away for a while
    drop(server);
    test.wait("the end of the connection", |store| {
        store
            .status()
            .is_some_and(|s| s.text.starts_with("No program answers at 127.0.0.1."))
    });
    test.click("node 8");
    test.fill("field name", "Hire two bands");
    test.picture("offline");
    test.click("copy message");
    let copied = test.cx.read_from_clipboard().and_then(|item| item.text());
    assert!(copied.unwrap().contains("Connection refused"));
    other.keys("cmd-k");
    other.fill("input Address", &url);
    other.click("accept");
    other.wait_for("problem");
    other.picture("no server");
    assert!(!test.read(Store::would_lose_changes));
    let server = binc_server::start(config).unwrap();
    test.click("notice Try again");
    test.wait("the server", is_live);
    other.store(|store, cx| store.retry(cx));
    other.wait("the change", |store| {
        store.shown().get(node(8)).and_then(|n| n.get_name()) == Some("Hire two bands")
    });
    test.store(|store, cx| store.undo(cx));
    assert_eq!(test.name(node(8)), "Hire a band");
    assert_eq!(test.read(|store| store.messages.clone()), [""; 0]);
    // It is in the list now
    test.act(app::ShowPlaces);
    test.act(app::ShowPlaces);
    drop(server);
}

/// Documents on a server are renamed, deleted and put back, here and by others (SP18)
fn moving() {
    let server = binc_server::start(server_config("moving")).unwrap();
    let url = |path: &str| format!("binc://{}/{path}", server.address);
    let others = Repo::new();
    let doc = others.open(example("tasks")).unwrap();
    doc.upload(&url("team/tasks.binc")).unwrap();
    // A folder with only one is shown as that one
    doc.upload(&url("team/other/more.binc")).unwrap();
    doc.upload(&url("team/other/most.binc")).unwrap();
    let is_at = |store: &Store, path: &str| {
        store.place() == Some(Place::Server(url(path))) && is_live(store)
    };

    let mut test = Test::with_user("Moving");
    test.open_place(Place::Server(url("team/tasks.binc")));
    let app = test.app.clone();
    let show = |test: &mut Test, path: &str| {
        let place = Place::parse(&url(path)).unwrap();
        let show = |cx: &mut App| app.update(cx, |app, cx| app.show_folder(place, cx));
        test.cx.update(show);
    };
    show(&mut test, "team");
    test.wait_for("item tasks.binc");
    test.right_click("item tasks.binc");
    test.picture("menu of a document");
    test.click("choice Rename or move…");
    test.picture("rename");
    test.fill("input Path", "/../x");
    test.keys("enter");
    assert!(test.is_drawn("input Path"));
    test.fill("input Path", "plans.binc");
    test.keys("enter");
    test.wait("the new name", |store| is_at(store, "team/plans.binc"));
    test.wait_for("item plans.binc");
    assert_eq!(test.read(Store::title), "plans.binc");

    // Somebody else moves the folder, which is open at the side as well
    let (old, new) = (url("team"), url("group"));
    others.move_to(&old, None, &new).unwrap();
    test.wait("the new folder", |store| is_at(store, "group/plans.binc"));
    test.wait_for("item plans.binc");
    let recent = test.read(|store| store.services.recent.clone());
    let start = Instant::now();
    while recent.load().first() != Some(&Place::Server(url("group/plans.binc"))) {
        assert!(start.elapsed() < LIMIT, "{:?}", recent.load());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !recent
            .load()
            .contains(&Place::Server(url("team/plans.binc")))
    );

    // Into the trash, where it can still be changed
    test.act(app::DeleteDocument);
    test.picture("delete");
    test.keys("enter");
    test.wait("the trash", |store| store.is_in_trash() && is_live(store));
    test.picture("in the trash");
    test.transact(|tx| tx.set_name(node(1), "Changed in the trash"));
    test.wait("the confirmation", is_live);
    test.act(app::ShowTrash);
    test.wait_for("item group/plans.binc");
    test.picture("trash");
    test.click("notice Put it back");
    test.keys("enter");
    test.wait("the old place", |store| is_at(store, "group/plans.binc"));

    // A folder, from the side, and back from the trash
    show(&mut test, "group");
    test.wait_for("item other");
    test.right_click("item other");
    test.click("choice Put into the trash…");
    test.keys("enter");
    test.click("button trash");
    test.wait_for("item group/other");
    test.click("item group/other");
    test.wait_for("item more.binc");
    // First to the folder in which it was
    test.click("folder above");
    test.wait_for("item other");
    test.click("folder above");
    test.wait_for("item group/other");
    test.right_click("item group/other");
    test.click("choice Put back…");
    test.keys("enter");
    let start = Instant::now();
    while others.list(&url("group/other")).is_err() {
        assert!(start.elapsed() < LIMIT);
        test.draw();
    }

    // Gone for good, but it is still here
    let gone = |test: &mut Test| {
        others.delete(&url("group/plans.binc"), None).unwrap();
        test.wait("the trash", Store::is_in_trash);
        show(test, ".trash");
        test.wait_for("item group/plans.binc");
        test.click("button trash");
        test.keys("enter");
        test.wait("the end", Store::is_gone);
    };
    gone(&mut test);
    test.picture("gone");
    test.click("notice Put it back");
    test.keys("enter");
    test.wait("the old place", |store| is_at(store, "group/plans.binc"));
    assert_eq!(test.name(node(1)), "Changed in the trash");
    gone(&mut test);
    test.click("notice Discard it");
    test.wait("nothing", |store| store.doc().is_none());
    assert_eq!(test.read(|store| store.messages.clone()), [""; 0]);
}

/// Logging in with the page of a provider, before opening and before uploading
fn login() {
    let mut config = server_config("private");
    let doc = Repo::new().create();
    doc.transact(|tx| tx.set_name(ROOT, "Secret")).unwrap();
    doc.save_as(config.directory.join("a.binc")).unwrap();
    drop(doc);
    let provider = fake_provider::Provider::start("127.0.0.1:0".parse().unwrap()).unwrap();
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
    let url = format!("binc://{}", server.address);
    // What the user does in the browser
    let log_in = |test: &mut Test| {
        test.wait("the page", |store| {
            store.login().is_some_and(|l| l.page.is_some())
        });
        test.picture("logging in");
        let page = test.read(|store| store.login().unwrap().page.clone().unwrap());
        let page = format!("{page}&login=alice");
        let browser = std::thread::spawn(move || reqwest::blocking::get(page).unwrap().text());
        test.wait("the end of the login", |store| store.login().is_none());
        assert!(browser.join().unwrap().unwrap().contains("close this page"));
    };

    let mut test = Test::with_user("somebody");
    test.store(|store, cx| store.open(Place::Server(format!("{url}/a.binc")), None, cx));
    test.wait("the question", |store| {
        store
            .status()
            .is_some_and(|s| matches!(s.server, binc_repo::ServerStatus::LoginNeeded(_)))
    });
    test.picture("login needed");
    test.click("notice Log in");
    log_in(&mut test);
    test.wait("the document", |store| {
        store.shown().get(ROOT).unwrap().get_name() == Some("Secret")
    });
    assert_eq!(test.read(Store::login_name), Some("alice".to_string()));
    test.picture("logged in");
    test.act(app::LogOut);
    test.wait("the question", |store| {
        store
            .status()
            .is_some_and(|s| matches!(s.server, binc_repo::ServerStatus::LoginNeeded(_)))
    });
    drop(test);

    // An upload goes on after the login
    let mut test = Test::with_user("somebody else");
    test.click("start New");
    test.keys("cmd-enter");
    test.write("Mine");
    test.keys("enter");
    test.store(|store, cx| store.upload(format!("{url}/b.binc"), cx));
    log_in(&mut test);
    test.wait("the document", |store| {
        is_live(store) && store.shown().nodes().len() == 2
    });

    // The folder asks as well
    let mut test = Test::with_user("a third one");
    let app = test.app.clone();
    let place = Place::Server(url);
    test.cx
        .update(|cx| app.update(cx, |app, cx| app.show_folder(place, cx)));
    test.wait_for("log in there");
    test.picture("folder needs a login");
    test.click("log in there");
    log_in(&mut test);
    test.wait_for("item a.binc");
}

/// Passes everything on to a server, until it is told not to
struct Proxy {
    address: SocketAddr,
    /// Nothing comes back from the server
    is_mute: AtomicBool,
    /// Nobody can connect, and the connections end
    is_down: AtomicBool,
}

impl Proxy {
    fn start(server: SocketAddr) -> Arc<Proxy> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = Arc::new(Proxy {
            address: listener.local_addr().unwrap(),
            is_mute: AtomicBool::new(false),
            is_down: AtomicBool::new(false),
        });
        let result = proxy.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                if proxy.is_down.load(Ordering::Relaxed) {
                    continue;
                }
                let server = TcpStream::connect(server).unwrap();
                let back = (server.try_clone().unwrap(), client.try_clone().unwrap());
                let (there, here) = (proxy.clone(), proxy.clone());
                std::thread::spawn(move || there.pass_on(client, server, false));
                std::thread::spawn(move || here.pass_on(back.0, back.1, true));
            }
        });
        result
    }

    fn pass_on(&self, mut from: TcpStream, mut to: TcpStream, is_answer: bool) {
        let limit = Some(Duration::from_millis(10));
        from.set_read_timeout(limit).unwrap();
        let mut buffer = [0; 4096];
        while !self.is_down.load(Ordering::Relaxed) {
            let count = match from.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    continue;
                }
                Err(_) => break,
            };
            let is_lost = is_answer && self.is_mute.load(Ordering::Relaxed);
            if !is_lost && to.write_all(&buffer[..count]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
        let _ = from.shutdown(Shutdown::Both);
    }
}

/// The server has stored a change, but its answer got lost, and then it has removed the history. Only the user can tell
/// whether the change is there.
fn unclear() {
    let mut config = server_config("unclear");
    config.tcp_address = Some("127.0.0.1:0".parse().unwrap());
    config.keep_history = Some(Duration::from_millis(1000));
    config.compaction_interval = Duration::from_millis(100);
    let file = config.directory.join("a.binc");
    let server = binc_server::start(config).unwrap();
    let stored = || Document::read(&mut std::fs::File::open(&file).unwrap()).unwrap();
    let direct = format!("binc://{}/a.binc", server.address);
    let doc = Repo::new().create();
    doc.transact(|tx| tx.set_name(ROOT, "Shared")).unwrap();
    doc.upload(&direct).unwrap();

    for (answer, expected) in [("Send again", 2), ("Discard", 3)] {
        let proxy = Proxy::start(server.tcp_address.unwrap());
        let mut test = Test::with_user(answer);
        let url = format!("binc+tcp://{}/a.binc", proxy.address);
        test.store(|store, cx| store.open(Place::Server(url), None, cx));
        test.wait("the document", is_live);
        let before = stored().nodes.len();
        proxy.is_mute.store(true, Ordering::Relaxed);
        test.transact(|tx| tx.add_node("", ROOT));
        test.wait("the stored change", |_| stored().nodes.len() > before);
        proxy.is_down.store(true, Ordering::Relaxed);
        test.wait("the end of the connection", |store| {
            store
                .status()
                .is_some_and(|s| matches!(s.server, binc_repo::ServerStatus::Offline(_)))
        });
        let other = Repo::new().open(&direct).unwrap();
        test.wait("the end of the history", |_| {
            let document = stored();
            document.journal.beginning() == document.num_operations()
        });
        proxy.is_mute.store(false, Ordering::Relaxed);
        proxy.is_down.store(false, Ordering::Relaxed);
        test.store(|store, cx| store.retry(cx));
        test.wait("the question", |store| store.unclear() == 1);
        test.picture("unclear");
        test.click(&format!("notice {answer}"));
        test.wait("the answer", |store| store.unclear() == 0 && is_live(store));
        assert_eq!(test.view().nodes().len(), expected + 1, "{answer}");
        drop(other);
    }
}

/// How long the window is busy with a large document. Only runs if it is asked for, with `cargo test --release`.
fn speed() {
    let count = std::env::var("EXPLORER_NODES").map_or(200_000, |n| n.parse().unwrap());
    let path = folder().join("large.binc");
    let doc = Repo::new().create();
    doc.transact(|tx| {
        for i in 0..count / 1000 {
            let group = tx.add_node("group", ROOT)?;
            tx.set_name(group, &format!("Group {i}"))?;
            for j in 1..1000 {
                let id = tx.add_node(if j % 2 == 0 { "binc.task" } else { "item" }, group)?;
                tx.set_name(id, &format!("Thing {i} {j}"))?;
                tx.set_attribute(id, "count", j as u32)?;
            }
        }
        Ok(())
    })
    .unwrap();
    doc.save_as(&path).unwrap();
    drop(doc);
    println!("{count} nodes, {} MB", path.metadata().unwrap().len() >> 20);

    fn timed<R>(what: &str, act: impl FnOnce() -> R) -> R {
        let start = Instant::now();
        let result = act();
        println!(
            "{what:<34} {:>8.1} ms",
            start.elapsed().as_secs_f64() * 1000.
        );
        result
    }
    let mut test = timed("open (another thread)", || Test::open(&path));
    // `draw` draws twice, so the numbers are higher than for a single frame
    timed("draw", || test.draw());
    test.keys("down");
    timed("expand one", || test.keys("right"));
    timed("select the next", || test.keys("down"));
    timed("expand all", || {
        test.store(|store, cx| store.expand_all(cx))
    });
    timed("select the next, all expanded", || test.keys("down"));
    timed("select the last", || test.keys("cmd-down"));
    let last = test.read(Store::selected);
    // The name at the top right. Elements have no marks in a release.
    test.click_at(point(px(1000.), px(63.)), MouseButton::Left);
    test.keys("end");
    timed("type a letter", || test.write("a"));
    timed("type another letter", || test.write("b"));
    timed("undo (another thread)", || test.keys("cmd-z cmd-z"));
    test.wait("undo", |store| store.busy().is_none());
    assert!(
        !test.name(last).ends_with('a'),
        "one letter replaces the other"
    );
    test.act(app::GoToTree);
    timed("add a node", || test.keys("cmd-enter"));
    test.keys("escape");
    timed("remove a node", || test.keys("backspace"));
    timed("save (another thread)", || {
        test.keys("cmd-s");
        test.wait("save", |store| store.busy().is_none());
    });
    timed("start to find", || {
        test.store(|store, cx| store.search("thing 7 77", cx))
    });
    timed("find (another thread)", || {
        test.wait("matches", |store| !store.is_searching())
    });
    timed("open the history", || test.act(app::ShowHistory));
    timed("show an earlier state", || {
        test.store(|store, cx| {
            store.show_revision(store.log()[0].range.clone().unwrap().end, false, cx)
        });
        test.wait("state", |store| {
            store.earlier().is_some_and(|e| e.past.is_some())
        });
        test.draw();
    });
    assert!(last.index() > 0);

    // A table that is larger than the memory, in the place of the tree
    let mut test = Test::new();
    test.store(|store, cx| store.create(cx));
    let id = test.transact(|tx| {
        let id = tx.add_node("measurement", ROOT)?;
        let size = [1_000_000_000_000, 300];
        let large = binc::array::Array::zeros(binc::array::ElementType::F32, &size)?;
        tx.set_attribute(id, "large", large)?;
        Ok(id)
    });
    test.store(|store, cx| store.select(id, cx));
    let app = test.app.clone();
    test.cx
        .update_window(test.any(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.inspector().clone().update(cx, |inspector, cx| {
                    let table = inspector.table(id, "large", cx);
                    table.update(cx, |table, cx| table.enlarge(true, window, cx));
                });
            });
        })
        .unwrap();
    test.draw();
    timed("draw a large table", || test.draw());
    timed("go to its last row", || test.keys("cmd-down"));
    timed("set an element", || {
        test.write("7");
        test.keys("enter");
    });
}

fn main() {
    let all: [(&str, fn()); 22] = [
        ("typing", typing),
        ("values", values),
        ("tables", tables),
        ("mouse", mouse),
        ("tasks", tasks),
        ("events", events),
        ("rules", rules),
        ("calendar", calendar),
        ("adding", adding),
        ("people", people),
        ("bookmarks", bookmarks),
        ("comments", comments),
        ("history", history),
        ("commands", commands),
        ("title_bar", title_bar),
        ("files", files),
        ("servers", servers),
        ("rights", rights),
        ("moving", moving),
        ("login", login),
        ("unclear", unclear),
        ("speed", speed),
    ];
    let wanted: Vec<_> = std::env::args().skip(1).collect();
    std::fs::create_dir_all(folder()).unwrap();
    for (name, test) in all {
        // This one is for measuring
        if wanted.is_empty() && name != "speed" || wanted.iter().any(|w| w == name) {
            test();
            println!("{name}: ok");
        }
    }
    std::fs::remove_dir_all(folder()).unwrap();
}
