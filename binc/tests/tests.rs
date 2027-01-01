use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::error::{Error, InvalidOperation, Problem};
use binc::journal::Journal;
use binc::node_id::NodeId;
use binc::operation::{Operation, TransactionInfo};
use binc::repair::{repair, rescue};
use binc::text::TextId;
use binc::transaction::Transaction;

const ROOT: NodeId = NodeId::ROOT_NODE;
const HEADER: &[u8] = b"binc\0\0\0\x01";
const JAVA_V1: &[u8] = include_bytes!("../../conformance/vectors/v1/written-by-java.binc");
const RUST_BEFORE_SP6: &[u8] = include_bytes!("files/rust-before-sp6.binc");

fn save(doc: &Document) -> Vec<u8> {
    let mut bytes = vec![];
    doc.write(&mut bytes).unwrap();
    bytes
}

fn load(file: &[u8]) -> (Document, Option<Problem>) {
    let loaded = Document::load(&mut &*file).unwrap();
    (loaded.document, loaded.problem)
}

/// The file header followed by some bytes in hex. Spaces are ignored.
fn file(hex: &str) -> Vec<u8> {
    [HEADER, &from_hex(hex)].concat()
}

fn from_hex(hex: &str) -> Vec<u8> {
    let digits: String = hex.split_whitespace().collect();
    (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap())
        .collect()
}

/// Ids, types and names of all nodes, indented by depth
fn tree(doc: &Document) -> Vec<String> {
    fn add(doc: &Document, id: NodeId, depth: usize, out: &mut Vec<String>) {
        for child in &doc.nodes.get(id).unwrap().children {
            let node = doc.nodes.get(*child).unwrap();
            let name = node.get_name().unwrap_or("-");
            let type_name = doc.type_name(node.type_id);
            out.push(format!("{:depth$}{child} {type_name} {name}", ""));
            add(doc, *child, depth + 1, out);
        }
    }
    let mut out = vec![];
    add(doc, ROOT, 0, &mut out);
    out
}

fn document_with_root_children(count: usize) -> (Document, Vec<NodeId>) {
    let mut doc = Document::default();
    let ids = doc
        .transact(|tx| (0..count).map(|_| tx.add_node("", ROOT)).collect())
        .unwrap();
    (doc, ids)
}

// ---- Files

/// A file with every v1 operation, written by the Java implementation. The tree is what Java prints.
#[test]
fn java_file_is_read_and_written_unchanged() {
    let doc = Document::read(&mut &*JAVA_V1).unwrap();
    assert_eq!(
        tree(&doc),
        [
            "1 list Einkäufe 🛒",
            " 4 None -",
            " 2 task milk",
            " 6 task -",
            "3 task -"
        ]
    );
    assert_eq!(
        doc.string_attribute(NodeId::new(3), "note"),
        Some("long ".repeat(60).as_str())
    );
    assert_eq!(save(&doc), JAVA_V1);
}

/// A file written by binc-rs before SP6: an XML import, with a node dragged to the end, a snapshot, and
/// nodes added in the explorer
#[test]
fn file_from_before_sp6_is_repaired() {
    let (_, problem) = load(RUST_BEFORE_SP6);
    let reason = InvalidOperation::UndefinedTypeName;
    assert_eq!(
        problem,
        Some(Problem::Invalid {
            revision: 2,
            reason
        })
    );

    let repaired = repair(&mut &*RUST_BEFORE_SP6).unwrap();
    assert_eq!(repaired.changes.len(), 5);
    assert_eq!(
        tree(&repaired.document),
        [
            "1 root -",
            " 3 item -",
            " 4 item -",
            " 5 root -",
            " 2 item -",
            "6 None -",
            " 7 item new"
        ]
    );
    assert!(
        repaired
            .document
            .journal
            .operations()
            .iter()
            .any(|o| o.to_string() == "Snapshot(by 'ann': 'first')")
    );
    assert_eq!(repaired.document.journal.snapshots().len(), 1);

    // Nothing is left to repair
    let file = save(&repaired.document);
    assert!(Document::read(&mut file.as_slice()).is_ok());
    let again = repair(&mut file.as_slice()).unwrap();
    assert!(again.changes.is_empty());
    assert_eq!(save(&again.document), file);
}

#[test]
fn other_files_are_rejected() {
    for file in [&b""[..], b"bin", b"binc\0\0", b"PNG.\0\0\0\x01"] {
        assert!(matches!(Document::load(&mut &*file), Err(Error::NotBinc)));
    }
    let version_2 = Document::load(&mut &b"binc\0\0\0\x02"[..]);
    assert!(matches!(version_2, Err(Error::UnsupportedVersion(2))));
}

/// A huge node or type id must not use up the memory
#[test]
fn huge_ids_are_invalid() {
    for hex in ["fe 08 fe 7fffffff 00 00 00", "fa 06 fe 7fffffff 00"] {
        assert_eq!(load(&file(hex)).1, None);
    }
    for hex in ["fe 08 fe 80000000 00 00 00", "fa 06 fe 80000000 00"] {
        let problem = load(&file(hex)).1;
        let reason = InvalidOperation::IdOutOfRange(1 << 31);
        assert_eq!(
            problem,
            Some(Problem::Invalid {
                revision: 1,
                reason
            })
        );
    }
}

// ---- Test vectors in docs/spec-proposals

#[test]
fn sp1_vectors() {
    let transaction = "5f 25 02 10 000102030405060708090a0b0c0d0e0f ff0000019b76daa800 \
        03 616e6e 05 6669727374";
    let bytes = file(&format!("{transaction} fe0401000000 f903010141"));

    let mut doc = Document::default();
    let info = TransactionInfo {
        id: Some(uuid::Uuid::from_bytes(std::array::from_fn(|i| i as u8))),
        time: 1767225600000,
        author: "ann".to_string(),
        message: "first".to_string(),
    };
    doc.transact_with(info, |tx| {
        let node = tx.add_node("", ROOT)?;
        tx.set_name(node, "A")
    })
    .unwrap();
    assert_eq!(save(&doc), bytes);

    // Without the last operation, the transaction is incomplete
    let (doc, problem) = load(&bytes[..bytes.len() - 5]);
    assert_eq!(problem, Some(Problem::Torn));
    assert_eq!((doc.revision(), doc.node_count()), (0, 1));
}

