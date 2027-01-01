//! Saving variables of a program, which `docs/saving-variables.md` describes for all languages
#![cfg(not(target_arch = "wasm32"))]

use binc::array::{Array, ElementType};
use binc::document::Document;
use binc::error::Error;
use binc::new_node::NewNode;
use binc::node_id::ROOT;
use binc::node_ref::NodeRef;
use binc::save::{AsDebug, DOCUMENT_TYPE, MOST_NODES, Save, Slot};
use binc::source::Reference;
use binc::time::Time;
use binc::{impl_save, save};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

/// A folder that is removed afterwards
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        let path = std::env::temp_dir().join(format!("binc-save-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Folder(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("debug.binc")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read(path: &Path) -> Document {
    let document = Document::read(&mut File::open(path).unwrap()).unwrap();
    let root = document.nodes.node(ROOT).unwrap();
    assert_eq!(root.get("binc.type"), Some(DOCUMENT_TYPE));
    document
}

fn entries(document: &Document) -> Vec<NodeRef<'_>> {
    let root = document.nodes.node(ROOT).unwrap();
    root.children().collect()
}

fn names_and_types<'a>(node: NodeRef<'a>, document: &'a Document) -> Vec<(&'a str, String)> {
    let kind = |n: NodeRef| document.nodes.type_name(n.node().get_type());
    node.children().map(|n| (n.name(), kind(n))).collect()
}

fn array<T: binc::array::Element>(node: NodeRef, name: &str) -> (Vec<usize>, Vec<T>) {
    let array: &Array = node.get(name).unwrap();
    (array.size().to_vec(), array.elements().unwrap())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Color {
    Red,
    Mixed(u8),
}

struct Point {
    x: f64,
    y: f64,
    r#type: Color,
}

struct Meters(f32);

struct Borrowed<'a> {
    text: &'a str,
}

struct Pair<T> {
    first: T,
    second: T,
}

