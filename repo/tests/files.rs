use binc::document::Document;
use binc::node_id::NodeId;
use binc::operation::{Operation, TransactionInfo};
use binc::source::Reference;
use binc::text::{Inherit, Selection, Text, TextId, TextPosition};
use binc_repo::{DocHandle, Error, Event, Keep, Location, Notice, Repo, SourceHandle};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const ROOT: NodeId = NodeId::ROOT_NODE;

/// A folder that is removed at the end of the test
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("binc-repo-{}-{count}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.0).unwrap();
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

/// A saved document with one node, "a"
fn saved(path: &Path) -> DocHandle {
    let doc = Repo::new().create();
    add(&doc, "a");
    doc.save_as(path).unwrap();
    doc
}

#[test]
fn save_and_open() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = Repo::new().create();
    assert!(matches!(doc.save(), Err(Error::NeedsPath)));
    assert_eq!(doc.location(), Location::Memory);
    add(&doc, "a");
    assert!(doc.has_unsaved_changes());
    doc.save_as(&path).unwrap();
    assert!(!doc.has_unsaved_changes() && doc.can_save());
    let before = fs::read(&path).unwrap();
    add(&doc, "b");
    doc.save().unwrap();
    assert!(fs::read(&path).unwrap().starts_with(&before));
    drop(doc);

    let doc = Repo::new().open(&path).unwrap();
    assert_eq!(names(&doc), ["a", "b"]);
    assert_eq!(doc.notice(), None);
    assert_eq!(folder.names(), ["a.binc"]);
}

#[test]
fn undo_after_saving_is_saved() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = saved(&path);
    add(&doc, "b");
    doc.save().unwrap();
    doc.undo();
    doc.save().unwrap();
    add(&doc, "c");
    doc.save().unwrap();
    drop(doc);
    assert_eq!(names(&Repo::new().open(&path).unwrap()), ["a", "c"]);
    assert_eq!(folder.names(), ["a.binc"]);
}

#[test]
fn saved_versions_stay_available() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = Repo::new().create();
    let save = |message: &str| {
        if doc.has_changed_since_snapshot() {
            let info = TransactionInfo {
                message: message.to_string(),
                ..Default::default()
            };
            doc.add_snapshot(info).unwrap();
        }
        doc.save_as(&path).unwrap();
        fs::read(&path).unwrap()
    };
    add(&doc, "a");
    let first = save("first");
    assert_eq!(save("nothing has changed"), first);
    assert!(!doc.has_unsaved_changes());
    add(&doc, "b");
    let second = save("second");
    assert!(second.starts_with(&first));
    doc.undo();
    assert_eq!(names(&doc), ["a"]);
    let third = save("third");
    assert!(third.starts_with(&second));
    doc.redo();
    assert_eq!(names(&doc), ["a", "b"]);
    assert!(!doc.can_redo());
    assert!(save("fourth").starts_with(&third));

    let doc = Repo::new().open(&path).unwrap();
    let versions = doc.snapshots();
    let messages: Vec<_> = versions.iter().map(|e| e.info.message.as_str()).collect();
    assert_eq!(messages, ["first", "second", "third", "fourth"]);
    assert_eq!(doc.log(usize::MAX).len(), 8);
    let mut timeline = doc.timeline();
    assert_eq!(timeline.snapshots().len(), 4);
    let counts = versions.iter().map(|entry| {
        assert!(entry.is_snapshot && entry.count == 0);
        let view = timeline.view_at(entry.range.clone().unwrap().end);
        view.root().children.len()
    });
    assert_eq!(counts.collect::<Vec<_>>(), [1, 2, 1, 2]);
}