#[test]
fn sp13_vectors() {
    let mut doc = Document::default();
    doc.transact(|tx| tx.add_node("", ROOT)).unwrap();
    let id = Some(uuid::Uuid::from_bytes(std::array::from_fn(|i| i as u8)));
    let info = TransactionInfo {
        id,
        time: 1767225600000,
        author: "ann".to_string(),
        message: "v1".to_string(),
    };
    doc.add_snapshot(info).unwrap();
    doc.add_snapshot(TransactionInfo::default()).unwrap();
    let snapshot = "5d 21 10 000102030405060708090a0b0c0d0e0f ff0000019b76daa800 03 616e6e 02 7631";
    let bytes = file(&format!("fe0401000000 {snapshot} 5d0400000000"));
    assert_eq!(save(&doc), bytes);
    assert_eq!(doc.journal.snapshots(), [1, 2]);
    let doc = Document::read(&mut bytes.as_slice()).unwrap();
    assert_eq!(doc.journal.snapshots(), [1, 2]);
}

#[test]
fn sp3_vector() {
    let mut r = &from_hex("fd 04 07 01 02 03 fd 01 08")[..];
    for expected in ["RemoveNode(7)", "RemoveNode(8)"] {
        assert_eq!(Operation::read(&mut r).unwrap().to_string(), expected);
    }
    assert!(r.is_empty());
}

#[test]
fn sp6_vector() {
    let doc = Document::read(
        &mut file("fe0401000000 fe0402000001 fe0403000002 fe0404000003 fc03010002").as_slice(),
    )
    .unwrap();
    assert_eq!(doc.find_roots(), &[2, 3, 1, 4].map(NodeId::new));
}

// ---- Reading

/// Fields from a later version, and numbers that are longer than needed, are kept as they are
#[test]
fn bytes_are_kept_when_copying() {
    let bytes = file("fe 06 01 00 00 00 aa bb  f9 07 fe 00000001 01 41");
    let mut doc = Document::read(&mut bytes.as_slice()).unwrap();
    assert_eq!(tree(&doc), ["1 None A"]);
    assert_eq!(save(&doc), bytes);

    doc.apply(Operation::RemoveNode { id: NodeId::new(1) })
        .unwrap();
    assert!(save(&doc).starts_with(&bytes));
    doc.undo();
    assert_eq!(save(&doc), bytes);

    // The kept bytes are gone when another edit takes the place of the operation
    doc.undo();
    let node = NodeId::new(1);
    doc.transact(|tx| tx.set_name(node, "B")).unwrap();
    assert_eq!(tree(&load(&save(&doc)).0), ["1 None B"]);
}

#[test]
fn invalid_operation_removes_its_transaction() {
    // Add node 1, then a transaction that adds nodes 2 and 2
    let bytes = file("fe0401000000  5f0502000000 00  fe0402000000 fe0402000000 fe0403000000");
    let (doc, problem) = load(&bytes);
    let reason = InvalidOperation::NodeExists(NodeId::new(2));
    assert_eq!(
        problem,
        Some(Problem::Invalid {
            revision: 4,
            reason
        })
    );
    assert_eq!(tree(&doc), ["1 None -"]);
    assert!(Document::read(&mut bytes.as_slice()).is_err());
}

#[test]
fn nested_transaction_is_invalid() {
    let (doc, problem) = load(&file("5f050200000000 5f050000000000 fe0401000000"));
    let reason = InvalidOperation::NestedTransaction;
    assert_eq!(
        problem,
        Some(Problem::Invalid {
            revision: 2,
            reason
        })
    );
    assert_eq!(doc.revision(), 0);
}

#[test]
fn documents_with_unknown_edits_are_read_only() {
    let add = |doc: &mut Document| doc.transact(|tx| tx.add_node("", ROOT));

    // 0x9f is in the range for edits, 0xbf in the range for information
    let (mut doc, problem) = load(&file("60 02 0102"));
    assert_eq!(problem, None);
    assert!(!doc.is_complete());
    assert!(matches!(add(&mut doc), Err(Error::ReadOnly)));
    assert_eq!(save(&doc), file("60 02 0102"));

    let (mut doc, problem) = load(&file("40 02 0102"));
    assert_eq!(problem, None);
    assert!(add(&mut doc).is_ok());
}

#[test]
fn a_checkpoint_detects_damage() {
    let (mut doc, ids) = document_with_root_children(1);
    let name = Operation::SetName {
        node: ids[0],
        name: "abc".to_string(),
    };
    doc.apply(name).unwrap();
    doc.add_checkpoint();
    let mut bytes = save(&doc);
    assert_eq!(load(&bytes).1, None);

    let position = bytes.windows(3).position(|w| w == b"abc").unwrap();
    bytes[position] = b'x';
    let problem = Problem::Checkpoint {
        revision: doc.revision(),
    };
    assert_eq!(load(&bytes).1, Some(problem));
    assert!(repair(&mut bytes.as_slice()).is_err());
    assert!(rescue(&mut bytes.as_slice()).is_err());
}

