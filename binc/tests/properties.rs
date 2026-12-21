//! Property tests for the codec and for replaying journals.

use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::journal::Journal;
use binc::network_protocol::{NetworkRequest, NetworkResponse, RemotePath};
use binc::node_id::NodeId;
use binc::operation::Operation;
use proptest::collection::vec;
use proptest::prelude::*;

/// Mixes small numbers with the full range, so that every varint size is exercised.
fn number() -> impl Strategy<Value = usize> {
    prop_oneof![
        0..300usize,
        0..100_000usize,
        0..20_000_000usize,
        any::<u32>().prop_map(|n| n as usize)
    ]
}

fn node_id() -> impl Strategy<Value = NodeId> {
    (1..u32::MAX as usize).prop_map(NodeId::new)
}

fn attribute_value() -> impl Strategy<Value = AttributeValue> {
    prop_oneof![
        any::<String>().prop_map(AttributeValue::String),
        any::<bool>().prop_map(AttributeValue::Bool),
        any::<[u8; 16]>().prop_map(|b| AttributeValue::Uuid(uuid::Uuid::from_bytes(b))),
        any::<u8>().prop_map(AttributeValue::U8),
        any::<u16>().prop_map(AttributeValue::U16),
        any::<[u8; 3]>().prop_map(AttributeValue::U24),
        any::<u32>().prop_map(AttributeValue::U32),
        any::<u64>().prop_map(AttributeValue::U64),
        any::<i8>().prop_map(AttributeValue::I8),
        any::<i16>().prop_map(AttributeValue::I16),
        any::<[u8; 3]>().prop_map(AttributeValue::I24),
        any::<i32>().prop_map(AttributeValue::I32),
        any::<i64>().prop_map(AttributeValue::I64),
        any::<f32>().prop_map(AttributeValue::F32),
        any::<f64>().prop_map(AttributeValue::F64),
    ]
}

/// Any operation that can be encoded, whether or not it makes sense in a document.
fn operation() -> impl Strategy<Value = Operation> {
    let text = any::<String>;
    prop_oneof![
        (node_id(), number(), node_id(), number()).prop_map(
            |(id, node_type, parent, index_in_parent)| Operation::AddNode {
                id,
                node_type,
                parent,
                index_in_parent
            }
        ),
        (node_id(), node_id(), number()).prop_map(|(id, new_parent, index_in_new_parent)| {
            Operation::MoveNode {
                id,
                new_parent,
                index_in_new_parent,
            }
        }),
        node_id().prop_map(|id| Operation::RemoveNode { id }),
        (node_id(), number()).prop_map(|(node, type_id)| Operation::SetType { node, type_id }),
        (number(), text()).prop_map(|(id, name)| Operation::DefineTypeName { id, name }),
        (node_id(), text()).prop_map(|(node, name)| Operation::SetName { node, name }),
        (number(), text()).prop_map(|(id, name)| Operation::DefineAttributeName { id, name }),
        (node_id(), number(), attribute_value()).prop_map(|(node, attribute, value)| {
            Operation::SetAttribute {
                node,
                attribute,
                value,
            }
        }),
        (number(), text()).prop_map(|(id, name)| Operation::DefineTagName { id, name }),
        (node_id(), number()).prop_map(|(node, tag)| Operation::SetTag { node, tag }),
        (node_id(), number()).prop_map(|(node, tag)| Operation::RemoveTag { node, tag }),
        (text(), text()).prop_map(|(author, message)| Operation::Snapshot { author, message }),
        vec(any::<u8>(), 0..64).prop_map(|data| Operation::Checksum { data }),
        (node_id(), text(), text(), number()).prop_map(|(node, comment, author, response_to)| {
            Operation::AddComment {
                node,
                comment,
                author,
                response_to,
            }
        }),
        // Ids from 0x1000 are not assigned to any operation
        (0x1000..u64::from(u32::MAX), vec(any::<u8>(), 0..64))
            .prop_map(|(operation, data)| Operation::UnknownOperation { operation, data }),
    ]
}

/// An edit that is turned into a valid operation for the current state of a document.
#[derive(Debug, Clone)]
enum Edit {
    Add(usize, usize),
    Move(usize, usize, usize),
    Remove(usize),
    SetType(usize, usize),
    SetName(usize, String),
    SetAttribute(usize, usize, AttributeValue),
    SetTag(usize, usize),
    RemoveTag(usize, usize),
    Comment(usize, String),
    DefineAttribute(usize, String),
    Undo,
    Redo,
}