#[test]
fn large_files_have_checkpoints() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = Repo::new().create();
    let node = add(&doc, "a");
    let checkpoints = || {
        let file = std::fs::read(&path).unwrap();
        let document = Document::read(&mut file.as_slice()).unwrap();
        let operations = document.journal.operations().iter();
        let is_checkpoint = |o: &&Operation| matches!(o, Operation::Checkpoint { .. });
        operations.filter(is_checkpoint).count()
    };
    doc.save_as(&path).unwrap();
    assert_eq!(checkpoints(), 0);
    for (i, expected) in [1, 1, 2, 3].into_iter().enumerate() {
        let size = if i == 1 { 10 } else { 1 << 20 };
        let text = i.to_string().repeat(size);
        doc.transact(|tx| tx.set_string(node, "text", &text))
            .unwrap();
        doc.save().unwrap();
        doc.save().unwrap();
        assert_eq!(checkpoints(), expected, "after change {i}");
    }
    // They are not changes for the user. The third change has replaced the second one.
    assert_eq!(doc.log(usize::MAX).len(), 4);
    doc.undo();
    let value = |doc: &DocHandle| {
        let view = doc.view();
        view.string_attribute(node, "text").unwrap()[..1].to_string()
    };
    assert_eq!(value(&doc), "2");
    // Saving doesn't prevent redoing
    doc.save().unwrap();
    doc.redo();
    assert_eq!(value(&doc), "3");
}

#[test]
fn one_document_per_file() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    drop(saved(&path));
    let repo = Repo::new();
    let first = repo.open(&path).unwrap();
    let second = repo.open(folder.0.join(".").join("a.binc")).unwrap();
    let events = second.subscribe();
    add(&first, "b");
    assert_eq!(names(&second), ["a", "b"]);
    assert_eq!(events.try_iter().collect::<Vec<_>>(), [Event::Changed]);

    // Another document can't be saved there
    let other = repo.create();
    assert!(matches!(other.save_as(&path), Err(Error::InUse)));
    drop((first, second));
    other.save_as(&path).unwrap();
}

#[cfg(unix)]
#[test]
fn another_program_can_only_read() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let first = saved(&path);
    let second = Repo::new().open(&path).unwrap();
    assert_eq!(second.notice(), Some(Notice::InUse));
    assert_eq!(names(&second), ["a"]);
    assert!(matches!(second.save(), Err(Error::NeedsPath)));
    assert!(matches!(second.save_as(&path), Err(Error::InUse)));
    second.save_as(folder.file("b.binc")).unwrap();
    assert_eq!(second.notice(), None);
    // The first one still has the file, also after replacing it
    first.undo();
    first.save().unwrap();
    let third = Repo::new().open(&path).unwrap();
    assert_eq!(third.notice(), Some(Notice::InUse));
}

#[test]
fn does_not_overwrite_changes_of_others() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = saved(&path);
    let mut other = Document::read(&mut fs::File::open(&path).unwrap()).unwrap();
    other
        .transact(|tx| tx.set_name(NodeId::new(1), "x"))
        .unwrap();
    let mut bytes = vec![];
    other.write(&mut bytes).unwrap();
    fs::write(&path, &bytes).unwrap();

    add(&doc, "b");
    assert!(matches!(doc.save(), Err(Error::ChangedOnDisk)));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(doc.has_unsaved_changes());
    // The user can decide to do it anyway
    doc.save_as(&path).unwrap();
    drop(doc);
    assert_eq!(names(&Repo::new().open(&path).unwrap()), ["a", "b"]);
}

#[cfg(unix)]
#[test]
fn file_replaced_by_the_same_contents() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = saved(&path);
    // Programs that synchronise folders do this
    fs::copy(&path, folder.file("copy")).unwrap();
    fs::rename(folder.file("copy"), &path).unwrap();
    add(&doc, "b");
    doc.save().unwrap();
    drop(doc);
    assert_eq!(names(&Repo::new().open(&path).unwrap()), ["a", "b"]);
}

#[test]
fn deleted_file_is_written_again() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = saved(&path);
    fs::remove_file(&path).unwrap();
    doc.save().unwrap();
    drop(doc);
    assert_eq!(names(&Repo::new().open(&path).unwrap()), ["a"]);
}

#[test]
fn torn_file() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    let doc = saved(&path);
    add(&doc, "b");
    doc.save().unwrap();
    drop(doc);
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();

    let doc = Repo::new().open(&path).unwrap();
    assert_eq!(doc.notice(), Some(Notice::Torn));
    assert_eq!(names(&doc), ["a"]);
    add(&doc, "c");
    doc.save().unwrap();
    assert_eq!(doc.notice(), None);
    drop(doc);
    let doc = Repo::new().open(&path).unwrap();
    assert_eq!(
        (names(&doc), doc.notice()),
        (vec!["a".into(), "c".into()], None)
    );
}