/// Wherever the damage starts, what is before it can be saved, and `repair` never leaves it out unnoticed
#[test]
fn what_is_before_damage_is_rescued() {
    let (mut doc, ids) = document_with_root_children(3);
    doc.transact(|tx| {
        tx.set_name(ids[0], "first")?;
        tx.set_name(ids[1], "second")
    })
    .unwrap();
    let file = save(&doc);
    for start in 8..file.len() {
        // The second is what an operation can't have, although it can be read
        for damage in [0xFF, 0x00] {
            let mut bytes = file.clone();
            bytes[start..].fill(damage);
            let rescued = rescue(&mut bytes.as_slice()).unwrap();
            let loaded = Document::load(&mut bytes.as_slice()).unwrap();
            let saved = save(&rescued.document);
            assert_eq!(saved, save(&loaded.document));
            assert!(Document::read(&mut saved.as_slice()).is_ok());
            assert_eq!(rescued.changes.is_empty(), loaded.problem.is_none());
            if matches!(loaded.problem, Some(Problem::Invalid { .. })) {
                assert!(repair(&mut bytes.as_slice()).is_err());
            }
        }
    }
    // The fixes for files from earlier versions are made as well
    let mut old = RUST_BEFORE_SP6.to_vec();
    let end = old.len();
    old[end - 3..].fill(0xFF);
    let rescued = rescue(&mut old.as_slice()).unwrap();
    assert!(
        rescued.changes[0].starts_with("Left out") || rescued.changes[0].starts_with("Removed")
    );
    assert!(rescued.changes.len() > 1, "{:?}", rescued.changes);
}

#[test]
fn damage_is_between_two_checkpoints() {
    let (mut doc, ids) = document_with_root_children(1);
    let mut checkpoints = vec![];
    for name in ["first", "second", "third"] {
        doc.transact(|tx| tx.set_name(ids[0], name)).unwrap();
        doc.add_checkpoint();
        checkpoints.push(doc.revision());
    }
    doc.transact(|tx| tx.set_name(ids[0], "fourth")).unwrap();
    let bytes = save(&doc);
    assert_eq!(load(&bytes).1, None);
    let damage = |name: &str| {
        let mut bytes = bytes.clone();
        let length = name.len();
        let position = bytes.windows(length).position(|w| w == name.as_bytes());
        bytes[position.unwrap()] = b'x';
        let (doc, problem) = load(&bytes);
        assert_eq!(doc.num_operations(), 8);
        (problem, doc.hash())
    };
    for (name, revision) in ["first", "second", "third"].iter().zip(checkpoints) {
        assert_eq!(damage(name).0, Some(Problem::Checkpoint { revision }));
    }
    // There is no checkpoint after it yet
    let (problem, hash) = damage("fourth");
    assert_eq!(problem, None);
    assert_ne!(hash, doc.hash());
}

#[test]
fn sp12_example() {
    let bytes = file(
        "5f 25 02 10 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 05
         66 69 72 73 74 fe 04 01 00 00 00 f9 03 01 01 41
         5e 20 5c 02 84 68 b0 4b f5 a0 e5 d4 a8 8a cd dc c9 83 74 86 58 da d8 a4 e6 61 0f 39 18 73 cc d7 14 79
         f9 03 00 01 41",
    );
    let (doc, problem) = load(&bytes);
    assert_eq!(problem, None);
    let sp12 = include_str!("../../docs/spec-proposals/sp12-checkpoints.md");
    for revision in 0..=5 {
        let hash = doc.journal.hash_at(revision);
        let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        assert!(sp12.contains(&format!("| {revision} | `{hex}` |")), "{hex}");
    }
}

#[test]
fn a_checkpoint_is_not_a_change() {
    let (mut doc, ids) = document_with_root_children(1);
    doc.transact(|tx| tx.set_name(ids[0], "a")).unwrap();
    doc.add_checkpoint();
    // It must not be replaced, because the checkpoint depends on it
    doc.transact(|tx| tx.set_name(ids[0], "b")).unwrap();
    assert_eq!(load(&save(&doc)).1, None);
    let name = |doc: &Document| {
        doc.nodes
            .get(ids[0])
            .unwrap()
            .get_name()
            .map(str::to_string)
    };
    doc.undo();
    assert_eq!(name(&doc).as_deref(), Some("a"));
    doc.undo();
    assert_eq!(name(&doc), None);
    doc.redo();
    assert_eq!(name(&doc).as_deref(), Some("a"));
    doc.redo();
    assert_eq!(name(&doc).as_deref(), Some("b"));
    assert!(!doc.can_redo());

    doc.add_checkpoint();
    doc.undo();
    assert_eq!(name(&doc).as_deref(), Some("a"));
    doc.redo();
    assert_eq!(name(&doc).as_deref(), Some("b"));
    assert!(!doc.can_redo());
}

#[test]
fn a_checkpoint_in_a_transaction() {
    let hash = [7; 32];
    let info = TransactionInfo::default();
    let transaction = Operation::Transaction { count: 1, info };
    let result = Journal::from_operations(vec![transaction, Operation::Checkpoint { hash }]);
    let reason = InvalidOperation::CheckpointInTransaction;
    let problem = Problem::Invalid {
        revision: 2,
        reason,
    };
    assert!(matches!(result.err(), Some(Error::Damaged(p)) if p == problem));
}

fn names(doc: &Document) -> Vec<Option<&str>> {
    let children = doc.find_roots().iter();
    let names = children.map(|id| doc.nodes.get(*id).unwrap().get_name());
    names.collect()
}