fn edit() -> impl Strategy<Value = Edit> {
    let n = any::<usize>;
    // A few targets only, so that consecutive edits often hit the same node and get coalesced
    let few = || 0..3usize;
    prop_oneof![
        4 => (n(), n()).prop_map(|(a, b)| Edit::Add(a, b)),
        4 => (few(), n(), n()).prop_map(|(a, b, c)| Edit::Move(a, b, c)),
        1 => n().prop_map(Edit::Remove),
        2 => (few(), few()).prop_map(|(a, b)| Edit::SetType(a, b)),
        2 => (few(), "[a-c]{0,2}").prop_map(|(a, b)| Edit::SetName(a, b)),
        2 => (few(), few(), attribute_value()).prop_map(|(a, b, c)| Edit::SetAttribute(a, b, c)),
        1 => (few(), few()).prop_map(|(a, b)| Edit::SetTag(a, b)),
        1 => (few(), few()).prop_map(|(a, b)| Edit::RemoveTag(a, b)),
        1 => (few(), "[a-c]{0,2}").prop_map(|(a, b)| Edit::Comment(a, b)),
        1 => (few(), "[a-c]{1,2}").prop_map(|(a, b)| Edit::DefineAttribute(a, b)),
        1 => Just(Edit::Undo),
        1 => Just(Edit::Redo),
    ]
}

fn is_in_subtree(doc: &Document, mut node: NodeId, root: NodeId) -> bool {
    while node.exists() {
        if node == root {
            return true;
        }
        node = doc.nodes.get(node).unwrap().parent;
    }
    false
}

fn apply_edit(doc: &mut Document, edit: Edit) {
    match edit {
        Edit::Undo => return doc.undo(),
        Edit::Redo => return doc.redo(),
        _ => {}
    }

    let nodes: Vec<NodeId> = doc
        .nodes
        .nodes()
        .iter()
        .map(|n| n.id)
        .filter(|id| id.exists() && !id.is_root())
        .collect();
    let pick = |n: usize| nodes.get(n % nodes.len().max(1)).copied();
    let pick_parent = |n: usize| match n % (nodes.len() + 1) {
        0 => NodeId::ROOT_NODE,
        i => nodes[i - 1],
    };
    let child_count = |id: NodeId| doc.nodes.get(id).unwrap().children.len();

    let operation = match edit {
        Edit::Add(parent, index) => {
            let parent = pick_parent(parent);
            let index_in_parent = index % (child_count(parent) + 1);
            let id = doc.next_id();
            Some(Operation::AddNode {
                id,
                node_type: 0,
                parent,
                index_in_parent,
            })
        }
        Edit::Move(node, parent, index) => {
            let new_parent = pick_parent(parent);
            pick(node)
                .filter(|id| !is_in_subtree(doc, new_parent, *id))
                .map(|id| Operation::MoveNode {
                    id,
                    new_parent,
                    index_in_new_parent: index % (child_count(new_parent) + 1),
                })
        }
        Edit::Remove(node) => pick(node).map(|id| Operation::RemoveNode { id }),
        Edit::SetType(node, type_id) => pick(node).map(|node| Operation::SetType { node, type_id }),
        Edit::SetName(node, name) => pick(node).map(|node| Operation::SetName { node, name }),
        Edit::SetAttribute(node, attribute, value) => {
            pick(node).map(|node| Operation::SetAttribute {
                node,
                attribute,
                value,
            })
        }
        Edit::SetTag(node, tag) => pick(node).map(|node| Operation::SetTag { node, tag }),
        Edit::RemoveTag(node, tag) => pick(node).map(|node| Operation::RemoveTag { node, tag }),
        Edit::Comment(node, comment) => pick(node).map(|node| Operation::AddComment {
            node,
            comment,
            author: "me".to_string(),
            response_to: 0,
        }),
        Edit::DefineAttribute(id, name) => Some(Operation::DefineAttributeName { id, name }),
        Edit::Undo | Edit::Redo => unreachable!(),
    };
    if let Some(operation) = operation {
        doc.add_and_apply(operation);
    }
}