impl_save!(Color);
impl_save!(Point { x, y, r#type });
impl_save!(Meters { 0 });
impl_save!(Borrowed<'_> { text });

impl<T: Save> Save for Pair<T> {
    fn save(&self, to: Slot<'_>) {
        to.parts("Pair", |parts| {
            parts.add("first", &self.first);
            parts.add("second", &self.second);
        });
    }
}

fn point() -> Point {
    let (x, y) = (1.0, 2.5);
    let r#type = Color::Mixed(3);
    Point { x, y, r#type }
}

#[test]
fn simple_values() {
    let folder = Folder::new();
    let (step, large, huge) = (1, 1u128 << 63, u128::MAX);
    let (text, data, id) = ("ä".to_string(), vec![1u8, 2], Uuid::new_v4());
    let (day, precise) = (
        Time::day(2027, 1, 1).unwrap(),
        Duration::from_nanos(1_500_001),
    );
    let (color, letter, small) = (Color::Red, 'x', -3i8);
    let r#type = Meters(0.5);
    save!(
        folder.file(),
        step,
        large,
        huge,
        text,
        &text[..1 + 1],
        data,
        id,
        day,
        precise,
        duration = Duration::from_millis(1500),
        now = SystemTime::now(),
        color,
        letter,
        small,
        r#type.0,
        rate = 0.1,
        yes = true,
        other = AsDebug(Some(1..2)),
        folder.0,
    )
    .unwrap();
    let line = line!() - 2;

    let document = read(&folder.file());
    let entry = entries(&document)[0];
    assert!(entry.has_type("saved"));
    assert_eq!(entry.name(), "save.rs");
    let place: &str = entry.get("saved.place").unwrap();
    let start = place.strip_prefix("save.rs:").unwrap();
    assert!((line - 25..line).contains(&start.parse().unwrap()));
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let now = now.unwrap().as_millis() as i64;
    for name in ["saved.time", "now"] {
        let time: Time = entry.get(name).unwrap();
        assert!((now - 10_000..=now).contains(&time.value()));
    }
    let info = &document.journal.operations()[0].to_string();
    assert!(info.contains("ransaction"), "{info}");

    assert_eq!(entry.get::<i32>("step"), Some(1));
    assert_eq!(entry.get::<u64>("large"), Some(1 << 63));
    assert_eq!(entry.get("huge"), Some(u128::MAX.to_string().as_str()));
    assert_eq!(entry.get("text"), Some("ä"));
    assert_eq!(entry.get("&text[..1 + 1]"), Some("ä"));
    assert_eq!(entry.get("data"), Some(&[1u8, 2][..]));
    assert_eq!(entry.get("id"), Some(id));
    assert_eq!(entry.get("day"), Some(day));
    assert_eq!(entry.get("precise"), Some("1.500001ms"));
    assert_eq!(entry.get("duration"), Some(Time::length(1500)));
    assert_eq!(entry.get("color"), Some("Red"));
    assert_eq!(entry.get("letter"), Some("x"));
    assert_eq!(entry.get::<i8>("small"), Some(-3));
    assert_eq!(entry.get("type.0"), Some(0.5f32));
    assert_eq!(entry.get("rate"), Some(0.1));
    assert_eq!(entry.get("yes"), Some(true));
    assert_eq!(entry.get("other"), Some("Some(1..2)"));
    assert_eq!(entry.get("folder.0"), folder.0.to_str());
    assert_eq!(entry.children().count(), 0);
}

#[test]
fn numbers_are_arrays() {
    let folder = Folder::new();
    let list = [1i32, -2];
    let table = vec![[[1.5f32, 2.0], [3.0, 4.0]]; 3];
    let rows = vec![vec![1u16, 2, 3], vec![4, 5, 6]];
    let pixels = [[1u8, 2, 3], [4, 5, 6]];
    let empty: Vec<f64> = vec![];
    let slice = &rows[1][1..];
    let flags = [true, false];
    let mut queue = VecDeque::from([2usize, 3]);
    queue.push_front(1);
    let ragged = vec![vec![1i64], vec![2, 3]];
    let large: Vec<f64> = (0..1_000_000).map(f64::from).collect();
    let deep = [[[[[[[[[1i8]]]]]]]]];
    let none: [[i16; 0]; 2] = [[], []];
    #[rustfmt::skip]
    save!(folder.file(), list, table, rows, pixels, empty, slice, flags, queue, ragged, large, deep, none).unwrap();

    let document = read(&folder.file());
    let entry = entries(&document)[0];
    assert_eq!(array(entry, "list"), (vec![2], vec![1i32, -2]));
    let (size, elements) = array::<f32>(entry, "table");
    assert_eq!(
        (size, &elements[..5]),
        (vec![3, 2, 2], &[1.5, 2., 3., 4., 1.5][..])
    );
    assert_eq!(
        array(entry, "rows"),
        (vec![2, 3], vec![1u16, 2, 3, 4, 5, 6])
    );
    assert_eq!(
        array(entry, "pixels"),
        (vec![2, 3], vec![1u8, 2, 3, 4, 5, 6])
    );
    assert_eq!(array::<f64>(entry, "empty"), (vec![0], vec![]));
    assert_eq!(array(entry, "slice"), (vec![2], vec![5u16, 6]));
    assert_eq!(array(entry, "flags"), (vec![2], vec![true, false]));
    assert_eq!(array(entry, "queue"), (vec![3], vec![1u64, 2, 3]));
    assert_eq!(array(entry, "large"), (vec![1_000_000], large));
    assert_eq!(array::<i16>(entry, "none"), (vec![2, 0], vec![]));
    let parts: Vec<_> = entry.children().collect();
    assert_eq!(
        names_and_types(entry, &document)[0],
        ("ragged", "Vec".into())
    );
    let sizes = parts[0].children().map(|n| array::<i64>(n, "value").0);
    assert!(sizes.eq([[1], [2]]));
    // An array has at most 8 dimensions
    let inner: &Array = parts[1].children().next().unwrap().get("value").unwrap();
    assert_eq!(
        (inner.element(), inner.size()),
        (ElementType::I8, &[1; 8][..])
    );
}

#[test]
fn what_has_parts() {
    let folder = Folder::new();
    let texts = vec!["a", "b"];
    let points = [point(), point()];
    let nothing: Option<Point> = None;
    let some = Some(5u8);
    let pair = (1, vec![Some("x"), None]);
    let generic = Pair {
        first: 1,
        second: 2,
    };
    let text = "short".to_string();
    let borrowed = Borrowed { text: &text };
    let options = HashMap::from([("rate", 0.5), ("decay", 0.1), ("alpha", 1.0)]);
    let many: HashMap<u32, u32> = (0..200).map(|n| (n, n * n)).collect();
    let keys = BTreeMap::from([((1, 2), Meters(1.0))]);
    let unnamed = BTreeMap::from([("".to_string(), 1)]);
    let shared = Arc::new(Mutex::new(Box::new([1.0f32])));
    #[rustfmt::skip]
    save!(folder.file(), texts, points, nothing, some, pair, generic, borrowed, options, many, keys, unnamed, shared).unwrap();

    let document = read(&folder.file());
    let entry = entries(&document)[0];
    let found = names_and_types(entry, &document);
    let found: Vec<_> = found.iter().map(|(n, t)| (*n, t.as_str())).collect();
    assert_eq!(
        found,
        [
            ("texts", "Vec"),
            ("points", "array"),
            ("nothing", "None"),
            ("pair", "tuple"),
            ("generic", "Pair"),
            ("borrowed", "Borrowed"),
            ("options", "HashMap"),
            ("many", "HashMap"),
            ("keys", "BTreeMap"),
            ("unnamed", "BTreeMap"),
        ]
    );
    let parts: Vec<_> = entry.children().collect();
    let values = |n: NodeRef<'_>| -> Vec<String> {
        let value = |n: NodeRef| n.get::<&str>("value").unwrap_or_default().to_string();
        n.children().map(value).collect()
    };
    assert_eq!(values(parts[0]), ["a", "b"]);
    let point = parts[1].children().nth(1).unwrap();
    assert!(point.has_type("Point"));
    assert_eq!((point.get("x"), point.get("y")), (Some(1.0), Some(2.5)));
    assert_eq!(point.get("type"), Some("Mixed(3)"));
    assert_eq!(entry.get("some"), Some(5u8));
    assert_eq!(parts[3].get("0"), Some(1));
    assert_eq!(values(parts[3].children().next().unwrap()), ["x", ""]);
    assert_eq!(parts[4].get("second"), Some(2));
    assert_eq!(parts[5].get("text"), Some("short"));
    // In the same order each time
    let options = parts[6].node().attributes.iter();
    let options = options.map(|a| document.nodes.attribute_name(a.key));
    assert!(options.eq(["alpha", "decay", "rate"]));
    let many: Vec<_> = parts[7].children().collect();
    assert_eq!(many.len(), 200);
    let third = many[2];
    assert_eq!((third.name(), third.get("value")), ("2", Some(4)));
    assert_eq!(parts[8].children().next().unwrap().name(), "(1, 2)");
    assert!(parts[9].children().next().unwrap().has_type("item"));
    assert_eq!(array(entry, "shared"), (vec![1], vec![1.0f32]));
}

struct Node {
    next: RefCell<Option<Rc<Node>>>,
}

impl_save!(Node { next });

struct Broken;

impl std::fmt::Debug for Broken {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Err(std::fmt::Error)
    }
}

#[test]
fn shared_things_and_too_much() {
    let folder = Folder::new();
    let first = Rc::new(Node {
        next: RefCell::new(None),
    });
    let next = RefCell::new(Some(first.clone()));
    *first.next.borrow_mut() = Some(Rc::new(Node { next }));
    let same = first.clone();
    save!(folder.file(), first, same).unwrap();
    let borrowed = first.next.borrow_mut();
    save!(folder.file(), first).unwrap();
    drop(borrowed);
    // So that it doesn't stay in memory
    first.next.take();

    let mut long = None;
    for _ in 0..50 {
        let next = RefCell::new(long);
        long = Some(Rc::new(Node { next }));
    }
    let many = vec!["x"; 2 * MOST_NODES];
    let (after, number) = (Some("x").map(|x| (x, 1)), 5);
    let text = AsDebug("ä".repeat(20_000));
    save!(
        folder.file(),
        long,
        many,
        after,
        number,
        text,
        broken = AsDebug(Broken)
    )
    .unwrap();

    let document = read(&folder.file());
    let entries = entries(&document);
    let parts: Vec<_> = entries[0].children().collect();
    let next = parts[0].children().next().unwrap();
    let again = next.children().next().unwrap();
    for (node, name) in [(again, "next"), (parts[1], "same")] {
        assert!(node.has_type("Node") && node.name() == name);
        assert_eq!(node.get("same"), Some(Reference::here(parts[0].id())));
    }
    let locked = entries[1].children().next().unwrap();
    assert_eq!(locked.get("next"), Some("<locked>"));

    let parts: Vec<_> = entries[2].children().collect();
    let depth = parts[0].walk().count();
    assert!((20..25).contains(&depth));
    assert!(parts[0].walk().last().unwrap().has_type("more"));
    let count = parts[1].children().count();
    assert!((MOST_NODES - 30..MOST_NODES + 2).contains(&count));
    assert!(parts[1].children().last().unwrap().has_type("more"));
    assert!(parts[2].has_type("more") && parts[2].name() == "after");
    assert_eq!(entries[2].get("number"), Some(5));
    assert_eq!(entries[2].get("broken"), Some("<Debug failed>"));
    let text: &str = entries[2].get("text").unwrap();
    assert!(text.len() < 10_010 && text.ends_with('…'));
}

/// References and formats only mean something in the document that they come from
#[test]
fn values_of_other_documents() {
    let folder = Folder::new();
    let reference = Reference::to(3, binc::node_id::NodeId::new(70), "Ann");
    let text = binc::text::Text::from("abc");
    let value = binc::attributes::AttributeValue::U24([0, 0, 7]);
    save!(folder.file(), reference, text, value).unwrap();
    let document = read(&folder.file());
    let entry = entries(&document)[0];
    assert!(entry.get::<&str>("reference").unwrap().contains("Ann"));
    assert_eq!(
        entry.get::<&binc::text::Text>("text").unwrap().to_string(),
        "abc"
    );
    assert_eq!(entry.get::<u32>("value"), Some(7));
}

fn names(path: &Path) -> Vec<String> {
    let document = read(path);
    entries(&document)
        .iter()
        .map(|e| e.name().to_string())
        .collect()
}

/// Every test has other files, so the first call for a file is as in a program that has just started
fn add_to_document(path: &Path, edit: impl FnOnce(&mut Document)) {
    let mut document = match path.exists() {
        true => Document::read(&mut File::open(path).unwrap()).unwrap(),
        false => Document::default(),
    };
    edit(&mut document);
    let mut bytes = vec![];
    document.write(&mut bytes).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn adds_to_the_file() {
    let folder = Folder::new();
    let first = folder.file();
    let point = point();
    save!(&first, "first"; point, step = 1).unwrap();
    // In another file, for which nothing is known yet
    let path = folder.0.join("moved.binc");
    fs::rename(&first, &path).unwrap();
    let label = String::from("second");
    save!(&path, label; point, step = 2, new = "x").unwrap();
    save!(&path, format!("{} times", 3); step = 3).unwrap();
    save!(path.as_path(), "nothing";).unwrap();
    save!(&path).unwrap();
    assert_eq!(
        names(&path),
        ["first", "second", "3 times", "nothing", "save.rs"]
    );
    let document = read(&path);
    // binc.type, saved.time, saved.place, x, y, type, step and new
    assert_eq!(document.nodes.attribute_names.len(), 8);
    assert_eq!(document.nodes.type_names.len(), 2);
    assert_eq!(document.journal.transactions().count(), 5);

    // Somebody has changed it, by adding something, and by writing it again
    add_to_document(&path, |document| {
        let first = entries(document)[0].id();
        document.transact(|tx| tx.remove_node(first)).unwrap();
    });
    save!(&path, "after an edit"; step = 4).unwrap();
    assert_eq!(
        names(&path),
        ["second", "3 times", "nothing", "save.rs", "after an edit"]
    );

    fs::remove_file(&path).unwrap();
    save!(&path, "new"; step = 5).unwrap();
    assert_eq!(names(&path), ["new"]);
}

#[test]
fn an_interrupted_program() {
    let folder = Folder::new();
    let path = folder.file();
    save!(&path, "a"; step = 1).unwrap();
    let length = fs::metadata(&path).unwrap().len();
    save!(&path, "b"; text = "x".repeat(1000)).unwrap();
    let all = fs::read(&path).unwrap();
    for (number, end) in [all.len() - 3, length as usize + 1].into_iter().enumerate() {
        // Once in the same file, and once in one for which nothing is known
        for path in [path.clone(), folder.0.join(format!("{number}.binc"))] {
            fs::write(&path, &all[..end]).unwrap();
            save!(&path, "c"; step = 3).unwrap();
            assert_eq!(names(&path), ["a", "c"]);
        }
    }
    for end in [0, 5, length as usize - 3] {
        let path = folder.0.join(format!("start {end}.binc"));
        fs::write(&path, &all[..end]).unwrap();
        save!(&path, "c"; step = 3).unwrap();
        assert_eq!(names(&path), ["c"]);
    }
}

#[test]
fn never_changes_other_files() {
    let folder = Folder::new();
    let check = |path: &Path| {
        let before = fs::read(path).unwrap();
        let result = save!(path, step = 1);
        assert_eq!(fs::read(path).unwrap(), before);
        result.unwrap_err()
    };
    let path = folder.file();
    add_to_document(&path, |document| {
        let note = document.transact(|tx| tx.add(ROOT, NewNode::new("note").set("title", "x")));
        note.unwrap();
    });
    assert!(check(&path).to_string().contains("another kind"));
    // Also if it is incomplete
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(check(&path).to_string().contains("another kind"));
    fs::write(&path, &bytes[..8]).unwrap();
    assert!(check(&path).to_string().contains("another kind"));
    fs::write(&path, "something else").unwrap();
    assert!(matches!(check(&path), Error::NotBinc));
    assert!(matches!(
        save!(folder.0.join("none/a.binc"), step = 1),
        Err(Error::Io(_))
    ));
}

#[test]
fn a_file_that_is_open_elsewhere() {
    let folder = Folder::new();
    let path = folder.file();
    save!(&path, step = 1).unwrap();
    let other = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    other.lock().unwrap();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| save!(&path, step = 2).unwrap());
        // Another file doesn't have to wait
        let start = SystemTime::now();
        save!(folder.0.join("other.binc"), step = 1).unwrap();
        assert!(start.elapsed().unwrap() < Duration::from_secs(1));
        waiting.join().unwrap();
    });
    save!(&path, step = 3).unwrap();
    other.unlock().unwrap();
    let steps = |path: &Path| -> Vec<i32> {
        let document = read(path);
        entries(&document)
            .iter()
            .map(|e| e.get("step").unwrap())
            .collect()
    };
    assert_eq!(steps(&path), [1]);
    assert_eq!(steps(&folder.0.join("debug 2.binc")), [2, 3]);
}