#[test]
fn undo_keeps_snapshots() {
    let (mut doc, ids) = document_with_root_children(1);
    let rename = |doc: &mut Document, name: &str| {
        doc.transact(|tx| tx.set_name(ids[0], name)).unwrap();
    };
    assert!(doc.has_changed_since_snapshot());
    rename(&mut doc, "a");
    doc.add_snapshot(TransactionInfo::default()).unwrap();
    assert!(!doc.has_changed_since_snapshot());
    let saved = save(&doc);

    // Something after the snapshot is removed
    rename(&mut doc, "b");
    doc.undo();
    assert_eq!(save(&doc), saved);
    assert!(!doc.has_changed_since_snapshot());

    // What is before it is reversed
    doc.undo();
    assert_eq!(names(&doc), [None]);
    assert!(save(&doc).starts_with(&saved));
    assert!(doc.has_changed_since_snapshot());
    doc.redo();
    assert_eq!(save(&doc), saved);
    doc.redo();
    assert_eq!(names(&doc), [Some("b")]);
    assert!(!doc.can_redo());

    // Undo goes on from the earlier state, also after saving that, and redo is still possible
    doc.undo();
    doc.undo();
    doc.add_snapshot(TransactionInfo::default()).unwrap();
    doc.add_checkpoint();
    let saved = save(&doc);
    doc.undo();
    assert_eq!(names(&doc), []);
    assert!(!doc.can_undo() && doc.can_redo());
    doc.redo();
    assert_eq!(save(&doc), saved);
    doc.redo();
    assert_eq!(names(&doc), [Some("a")]);
    doc.redo();
    assert_eq!(names(&doc), [Some("b")]);
    assert!(!doc.can_redo());
    doc.undo();
    doc.undo();
    assert_eq!(save(&doc), saved);

    // An edit after undo doesn't replace the one that undoes something
    doc.undo();
    doc.redo();
    rename(&mut doc, "c");
    assert!(!doc.can_redo());
    doc.undo();
    assert_eq!(names(&doc), [None]);
    let loaded = load(&save(&doc));
    assert_eq!((names(&loaded.0), loaded.1), (vec![None], None));
}

#[test]
fn an_edit_does_not_replace_one_that_undoes() {
    let (mut doc, ids) = document_with_root_children(1);
    let rename = |doc: &mut Document, name: &str| {
        doc.transact(|tx| tx.set_name(ids[0], name)).unwrap();
    };
    rename(&mut doc, "a");
    doc.add_checkpoint();
    rename(&mut doc, "b");
    doc.add_snapshot(TransactionInfo::default()).unwrap();
    doc.undo();
    assert_eq!(names(&doc), [Some("a")]);
    rename(&mut doc, "c");
    doc.undo();
    assert_eq!(names(&doc), [Some("a")]);
}

/// Something that this version doesn't know may be what a person wrote, as comments are for older versions (SP14)
#[test]
fn undo_keeps_unknown_operations() {
    let (mut doc, ids) = document_with_root_children(1);
    doc.transact(|tx| tx.set_name(ids[0], "a")).unwrap();
    doc.append_operations(&from_hex("40 02 0102")).unwrap();
    let saved = save(&doc);
    doc.transact(|tx| tx.set_name(ids[0], "b")).unwrap();
    doc.undo();
    assert_eq!(save(&doc), saved);
    doc.undo();
    assert_eq!(names(&doc), [None]);
    assert!(save(&doc).starts_with(&saved));
    doc.redo();
    assert_eq!(save(&doc), saved);
}

#[test]
fn comments() {
    let (mut doc, ids) = document_with_root_children(1);
    let node = ids[0];
    let shown = |doc: &Document| -> Vec<String> {
        let discussions = doc.nodes.discussions(node).into_iter();
        discussions.map(|(_, c)| c.text.clone()).collect()
    };
    let add = |doc: &mut Document, parent, text: &str| {
        let result = doc.transact(|tx| tx.add_comment(node, parent, 1, "ann", text));
        result.unwrap()
    };
    let first = add(&mut doc, None, "Milk?");
    doc.add_snapshot(TransactionInfo::default()).unwrap();
    let answer = add(&mut doc, Some(first), "Oat");
    doc.transact(|tx| tx.set_comment_text(answer, 2, "Oat milk"))
        .unwrap();
    doc.transact(|tx| tx.resolve_comment(first, true)).unwrap();
    assert_eq!(shown(&doc), ["Milk?", "Oat milk"]);
    assert_eq!(doc.nodes.comment(answer).unwrap().edited, 2);

    // They don't change the nodes, and are only hidden while the node is gone
    doc.transact(|tx| tx.remove_node(node)).unwrap();
    assert_eq!(doc.nodes.comments().count(), 2);
    assert!(!doc.nodes.exists(node));
    doc.undo();
    assert_eq!(shown(&doc), ["Milk?", "Oat milk"]);

    // The first one is before the snapshot, so it is marked as removed instead
    for _ in 0..4 {
        doc.undo();
    }
    assert_eq!(shown(&doc), Vec::<String>::new());
    assert!(doc.nodes.comment(first).unwrap().is_removed);
    for _ in 0..4 {
        doc.redo();
    }
    assert_eq!(shown(&doc), ["Milk?", "Oat milk"]);
    assert!(doc.nodes.comment(first).unwrap().is_resolved);
    let (loaded, problem) = load(&save(&doc));
    assert_eq!((shown(&loaded), problem), (shown(&doc), None));

    // An id is never used again, also when the comment is gone
    doc.transact(|tx| tx.remove_comment(answer)).unwrap();
    assert_eq!(add(&mut doc, None, "Bread").index(), 3);
}

#[test]
fn invalid_comments() {
    use binc::comments::CommentId;
    use binc::error::InvalidOperation::*;
    let (mut doc, ids) = document_with_root_children(2);
    let id = CommentId::new;
    let first = doc.transact(|tx| tx.add_comment(ids[0], None, 0, "", ""));
    assert_eq!(first.unwrap(), id(1));
    let add = |new: usize, node, parent: Option<usize>| Operation::AddComment {
        id: id(new),
        node,
        parent: parent.map(id),
        time: 0,
        author: String::new(),
        text: String::new(),
    };
    let missing = NodeId::new(9);
    for (operation, reason) in [
        (add(0, ids[0], None), CommentZero),
        (add(1, ids[0], None), CommentExists(id(1))),
        (add(1 << 31, ids[0], None), IdOutOfRange(1 << 31)),
        (add(2, missing, None), NodeNotFound(missing)),
        (add(2, ids[1], Some(1)), CommentParent(id(1))),
        (add(2, ids[0], Some(2)), CommentParent(id(2))),
        (add(2, ids[0], Some(3)), CommentParent(id(3))),
        (
            Operation::RemoveComment {
                id: id(2),
                is_removed: true,
            },
            CommentNotFound(id(2)),
        ),
    ] {
        let before = save(&doc);
        let result = doc.apply(operation);
        assert!(matches!(result, Err(Error::Invalid(r)) if r == reason));
        assert_eq!(save(&doc), before);
    }
    // Neither 0 nor 1
    let (_, problem) = load(&file("5c 07 01 00 00 00 00 00 00 5a 02 01 02"));
    assert!(matches!(
        problem,
        Some(Problem::Invalid {
            revision: 2,
            reason: Malformed(_)
        })
    ));
}