/// Text dump of everything reachable from the root, for comparing documents.
fn dump(doc: &Document) -> String {
    fn dump_node(doc: &Document, id: NodeId, depth: usize, out: &mut String) {
        let n = doc.nodes.get(id).unwrap();
        out.push_str(&format!(
            "{:depth$}{} {:?} {:?} {:?} {:?} {:?}\n",
            "", n.id, n.type_id, n.name, n.attributes, n.tags, n.comments
        ));
        for child in &n.children {
            assert_eq!(doc.nodes.get(*child).unwrap().parent, id);
            dump_node(doc, *child, depth + 1, out);
        }
    }

    let mut out = format!(
        "{:?} {:?} {:?}\n",
        doc.nodes.type_names.names, doc.nodes.attribute_names.names, doc.nodes.tag_names.names
    );
    dump_node(doc, NodeId::ROOT_NODE, 0, &mut out);
    out
}

fn write_journal(journal: &Journal) -> Vec<u8> {
    let mut buf = vec![];
    journal.write(&mut buf).unwrap();
    buf
}

proptest! {
    #[test]
    fn journal_round_trips(operations in vec(operation(), 0..20)) {
        let mut journal = Journal::new();
        journal.operations = operations;
        let bytes = write_journal(&journal);
        let copy = Journal::read(&mut bytes.as_slice()).unwrap();

        // Debug rather than PartialEq, because NaN is not equal to itself
        prop_assert_eq!(format!("{:?}", copy.operations), format!("{:?}", journal.operations));
        prop_assert_eq!(write_journal(&copy), bytes);
    }

    /// The cached state must always be what a reader gets from replaying the saved journal.
    /// This covers the coalescing in `Document::add_and_apply`.
    #[test]
    fn valid_edits_survive_save_and_reload(edits in vec(edit(), 0..60)) {
        let mut doc = Document::default();
        for edit in edits {
            apply_edit(&mut doc, edit);
        }
        while doc.can_redo() {
            doc.redo();
        }
        let bytes = write_journal(&doc.journal);
        let reloaded = Document::read(&mut bytes.as_slice()).unwrap();
        prop_assert_eq!(dump(&reloaded), dump(&doc));
    }

    #[test]
    fn requests_round_trip(from in any::<u64>(), to in any::<u64>(), path in any::<String>(), data in vec(any::<u8>(), 0..64)) {
        for request in [
            NetworkRequest::Disconnect,
            NetworkRequest::ListFiles { path: path.clone() },
            NetworkRequest::CreateFile { path: path.clone() },
            NetworkRequest::GetFileData { from, path: path.clone() },
            NetworkRequest::AppendFile { from, to, path: path.clone(), data: data.clone() },
        ] {
            let mut bytes = vec![];
            request.write(&mut bytes).unwrap();
            let mut r = bytes.as_slice();
            let copy = NetworkRequest::read(&mut r).unwrap();
            prop_assert_eq!(copy.to_string(), request.to_string());
            prop_assert!(r.is_empty());
        }
    }

    #[test]
    fn responses_round_trip(from in any::<u64>(), to in any::<u64>(), text in any::<String>(), data in vec(any::<u8>(), 0..64)) {
        for response in [
            NetworkResponse::ListFiles { files: vec![RemotePath::File(text.clone()), RemotePath::Directory(text.clone())] },
            NetworkResponse::CreateFile { result: Ok(()) },
            NetworkResponse::CreateFile { result: Err(text.clone()) },
            NetworkResponse::GetFileData { from, to, data: data.clone() },
            NetworkResponse::AppendFile { result: Ok(()) },
            NetworkResponse::AppendFile { result: Err(text.clone()) },
        ] {
            let mut bytes = vec![];
            response.write(&mut bytes).unwrap();
            let mut r = bytes.as_slice();
            let copy = NetworkResponse::read(&mut r).unwrap();
            prop_assert_eq!(copy.to_string(), response.to_string());
            prop_assert!(r.is_empty());
        }
    }

    /// Damaged input may be rejected, but must never panic.
    #[test]
    fn decoders_survive_random_bytes(bytes in vec(any::<u8>(), 0..200)) {
        let _ = NetworkRequest::read(&mut bytes.as_slice());
        let _ = NetworkResponse::read(&mut bytes.as_slice());
        let mut file = b"binc\0\0\0\x01".to_vec();
        file.extend(bytes);
        let _ = Journal::read(&mut file.as_slice());
    }
}