#[test]
fn damaged_file_is_not_overwritten() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    drop(saved(&path));
    let mut bytes = fs::read(&path).unwrap();
    // Remove Node, for one that doesn't exist
    let mut broken = vec![];
    let remove = binc::operation::Operation::RemoveNode {
        id: NodeId::new(99),
    };
    remove.write(&mut broken).unwrap();
    bytes.extend(broken);
    bytes.extend([1, 2, 3]);
    fs::write(&path, &bytes).unwrap();

    let doc = Repo::new().open(&path).unwrap();
    assert!(!doc.can_save());
    assert!(!doc.notice().unwrap().can_overwrite());
    assert_eq!(names(&doc), ["a"]);
    assert!(matches!(doc.save(), Err(Error::NeedsPath)));
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn read_only_file() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    drop(saved(&path));
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let doc = Repo::new().open(&path).unwrap();
    assert_eq!(doc.notice(), Some(Notice::ReadOnly));
    assert!(matches!(doc.save_as(&path), Err(Error::Io(_))));
}

#[test]
fn not_a_document() {
    let folder = Folder::new();
    assert!(matches!(
        Repo::new().open(folder.file("none.binc")),
        Err(Error::Io(_))
    ));
    fs::write(folder.file("text"), "hello, this is text").unwrap();
    assert!(Repo::new().open(folder.file("text")).is_err());
    let address = Repo::new().open("http://localhost/a");
    assert!(matches!(address, Err(Error::Address(_))));
}

#[test]
fn views_do_not_change() {
    let doc = Repo::new().create();
    add(&doc, "a");
    let before = doc.view();
    add(&doc, "b");
    assert_eq!(before.root().children.len(), 1);
    assert_eq!(doc.view().root().children.len(), 2);
}

#[test]
fn failed_transactions_change_nothing() {
    let doc = Repo::new().create();
    add(&doc, "a");
    let events = doc.subscribe();
    let result = doc.transact(|tx| {
        tx.add_node("item", ROOT)?;
        tx.set_name(NodeId::new(99), "x")
    });
    assert!(matches!(result, Err(Error::Document(_))));
    let copy = doc.clone();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = copy.transact(|tx| {
            tx.set_bool(ROOT, "x", true)?;
            panic!("on purpose");
            #[allow(unreachable_code)]
            Ok(())
        });
    }));
    assert!(panicked.is_err());
    doc.transact(|_| Ok(())).unwrap();
    assert_eq!(events.try_iter().count(), 0);
    assert_eq!(doc.view().nodes().len(), 2);
    assert_eq!(names(&doc), ["a"]);
    add(&doc, "b");
    doc.undo();
    assert_eq!(names(&doc), ["a"]);
    doc.redo();
    assert_eq!(names(&doc), ["a", "b"]);
    assert_eq!(events.try_iter().count(), 3);
}