/// Undo in a shared document leaves alone what others wrote or changed
#[test]
fn undo_and_comments_of_others() {
    let mut doc = Document::default();
    doc.mark_synced();
    let theirs = |doc: &mut Document, operation: Operation| {
        let mut bytes = vec![];
        operation.write(&mut bytes).unwrap();
        doc.append_operations(&bytes).unwrap();
    };
    let node = doc.transact(|tx| tx.add_node("", ROOT)).unwrap();
    let mine = doc.transact(|tx| tx.add_comment(node, None, 1, "ann", "Milk?"));
    let mine = mine.unwrap();
    let next = binc::comments::CommentId::new(mine.index() + 1);
    let answer = Operation::AddComment {
        id: next,
        node,
        parent: Some(mine),
        time: 2,
        author: "bob".to_string(),
        text: "Oat".to_string(),
    };
    theirs(&mut doc, answer);
    // The answer stays, and so does the node with it
    doc.undo();
    assert!(doc.nodes.comment(mine).unwrap().is_removed);
    assert_eq!(doc.nodes.discussions(node).len(), 2);
    doc.undo();
    assert!(doc.nodes.exists(node));
    doc.redo();
    assert!(!doc.nodes.comment(mine).unwrap().is_removed);

    // A text that somebody else has changed
    doc.transact(|tx| tx.set_comment_text(mine, 3, "mine"))
        .unwrap();
    let text = "theirs".to_string();
    let set = Operation::SetCommentText {
        id: mine,
        time: 4,
        text,
    };
    theirs(&mut doc, set);
    doc.undo();
    doc.undo();
    let comment = doc.nodes.comment(mine).unwrap();
    assert_eq!(
        (comment.text.as_str(), comment.is_removed),
        ("theirs", false)
    );

    // Also while the comment was removed
    let id = doc.transact(|tx| tx.add_comment(node, None, 1, "ann", "Tea?"));
    let id = id.unwrap();
    doc.undo();
    let text = "theirs".to_string();
    theirs(&mut doc, Operation::SetCommentText { id, time: 5, text });
    doc.redo();
    assert!(!doc.nodes.comment(id).unwrap().is_removed);
    doc.undo();
    assert!(!doc.nodes.comment(id).unwrap().is_removed);

    // A node with comments can be removed, and undo and redo go through the same states
    doc.transact(|tx| tx.remove_node(node)).unwrap();
    doc.undo();
    assert!(doc.nodes.exists(node));
    doc.redo();
    assert!(!doc.nodes.exists(node));
}

#[test]
fn a_snapshot_in_a_transaction() {
    let info = TransactionInfo::default();
    let snapshot = Operation::Snapshot { info: info.clone() };
    let transaction = Operation::Transaction { count: 1, info };
    let result = Journal::from_operations(vec![transaction, snapshot.clone()]);
    let reason = InvalidOperation::SnapshotInTransaction;
    let problem = Problem::Invalid {
        revision: 2,
        reason,
    };
    assert!(matches!(result.err(), Some(Error::Damaged(p)) if p == problem));
    let result = Document::default().transact(|tx| tx.apply(snapshot));
    assert!(matches!(
        result,
        Err(Error::Invalid(InvalidOperation::NotAnEdit))
    ));
}

#[test]
fn transactions_without_edits_are_not_undone() {
    let (mut doc, ids) = document_with_root_children(1);
    let info = TransactionInfo {
        message: "nothing".to_string(),
        ..Default::default()
    };
    doc.transact(|tx| tx.set_name(ids[0], "a")).unwrap();
    doc.transact_with(info, |_| Ok(())).unwrap();
    doc.undo();
    assert_eq!(names(&doc), [None]);
    doc.redo();
    assert_eq!(names(&doc), [Some("a")]);
}

// ---- Editing

#[test]
fn undo_and_redo_whole_transactions() {
    let (mut doc, ids) = document_with_root_children(3);
    doc.transact(|tx| {
        tx.set_name(ids[0], "a")?;
        tx.remove_node(ids[1])
    })
    .unwrap();
    let after = tree(&doc);

    doc.undo();
    assert_eq!(doc.find_roots(), &ids);
    assert!(doc.can_redo());
    // What was undone is not saved
    assert_eq!(load(&save(&doc)).0.find_roots(), &ids);

    doc.redo();
    assert_eq!(tree(&doc), after);
    assert!(!doc.can_redo());

    doc.undo();
    doc.undo();
    assert!(!doc.can_undo());
    doc.undo();
    assert_eq!(doc.revision(), 0);
}

#[test]
fn failed_transaction_changes_nothing() {
    let (mut doc, ids) = document_with_root_children(2);
    let before = (tree(&doc), save(&doc));
    let result = doc.transact(|tx| {
        tx.set_type(ids[0], "note")?;
        tx.remove_node(ids[1])?;
        tx.set_name(ids[1], "gone")
    });
    let reason = InvalidOperation::NodeNotFound(ids[1]);
    assert!(matches!(result, Err(Error::Invalid(r)) if r == reason));
    assert_eq!((tree(&doc), save(&doc)), before);
    assert_eq!(doc.nodes.type_names.len(), 0);
}

#[test]
fn consecutive_moves_are_merged() {
    let (mut doc, ids) = document_with_root_children(4);
    let before = doc.num_operations();
    for index in [3, 1] {
        doc.transact(|tx| tx.move_node(ids[0], ROOT, index))
            .unwrap();
    }
    assert_eq!(doc.num_operations(), before + 1);
    assert_eq!(doc.find_roots(), &[ids[1], ids[0], ids[2], ids[3]]);
    assert_eq!(load(&save(&doc)).0.find_roots(), doc.find_roots());
}