/// The code of an application runs while its values are saved, and it may do the same
#[test]
fn inside_of_itself() {
    struct Nested(PathBuf);
    impl std::fmt::Debug for Nested {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            save!(&self.0, "inner";).map_err(|_| std::fmt::Error)?;
            write!(f, "done")
        }
    }
    impl_save!(Nested);
    let folder = Folder::new();
    let value = Nested(folder.file());
    save!(folder.file(), "outer"; value).unwrap();
    assert_eq!(names(&folder.file()), ["inner", "outer"]);
}

const PATH: &str = "BINC_TEST_SAVE";
const COUNT: u32 = 50;

fn save_many(path: &Path, number: u32) {
    for i in 0..COUNT {
        let values = vec![i as f32; 100];
        save!(path, number, i, values).unwrap();
    }
}

/// Only does something in the processes that `threads_and_processes` starts
#[test]
fn in_another_process() {
    if let Some(path) = std::env::var_os(PATH) {
        save_many(Path::new(&path), std::process::id());
    }
}

#[test]
fn threads_and_processes() {
    let folder = Folder::new();
    let path = folder.file();
    let start = |_| {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        let command = command.args(["--exact", "in_another_process"]);
        command.env(PATH, &path).spawn().unwrap()
    };
    let processes: Vec<_> = (0..3).map(start).collect();
    let mut numbers: Vec<_> = processes.iter().map(|p| p.id()).collect();
    std::thread::scope(|scope| {
        for number in 0..4 {
            let path = &path;
            numbers.push(number);
            scope.spawn(move || save_many(path, number));
        }
    });
    for mut process in processes {
        assert!(process.wait().unwrap().success());
    }

    let document = read(&path);
    let entries = entries(&document);
    assert_eq!(entries.len(), numbers.len() * COUNT as usize);
    for number in numbers {
        let own = entries.iter().filter(|e| e.get("number") == Some(number));
        assert!(own.map(|e| e.get::<u32>("i").unwrap()).eq(0..COUNT));
    }
}