#[test]
fn compact() {
    let folder = Folder::new();
    let path = folder.file("a.binc");
    // The file is locked while the document is open
    let stored = || Document::read(&mut fs::read(&path).unwrap().as_slice()).unwrap();
    let stored_names = || -> Vec<String> {
        let document = stored();
        let children = document.nodes.root().children.iter();
        let nodes = children.map(|id| document.nodes.get(*id).unwrap());
        nodes.filter_map(|node| node.name.clone()).collect()
    };
    let doc = Repo::new().create();
    let first = add(&doc, "first");
    let info = TransactionInfo {
        message: "v1".to_string(),
        time: 1000,
        ..Default::default()
    };
    doc.add_snapshot(info).unwrap();
    doc.transact(|tx| tx.remove_node(first)).unwrap();
    add(&doc, "second");
    doc.save_as(&path).unwrap();

    // Nothing is younger than that, so it is all gone except for what has no time
    assert_eq!(doc.compact(Keep::Since(1000)).unwrap(), None);
    let result = doc.compact(Keep::Since(2000)).unwrap().unwrap();
    assert_eq!((result.removed, result.kept), (2, 2));
    let log = doc.log(10);
    let is_beginning: Vec<bool> = log.iter().map(|entry| entry.is_beginning).collect();
    assert_eq!(is_beginning, [true, false, false]);
    assert_eq!(doc.log(2)[0].range, log[1].range);
    let end = log[0].range.clone().unwrap().end;
    let first_state = doc.timeline().view_at(end);
    assert_eq!(first_state.root().children.len(), 1);
    drop(first_state);
    // The file is as it was until it is saved
    assert_eq!(stored().journal.beginning(), 0);
    doc.save().unwrap();
    assert_eq!(stored_names(), ["second"]);
    assert!(doc.snapshots().is_empty());
    doc.undo();
    doc.undo();
    assert!(!doc.can_undo());
    assert_eq!(names(&doc), ["first"]);
    doc.redo();
    doc.redo();

    let range = doc.log(1)[0].range.clone().unwrap();
    assert!(doc.compact(Keep::After(range.end)).unwrap().is_some());
    assert_eq!(doc.compact(Keep::Nothing).unwrap(), None);
    doc.save().unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.windows(5).any(|w| w == b"first"));
    // The file is still the same document, and only what is new is added to it
    add(&doc, "third");
    doc.save().unwrap();
    assert!(std::fs::read(&path).unwrap().starts_with(&bytes));
    assert_eq!(stored_names(), ["second", "third"]);
}

/// Give the document an id, so that others can refer to it
fn set_id(doc: &DocHandle) {
    let id = Document::default().get_or_assign_id().unwrap().to_string();
    doc.transact(|tx| tx.set_string(ROOT, Document::ID_ATTRIBUTE, &id))
        .unwrap();
}

fn source_names(source: &SourceHandle) -> Vec<String> {
    let view = source.view().unwrap();
    let children = view.root().children.iter();
    let names = children.map(|id| view.get(*id).unwrap().get_name().unwrap_or_default());
    names.map(str::to_string).collect()
}