/// Merging would otherwise change a transaction after the fact
#[test]
fn edits_are_not_merged_into_a_transaction() {
    let (mut doc, ids) = document_with_root_children(1);
    doc.transact(|tx| {
        tx.set_type(ids[0], "note")?;
        tx.set_name(ids[0], "a")
    })
    .unwrap();
    doc.transact(|tx| tx.set_name(ids[0], "b")).unwrap();
    doc.undo();
    assert_eq!(tree(&doc), ["1 note a"]);
}

/// Type id 0 is reserved for the undefined type, so it can't be given a name
#[test]
fn named_types_do_not_use_the_undefined_type() {
    let (mut doc, ids) = document_with_root_children(2);
    doc.transact(|tx| {
        tx.set_type(ids[0], "note")?;
        tx.set_type(ids[1], "note")
    })
    .unwrap();
    assert_eq!(doc.nodes.type_names.get(1), Some("note"));
    assert_eq!(tree(&doc), ["1 note -", "2 note -"]);
}

#[test]
fn append_is_all_or_nothing() {
    let (mut doc, _) = document_with_root_children(1);
    let before = save(&doc);
    // The second operation adds a node that exists
    assert!(
        doc.append_operations(&from_hex("fe0402000000 fe0401000000"))
            .is_err()
    );
    assert!(
        doc.append_operations(&from_hex("fe0402000000 fe04"))
            .is_err()
    );
    assert_eq!(save(&doc), before);

    doc.append_operations(&from_hex("fe0402000000")).unwrap();
    assert_eq!(doc.find_roots(), &[2, 1].map(NodeId::new));
}

#[test]
fn document_id() {
    let (mut doc, _) = document_with_root_children(1);
    assert_eq!(doc.id(), None);
    let id = doc.get_or_assign_id().unwrap();
    assert_eq!(doc.get_or_assign_id().unwrap(), id);
    assert_eq!(load(&save(&doc)).0.id(), Some(id));
    // A copy with the id as text, as it was stored at first
    let mut old = load(&save(&doc)).0;
    old.transact(|tx| tx.set_string(NodeId::ROOT_NODE, "binc.id", &id.to_string()))
        .unwrap();
    old.add_checkpoint();
    assert_eq!(old.id(), None);
    let repaired = repair(&mut &save(&old)[..]).unwrap();
    assert_eq!(repaired.document.id(), Some(id));
    assert_eq!(repaired.changes.len(), 1, "{:?}", repaired.changes);
    assert_ne!(doc.assign_new_id().unwrap(), id);
}

#[test]
fn journal_needs_whole_transactions() {
    let info = TransactionInfo::default();
    let operations = vec![Operation::Transaction { count: 1, info }];
    assert!(Journal::from_operations(operations).is_err());
}

/// An edit after a sync is a new operation, and undo of a synced edit is one as well
#[test]
fn edits_and_undo_after_sync() {
    let mut doc = Document::default();
    let node = doc
        .transact(|tx| tx.add_node("", NodeId::ROOT_NODE))
        .unwrap();
    let rename = |doc: &mut Document, name: &str| doc.transact(|tx| tx.set_name(node, name));
    let name = |doc: &Document| doc.nodes.get(node).unwrap().name.clone();
    rename(&mut doc, "a").unwrap();
    doc.mark_synced();
    assert!(!doc.can_undo());

    let start = doc.num_operations();
    rename(&mut doc, "b").unwrap();
    rename(&mut doc, "bc").unwrap();
    assert_eq!(doc.num_operations(), start + 1);
    doc.mark_synced();
    rename(&mut doc, "bcd").unwrap();
    assert_eq!(doc.num_operations(), start + 2);

    doc.undo();
    assert_eq!(name(&doc).as_deref(), Some("bc"));
    doc.undo();
    assert_eq!(name(&doc).as_deref(), Some("a"));
    assert!(!doc.can_undo());
    assert_eq!(doc.num_operations(), start + 4);
    doc.redo();
    assert_eq!(name(&doc).as_deref(), Some("bc"));
    rename(&mut doc, "x").unwrap();
    assert!(!doc.can_redo());
    doc.undo();
    assert_eq!(name(&doc).as_deref(), Some("bc"));
}

/// Undo of a new attribute rebuilds the node, but must keep what others did in the meantime
#[test]
fn undo_keeps_changes_of_others() {
    let mut doc = Document::default();
    let (parent, child) = doc
        .transact(|tx| {
            let parent = tx.add_node("list", NodeId::ROOT_NODE)?;
            Ok((parent, tx.add_node("item", parent)?))
        })
        .unwrap();
    doc.mark_synced();
    doc.transact(|tx| tx.set_string(parent, "note", "mine"))
        .unwrap();

    let mut theirs = vec![];
    let name = "theirs".to_string();
    Operation::SetName { node: child, name }
        .write(&mut theirs)
        .unwrap();
    doc.append_operations(&theirs).unwrap();

    doc.undo();
    assert_eq!(doc.string_attribute(parent, "note"), None);
    assert_eq!(doc.nodes.get(parent).unwrap().children, [child]);
    let name = doc.nodes.get(child).unwrap().get_name();
    assert_eq!(name, Some("theirs"));
    doc.redo();
    assert_eq!(doc.string_attribute(parent, "note"), Some("mine"));

    // Undo skips an edit of a node that someone else removed
    let mut theirs = vec![];
    Operation::RemoveNode { id: parent }
        .write(&mut theirs)
        .unwrap();
    doc.append_operations(&theirs).unwrap();
    let length = doc.num_operations();
    doc.undo();
    assert_eq!(doc.num_operations(), length);
    assert!(!doc.can_undo());
}

