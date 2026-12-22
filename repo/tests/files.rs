use binc::document::Document;
use binc::node_id::NodeId;
use binc::operation::Operation;
use binc_repo::{DocHandle, Error, Event, Location, Notice, Repo};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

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