fn wait_for(what: &str, is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_source_is_read_while_others_edit_it() {
    let folder = Folder::new();
    fs::create_dir(folder.file("team")).unwrap();
    let people_path = folder.file("team/all people.binc");
    let people = Repo::new().create();
    let walter = add(&people, "Walter");
    people.save_as(&people_path).unwrap();

    let repo = Repo::new();
    let plan = repo.create();
    assert!(matches!(
        plan.add_source(&people, "People"),
        Err(Error::NoId)
    ));
    set_id(&people);
    people.save().unwrap();
    // The plan isn't anywhere yet
    assert!(matches!(
        plan.add_source(&people, "People"),
        Err(Error::Address(_))
    ));
    let plan_path = folder.file("plan.binc");
    plan.save_as(&plan_path).unwrap();
    let id = plan.add_source(&people, "People").unwrap();
    let view = plan.view();
    let source = view.nodes().source(id).unwrap();
    assert_eq!(source.address, "team/all%20people.binc");
    plan.transact(|tx| tx.set_attribute(ROOT, "who", Reference::to(id, walter, "Walter")))
        .unwrap();
    plan.save().unwrap();

    let source = plan.open_source(id).unwrap();
    let again = plan.open_source(id).unwrap();
    assert_eq!(source_names(&source), ["Walter"]);
    let events = source.subscribe();

    // The other program can still save. This adds to the file.
    add(&people, "Priya");
    people.save().unwrap();
    wait_for("Priya is there", || source_names(&source).len() == 2);
    assert_eq!(source_names(&again), ["Walter", "Priya"]);
    assert_eq!(events.try_iter().collect::<Vec<_>>(), [Event::Changed]);
    // This replaces it
    people.compact(Keep::Nothing).unwrap().unwrap();
    people
        .transact(|tx| tx.set_name(walter, "Walter Sobchak"))
        .unwrap();
    people.save().unwrap();
    wait_for("the new name is there", || {
        source_names(&source)[0] == "Walter Sobchak"
    });

    // Half of a change, and later the rest
    drop(people);
    let old = fs::read(&people_path).unwrap();
    let people = Repo::new().open(&people_path).unwrap();
    add(&people, "Ines");
    let new = people.to_bytes().unwrap();
    drop(people);
    let half = old.len() + (new.len() - old.len()) / 2;
    fs::write(&people_path, &new[..half]).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(source_names(&source).len(), 2);
    fs::write(&people_path, &new).unwrap();
    wait_for("Ines is there", || source_names(&source).len() == 3);

    // What was there stays when the file is gone
    fs::remove_file(&people_path).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(source_names(&source).len(), 3);
    // Another document at the same place
    let other = Repo::new().create();
    set_id(&other);
    other.save_as(&people_path).unwrap();
    wait_for("the other one is noticed", || {
        matches!(source.view(), Err(Error::OtherDocument))
    });
}

#[test]
fn sources_elsewhere_need_permission() {
    let folder = Folder::new();
    let storage = folder.file("storage");
    fs::create_dir(folder.file("a")).unwrap();
    fs::create_dir(folder.file("b")).unwrap();
    let people = Repo::new().create();
    set_id(&people);
    people.save_as(folder.file("b/people.binc")).unwrap();
    let plan = Repo::new().create();
    plan.save_as(folder.file("a/plan.binc")).unwrap();
    let id = plan.add_source(&people, "People").unwrap();
    plan.save().unwrap();
    let view = plan.view();
    assert_eq!(view.nodes().source(id).unwrap().address, "../b/people.binc");
    drop((plan, people));

    let open = |repo: &Repo| {
        let plan = repo.open(folder.file("a/plan.binc")).unwrap();
        plan.open_source(id).map(|source| source.view().unwrap())
    };
    let refused = |result: Result<_, Error>| match result {
        Err(Error::SourceElsewhere {
            address,
            was_refused,
        }) => (address, was_refused),
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("it was opened"),
    };
    let repo = Repo::new().with_storage(&storage);
    let (address, was_refused) = refused(open(&repo));
    assert!(address.ends_with("people.binc") && !was_refused);
    repo.allow_source(&address, false).unwrap();
    assert!(refused(open(&repo)).1);
    // Another program knows the answers
    let repo = Repo::new().with_storage(&storage);
    assert!(refused(open(&repo)).1);
    repo.allow_source(&address, true).unwrap();
    assert!(open(&repo).is_ok());
    assert!(open(&Repo::new().with_storage(&storage)).is_ok());
    assert!(!refused(open(&Repo::new())).1);

    // A link in the same folder can lead elsewhere
    #[cfg(unix)]
    {
        let link = folder.file("a/link.binc");
        std::os::unix::fs::symlink(folder.file("b/people.binc"), link).unwrap();
        let plan = Repo::new().open(folder.file("a/plan.binc")).unwrap();
        plan.transact(|tx| tx.set_source(id, "People", "link.binc"))
            .unwrap();
        assert!(plan.source_place(id).unwrap().is_elsewhere);
    }
}

#[test]
fn the_cursor_in_a_text() {
    let doc = Repo::new().create();
    doc.transact(|tx| tx.set_attribute(NodeId::ROOT_NODE, "text", Text::from("ab")))
        .unwrap();
    let attribute = doc
        .view()
        .nodes()
        .attribute_names
        .get_index("text")
        .unwrap();
    let text = TextId::attribute(NodeId::ROOT_NODE, attribute);
    let at = |at: usize| Selection::cursor(TextPosition { text, at });
    assert_eq!(doc.selection(), None);
    doc.set_selection(Some(at(1)));
    doc.transact(|tx| {
        let head = tx.selection().unwrap().head.at;
        tx.splice_text(NodeId::ROOT_NODE, "text", head, 0, "ä", Inherit::Before)
    })
    .unwrap();
    assert_eq!(doc.selection(), Some(at(3)));
    doc.undo();
    assert_eq!(doc.selection(), Some(at(1)));
    // It is never outside of the text
    doc.set_selection(Some(at(100)));
    assert_eq!(doc.selection(), Some(at(2)));
}