/// Two people work on one document. Undo reverses what one did, except where the other has changed it since.
#[test]
fn undo_skips_what_others_changed_later() {
    type Edit = fn(&mut binc::transaction::Transaction) -> Result<(), binc::error::Error>;
    const LIST: NodeId = NodeId::new(1);
    const ITEM: NodeId = NodeId::new(2);
    const OTHER: NodeId = NodeId::new(5);
    let start = || {
        let mut doc = Document::default();
        doc.transact(|tx| {
            for name in ["list", "a", "b", "c", "other list"] {
                let parent = if name.contains("list") {
                    NodeId::ROOT_NODE
                } else {
                    LIST
                };
                let node = tx.add_node("", parent)?;
                tx.set_name(node, name)?;
            }
            tx.set_string(ITEM, "color", "red")?;
            tx.set_tag(ITEM, "old")
        })
        .unwrap();
        doc.mark_synced();
        doc
    };
    let state = |doc: &Document| {
        let node = |n: &binc::node_store::Node| {
            let mut tags = n.tags.clone();
            tags.sort();
            let attributes: Vec<_> = n.attributes.iter().map(|a| a.value.to_string()).collect();
            format!(
                "{} {:?} {:?} {tags:?} {attributes:?}",
                n.id, n.name, n.children
            )
        };
        doc.nodes.nodes().map(node).collect::<Vec<_>>()
    };

    // (mine, theirs, what should be left after undoing mine, made in a document without mine)
    let cases: [(Edit, Edit, Edit); 12] = [
        (
            |tx| tx.set_name(ITEM, "mine"),
            |tx| tx.set_name(ITEM, "theirs"),
            |tx| tx.set_name(ITEM, "theirs"),
        ),
        // Only a part of the transaction can be undone
        (
            |tx| {
                tx.set_name(ITEM, "mine")?;
                tx.set_string(ITEM, "color", "blue")
            },
            |tx| tx.set_name(ITEM, "theirs"),
            |tx| tx.set_name(ITEM, "theirs"),
        ),
        (
            |tx| tx.set_string(ITEM, "color", "blue"),
            |tx| tx.set_string(ITEM, "color", "green"),
            |tx| tx.set_string(ITEM, "color", "green"),
        ),
        (
            |tx| tx.set_string(ITEM, "size", "small"),
            |tx| tx.set_string(ITEM, "size", "large"),
            |tx| tx.set_string(ITEM, "size", "large"),
        ),
        // Moved by both
        (
            |tx| tx.move_node(ITEM, NodeId::ROOT_NODE, 0),
            |tx| tx.move_node(ITEM, OTHER, 0),
            |tx| tx.move_node(ITEM, OTHER, 0),
        ),
        // Back to where it was relative to its siblings, not to the old index
        (
            |tx| tx.move_node(NodeId::new(3), OTHER, 0),
            |tx| {
                let new = tx.insert_node("", LIST, 0)?;
                tx.set_name(new, "theirs")
            },
            |tx| {
                let new = tx.insert_node("", LIST, 0)?;
                tx.set_name(new, "theirs")
            },
        ),
        // The place that it was moved from is gone, so it stays
        (
            |tx| tx.move_node(ITEM, OTHER, 0),
            |tx| tx.remove_node(LIST),
            |tx| {
                tx.move_node(ITEM, OTHER, 0)?;
                tx.remove_node(LIST)
            },
        ),
        // Something of theirs is in the new node
        (
            |tx| tx.insert_node("", LIST, 0).map(|_| ()),
            |tx| tx.move_node(ITEM, NodeId::new(6), 0),
            |tx| {
                let new = tx.insert_node("", LIST, 0)?;
                tx.move_node(ITEM, new, 0)
            },
        ),
        (
            |tx| tx.insert_node("", LIST, 0).map(|_| ()),
            |tx| tx.set_name(NodeId::new(6), "theirs"),
            |tx| {
                let new = tx.insert_node("", LIST, 0)?;
                tx.set_name(new, "theirs")
            },
        ),
        // Where a removed node was, relative to its siblings
        (
            |tx| tx.remove_node(NodeId::new(3)),
            |tx| tx.remove_node(ITEM),
            |tx| tx.remove_node(ITEM),
        ),
        (
            |tx| tx.set_tag(ITEM, "new"),
            |tx| tx.set_tag(ITEM, "theirs"),
            |tx| {
                tx.tag_id("new")?;
                tx.set_tag(ITEM, "theirs")
            },
        ),
        (
            |tx| tx.remove_tag(ITEM, "old"),
            |tx| tx.set_tag(ITEM, "theirs"),
            |tx| tx.set_tag(ITEM, "theirs"),
        ),
    ];
    for (i, (mine, theirs, expected)) in cases.into_iter().enumerate() {
        let mut doc = start();
        doc.transact(mine).unwrap();
        let mut other =
            Document::new(Journal::from_operations(doc.journal.operations().to_vec()).unwrap())
                .unwrap();
        other.mark_synced();
        let length = other.num_operations();
        other.transact(theirs).unwrap();
        let mut bytes = vec![];
        let journal = &other.journal;
        journal
            .write_operations(length..journal.len(), &mut bytes)
            .unwrap();
        doc.append_operations(&bytes).unwrap();
        doc.undo();

        let mut result = start();
        result.transact(expected).unwrap();
        assert_eq!(state(&doc), state(&result), "case {i}");
    }
}

/// Also of the root, and only as long as nobody else has set it since
#[test]
fn undo_of_a_new_attribute_removes_it() {
    let mut doc = Document::default();
    let node = doc
        .transact(|tx| tx.add_node("", NodeId::ROOT_NODE))
        .unwrap();
    doc.mark_synced();
    for id in [NodeId::ROOT_NODE, node] {
        doc.transact(|tx| tx.set_string(id, "color", "red"))
            .unwrap();
        let count = doc.num_operations();
        doc.undo();
        assert_eq!(doc.string_attribute(id, "color"), None);
        let added = &doc.journal.operations()[count..];
        let removes = |o: &Operation| matches!(o, Operation::RemoveAttribute { .. });
        assert_eq!(added.iter().filter(|o| removes(o)).count(), 1);
        assert!(added.len() <= 2, "{added:?}");
        doc.redo();
        assert_eq!(doc.string_attribute(id, "color"), Some("red"));
        doc.transact(|tx| tx.remove_attribute(id, "color")).unwrap();
        assert_eq!(doc.string_attribute(id, "color"), None);
        doc.undo();
        assert_eq!(doc.string_attribute(id, "color"), Some("red"));
    }
    // Nothing is written if there is nothing to remove
    let count = doc.num_operations();
    doc.transact(|tx| {
        tx.remove_attribute(node, "unknown")?;
        tx.set_string(node, "size", "x")?;
        tx.remove_attribute(node, "size")?;
        tx.remove_attribute(node, "size")
    })
    .unwrap();
    let removed = doc.journal.operations()[count..].iter();
    let removed = removed.filter(|o| matches!(o, Operation::RemoveAttribute { .. }));
    assert_eq!(removed.count(), 1);
}

#[test]
fn a_tag_is_set_only_once() {
    let mut doc = Document::default();
    doc.mark_synced();
    let root = NodeId::ROOT_NODE;
    doc.transact(|tx| tx.set_tag(root, "a")).unwrap();
    doc.transact(|tx| tx.set_tag(root, "a")).unwrap();
    assert_eq!(doc.nodes.root().tags.len(), 1);
    // The second time changed nothing, so there is nothing to undo but the first
    doc.undo();
    assert!(doc.nodes.root().tags.is_empty());
}

/// An id can be on a node without having a name. Nothing new gets it, or it would replace that value (SP5).
#[test]
fn ids_without_names_are_used() {
    let mut doc = Document::default();
    let node = NodeId::ROOT_NODE;
    let set = |attribute| Operation::SetAttribute {
        node,
        attribute,
        value: AttributeValue::Bool(true),
    };
    doc.apply(set(0)).unwrap();
    doc.apply(set(7)).unwrap();
    doc.apply(Operation::SetTag { node, tag: 4 }).unwrap();
    doc.apply(Operation::SetType { node, type_id: 3 }).unwrap();
    let ids = |doc: &mut Document| {
        let make =
            |tx: &mut Transaction| Ok((tx.attribute_id("a")?, tx.tag_id("t")?, tx.type_id("x")?));
        let ids = doc.transact(make).unwrap();
        doc.undo();
        ids
    };
    assert_eq!(ids(&mut doc), (8, 5, 4));
    // Undo gives the same as reading the file
    assert_eq!(ids(&mut doc), (8, 5, 4));
    let mut read = Document::read(&mut save(&doc).as_slice()).unwrap();
    assert_eq!(ids(&mut read), (8, 5, 4));
    // Also if the attribute is gone, or an edit failed
    let attribute = 9;
    let (set, remove) = (
        set(attribute),
        Operation::RemoveAttribute { node, attribute },
    );
    doc.apply(set.clone()).unwrap();
    doc.apply(remove).unwrap();
    assert_eq!(ids(&mut doc).0, 10);
    let fails = |tx: &mut Transaction| {
        tx.apply(Operation::SetTag { node, tag: 20 })?;
        tx.apply(Operation::SetTag {
            node: NodeId::new(99),
            tag: 0,
        })
    };
    assert!(doc.transact(fails).is_err());
    assert_eq!(ids(&mut doc), (10, 5, 4));
    // Moving text can make an attribute
    let text = |attribute| TextId::attribute(node, attribute);
    doc.apply(Operation::SetAttribute {
        node,
        attribute: 1,
        value: AttributeValue::String("text".into()),
    })
    .unwrap();
    doc.apply(Operation::MoveText {
        from: text(1),
        start: 0,
        length: 4,
        to: text(12),
        at: 0,
    })
    .unwrap();
    assert_eq!(ids(&mut doc).0, 13);

    // An edit replaces the one before it only if no id is forgotten that way
    let set_type = |type_id| Operation::SetType { node, type_id };
    let length = doc.journal.len();
    doc.apply(set_type(6)).unwrap();
    doc.apply(set_type(7)).unwrap();
    assert_eq!(doc.journal.len(), length + 1);
    doc.apply(set_type(0)).unwrap();
    assert_eq!(doc.journal.len(), length + 2);
    let mut read = Document::read(&mut save(&doc).as_slice()).unwrap();
    assert_eq!((ids(&mut doc).2, ids(&mut read).2), (8, 8));
}

/// What can't be read because of an unknown operation is not damaged, and isn't left out of a repaired file (SP8)
#[test]
fn newer_files_are_not_damaged() {
    let unknown = |operation| {
        let data = vec![];
        Operation::UnknownOperation { operation, data }
    };
    let node = NodeId::new(5);
    let name = || Operation::SetName {
        node,
        name: "a".into(),
    };
    let encode = |operations: &[Operation]| {
        let mut bytes = HEADER.to_vec();
        operations.iter().for_each(|o| o.write(&mut bytes).unwrap());
        bytes
    };
    // An unknown edit, and a name for a node that it may have added
    let bytes = encode(&[unknown(50), name()]);
    let (doc, problem) = load(&bytes);
    assert!(
        matches!(
            problem,
            Some(Problem::NeedsNewerVersion { revision: 2, .. })
        ),
        "{problem:?}"
    );
    assert_eq!((doc.revision(), doc.is_complete()), (1, false));
    assert!(rescue(&mut bytes.as_slice()).is_err());
    assert!(problem.unwrap().to_string().contains("newer version"));

    // This one changes no node, so it can't be the reason
    let (_, problem) = load(&encode(&[unknown(180), name()]));
    assert!(matches!(
        problem,
        Some(Problem::Invalid { revision: 2, .. })
    ));
    // And this can't be read in any version
    let mut bytes = encode(&[unknown(50)]);
    bytes.extend(encode(&[name()])[HEADER.len()..].iter());
    let end = bytes.len();
    bytes[end - 1] = 0xFF;
    assert!(matches!(
        load(&bytes).1,
        Some(Problem::Invalid { revision: 2, .. })
    ));
}
