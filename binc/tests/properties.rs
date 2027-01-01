//! Property tests for the codec and for replaying journals.

use binc::alias::{AliasMap, Origin};
use binc::array::{Array, Data, ElementType, Splice};
use binc::attributes::{AttributeValue, Image};
use binc::comments::CommentId;
use binc::document::Document;
use binc::dump::dump_tree;
use binc::error::Problem;
use binc::journal::Journal;
use binc::moved::Moved;
use binc::node_id::NodeId;
use binc::node_store::{FIRST_ALIAS, NodeStore};
use binc::operation::{Operation, TransactionInfo};
use binc::repair::{repair, rescue};
use binc::source::{Reference, Source};
use binc::summary::{LastChange, Summary};
use binc::text::{Field, Formats, Inherit, Text, TextId};
use binc::time::{Time, TimeKind};
use binc::unit::Unit;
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
        vec(any::<u8>(), 0..20).prop_map(AttributeValue::from),
        (0..6u64, vec(any::<u8>(), 0..20)).prop_map(|(format, data)| {
            let data = data.into();
            AttributeValue::Image(Image { format, data })
        }),
        array().prop_map(AttributeValue::Array),
        time().prop_map(AttributeValue::Time),
        reference(number(), node_id()).prop_map(AttributeValue::Reference),
        text(number(), format_value(number(), node_id())).prop_map(AttributeValue::Text),
    ]
}

/// What characters of a text can have as a format
fn format_value(
    source: impl Strategy<Value = usize>,
    node: impl Strategy<Value = NodeId>,
) -> impl Strategy<Value = AttributeValue> {
    prop_oneof![
        Just(AttributeValue::Bool(true)),
        any::<String>().prop_map(AttributeValue::String),
        any::<f32>().prop_map(AttributeValue::F32),
        time().prop_map(AttributeValue::Time),
        reference(source, node).prop_map(AttributeValue::Reference),
    ]
}

fn text(
    id: impl Strategy<Value = usize>,
    value: impl Strategy<Value = AttributeValue>,
) -> impl Strategy<Value = Text> {
    let part = ("[abé\n]{0,4}", vec((id, value), 0..3));
    vec(part, 0..4).prop_map(|parts| {
        let mut text = Text::new();
        for (part, values) in parts {
            let mut formats = Formats::default();
            for (id, value) in values {
                formats.set(id, Some(value));
            }
            text.push(&part, formats);
        }
        text
    })
}

/// Edits of a text, which are often valid
fn text_edit() -> impl Strategy<Value = Operation> {
    let node = || (0..4usize).prop_map(NodeId::new);
    let value = format_value(0..3usize, node());
    let inherit = prop::sample::select(vec![Inherit::None, Inherit::Before, Inherit::After]);
    let field = (0..3u64).prop_map(Field::from_number).boxed();
    let place = || (node(), field.clone(), 0..5usize, 0..3usize);
    let splice = (place(), "[abé\n]{0,3}", inherit).prop_map(
        |((node, field, start, remove), insert, inherit)| Operation::SpliceText {
            text: TextId { node, field },
            start,
            remove,
            insert,
            inherit,
        },
    );
    let format = (place(), 0..4usize, prop::option::of(value)).prop_map(
        |((node, field, start, length), format, value)| Operation::FormatText {
            text: TextId { node, field },
            start,
            length,
            format,
            value,
        },
    );
    let moves = (place(), place()).prop_map(|((node, field, start, length), other)| {
        let (other, other_field, at, _) = other;
        Operation::MoveText {
            from: TextId { node, field },
            start,
            length,
            to: TextId {
                node: other,
                field: other_field,
            },
            at,
        }
    });
    prop_oneof![2 => splice, 1 => format, 1 => moves]
}

/// Source 0 means that it is in the same document
fn reference(
    source: impl Strategy<Value = usize>,
    node: impl Strategy<Value = NodeId>,
) -> impl Strategy<Value = Reference> {
    (source, node, any::<String>()).prop_map(|(source, node, name)| Reference {
        source: (source != 0).then_some(source),
        node,
        name,
    })
}

fn set_source(
    id: impl Strategy<Value = usize>,
    document: impl Strategy<Value = u128>,
) -> impl Strategy<Value = Operation> {
    let text = any::<String>;
    (id, document, text(), text()).prop_map(|(id, document, name, address)| {
        let document = uuid::Uuid::from_u128(document);
        let source = Source {
            document,
            name,
            address,
        };
        Operation::SetSource { id, source }
    })
}

fn time() -> impl Strategy<Value = Time> {
    let value = prop_oneof![
        any::<i64>(),
        -62_135_596_800_000..253_402_300_800_000i64,
        -719_162..2_932_897i64,
        10_957..11_323i64,
    ];
    let zone = prop_oneof![3 => Just(String::new()), 1 => any::<String>()];
    (0..9u64, value, zone).prop_filter_map("not valid", |(kind, value, zone)| {
        Time::new(TimeKind::from_number(kind), value, &zone)
    })
}

/// A small array, so that operations on it are often valid
fn array() -> impl Strategy<Value = Array> {
    let element = prop_oneof![
        3 => Just(ElementType::U8),
        1 => Just(ElementType::F16),
        1 => Just(ElementType::U24),
        1 => Just(ElementType::I24),
        1 => Just(ElementType::I32),
    ];
    (element, vec(0..4usize, 1..4)).prop_flat_map(|(element, size)| {
        let length = size.iter().product::<usize>() * element.size();
        let bytes = prop_oneof![vec(any::<u8>(), length), Just(vec![0; length])];
        bytes.prop_map(move |bytes| Array::from_bytes(element, &size, &bytes).unwrap())
    })
}

/// Edits of an array that fit into some of those above
fn array_edit() -> impl Strategy<Value = Operation> {
    let node = || (0..4usize).prop_map(NodeId::new);
    let update = (node(), 0..2usize, array(), vec(0..3usize, 3)).prop_map(
        |(node, attribute, new, start)| Operation::UpdateArray {
            node,
            attribute,
            element: new.element(),
            start: start[..new.size().len()].to_vec(),
            size: new.size().to_vec(),
            data: Data::pack(&new),
        },
    );
    let splice = (node(), 0..2usize, array(), 0..3usize, 0..3usize, 0..3usize).prop_map(
        |(node, attribute, new, axis, start, remove)| {
            let axis = axis.min(new.size().len() - 1);
            Operation::SpliceArray {
                node,
                attribute,
                element: new.element(),
                splice: Splice {
                    axis,
                    start,
                    remove,
                    insert: new.size()[axis],
                    data: Data::pack(&new),
                },
            }
        },
    );
    prop_oneof![update, splice]
}

fn info() -> impl Strategy<Value = TransactionInfo> {
    let id = proptest::option::of(any::<[u8; 16]>());
    (id, any::<u64>(), any::<String>(), any::<String>()).prop_map(|(id, time, author, message)| {
        TransactionInfo {
            id: id.map(uuid::Uuid::from_bytes),
            time,
            author,
            message,
        }
    })
}

/// Edits of comments (SP14). An id for a parent that is 0 means that there is none.
fn comment_edit(
    id: impl Strategy<Value = usize> + 'static,
    node: impl Strategy<Value = NodeId> + 'static,
) -> impl Strategy<Value = Operation> {
    let text = any::<String>;
    let id = id.boxed();
    let comment = id.clone().prop_map(CommentId::new).boxed();
    let parent = id.prop_map(|id| (id != 0).then_some(CommentId::new(id)));
    let add = (comment.clone(), node, parent, any::<u64>(), text(), text());
    let add = add.prop_map(
        |(id, node, parent, time, author, text)| Operation::AddComment {
            id,
            node,
            parent,
            time,
            author,
            text,
        },
    );
    let set = (comment.clone(), any::<u64>(), text())
        .prop_map(|(id, time, text)| Operation::SetCommentText { id, time, text });
    let flags =
        (comment, any::<bool>(), any::<bool>()).prop_map(|(id, flag, is_remove)| match is_remove {
            true => Operation::RemoveComment {
                id,
                is_removed: flag,
            },
            false => Operation::ResolveComment {
                id,
                is_resolved: flag,
            },
        });
    prop_oneof![add, set, flags]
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
        set_source(number(), any::<u128>()),
        (node_id(), number())
            .prop_map(|(node, attribute)| Operation::RemoveAttribute { node, attribute }),
        (node_id(), number(), text(), any::<u8>()).prop_map(|(node, attribute, code, digits)| {
            Operation::SetUnit {
                node,
                attribute,
                unit: Unit::new(code, digits),
            }
        }),
        (node_id(), number()).prop_map(|(node, tag)| Operation::SetTag { node, tag }),
        (node_id(), number()).prop_map(|(node, tag)| Operation::RemoveTag { node, tag }),
        info().prop_map(|info| Operation::Snapshot { info }),
        any::<[u8; 32]>().prop_map(|hash| Operation::Checkpoint { hash }),
        (number(), info()).prop_map(|(count, info)| Operation::Transaction { count, info }),
        comment_edit(number(), node_id()),
        array_edit(),
        text_edit(),
        // Ids from 0x1000 are not assigned to any operation
        (0x1000..u64::from(u32::MAX), vec(any::<u8>(), 0..64))
            .prop_map(|(operation, data)| Operation::UnknownOperation { operation, data }),
    ]
}

/// An operation with small numbers, so that it is often valid in a document, and often almost valid.
fn likely_operation() -> impl Strategy<Value = Operation> {
    let node = || (0..8usize).prop_map(NodeId::new);
    let id = || 0..4usize;
    let name = || "[a-c]{0,2}";
    prop_oneof![
        8 => (1..12usize, id(), node(), 0..3usize).prop_map(|(id, node_type, parent, index_in_parent)| {
            Operation::AddNode { id: NodeId::new(id), node_type, parent, index_in_parent }
        }),
        6 => (node(), node(), 0..4usize).prop_map(|(id, new_parent, index_in_new_parent)| {
            Operation::MoveNode { id, new_parent, index_in_new_parent }
        }),
        1 => node().prop_map(|id| Operation::RemoveNode { id }),
        2 => (node(), id()).prop_map(|(node, type_id)| Operation::SetType { node, type_id }),
        2 => (node(), name()).prop_map(|(node, name)| Operation::SetName { node, name }),
        4 => array_edit(),
        3 => (node(), 0..2usize, array()).prop_map(|(node, attribute, value)| {
            Operation::SetAttribute { node, attribute, value: AttributeValue::Array(value) }
        }),
        6 => text_edit(),
        3 => (node(), 0..2usize, text(id(), format_value(0..3usize, node())))
            .prop_map(|(node, attribute, value)| {
                Operation::SetAttribute { node, attribute, value: AttributeValue::Text(value) }
            }),
        2 => (node(), id(), attribute_value())
            .prop_map(|(node, attribute, value)| Operation::SetAttribute { node, attribute, value }),
        1 => (id(), name()).prop_map(|(id, name)| Operation::DefineTypeName { id, name }),
        1 => (id(), name()).prop_map(|(id, name)| Operation::DefineAttributeName { id, name }),
        1 => (id(), name()).prop_map(|(id, name)| Operation::DefineTagName { id, name }),
        2 => set_source(id(), 0..5u128),
        3 => (node(), id(), reference(id(), node())).prop_map(|(node, attribute, reference)| {
            Operation::SetAttribute { node, attribute, value: reference.into() }
        }),
        1 => (node(), id())
            .prop_map(|(node, attribute)| Operation::RemoveAttribute { node, attribute }),
        3 => (node(), 0..2usize, name(), 0..3u8).prop_map(|(node, attribute, code, digits)| {
            Operation::SetUnit { node, attribute, unit: Unit::new(code, digits) }
        }),
        1 => (node(), id()).prop_map(|(node, tag)| Operation::SetTag { node, tag }),
        1 => (node(), id()).prop_map(|(node, tag)| Operation::RemoveTag { node, tag }),
        5 => comment_edit(0..5usize, node()),
        1 => operation(),
    ]
}

/// Change the ids and indexes of nodes, so that the operation is nearly always valid
fn fit(mut operation: Operation, doc: &Document) -> Operation {
    let ids: Vec<NodeId> = doc.nodes.nodes().map(|n| n.id).collect();
    let pick = |id: &mut NodeId| *id = ids[id.index() % ids.len()];
    let count = |id: NodeId| doc.nodes.get(id).unwrap().children.len();
    match &mut operation {
        Operation::AddNode {
            id,
            parent,
            index_in_parent,
            ..
        } => {
            *id = doc.nodes.next_node_id();
            pick(parent);
            *index_in_parent %= count(*parent) + 1;
        }
        Operation::MoveNode {
            id,
            new_parent,
            index_in_new_parent,
        } => {
            pick(id);
            pick(new_parent);
            *index_in_new_parent %= count(*new_parent).max(1);
        }
        Operation::RemoveNode { id } => pick(id),
        Operation::AddComment { id, node, .. } => {
            let last = doc.nodes.comments().next_back();
            *id = CommentId::new(last.map_or(0, |c| c.id.index()) + 1);
            pick(node);
        }
        Operation::SetName { node, .. }
        | Operation::SetType { node, .. }
        | Operation::SetAttribute { node, .. }
        | Operation::SetUnit { node, .. }
        | Operation::SetTag { node, .. } => pick(node),
        _ => {}
    }
    operation
}

/// Edits of what a summary has (SP15), also with the wrong kinds of values and swapped names
fn summary_edit() -> impl Strategy<Value = Operation> {
    let key = || 0..3usize;
    let name = prop::sample::select(vec!["binc.id", "binc.type", "other", ""]);
    let id = || any::<[u8; 16]>().prop_map(uuid::Uuid::from_bytes);
    let value = prop_oneof![
        2 => id().prop_map(AttributeValue::Uuid),
        // This is no id
        1 => id().prop_map(|id| AttributeValue::String(id.to_string())),
        2 => "[a-c]{0,2}".prop_map(AttributeValue::String),
        1 => attribute_value(),
    ];
    let node = (0..2usize).prop_map(NodeId::new);
    // Also of its name, and of numbers, where it isn't possible
    let splice =
        (0..5u64, 0..4usize, 0..3usize, "[abé]{0,2}").prop_map(|(field, start, remove, insert)| {
            Operation::SpliceText {
                text: TextId {
                    node: NodeId::ROOT_NODE,
                    field: Field::from_number(field),
                },
                start,
                remove,
                insert,
                inherit: Inherit::None,
            }
        });
    prop_oneof![2 => splice,
        2 => (key(), name).prop_map(|(id, name)| {
            Operation::DefineAttributeName { id, name: name.to_string() }
        }),
        4 => (node, key(), value).prop_map(|(node, attribute, value)| {
            Operation::SetAttribute { node, attribute, value }
        }),
        1 => key().prop_map(|attribute| {
            Operation::RemoveAttribute { node: NodeId::ROOT_NODE, attribute }
        }),
    ]
}

#[derive(Debug, Clone)]
enum Edit {
    Apply(Operation),
    /// With `fail`, the transaction is given up after its operations have been applied
    Transact {
        operations: Vec<Operation>,
        info: TransactionInfo,
        fail: bool,
    },
    Checkpoint,
    Snapshot(TransactionInfo),
    Undo,
    Redo,
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        12 => likely_operation().prop_map(Edit::Apply),
        3 => (vec(likely_operation(), 0..5), info(), any::<bool>())
            .prop_map(|(operations, info, fail)| Edit::Transact { operations, info, fail }),
        1 => Just(Edit::Checkpoint),
        1 => info().prop_map(Edit::Snapshot),
        2 => Just(Edit::Undo),
        1 => Just(Edit::Redo),
    ]
}

/// Returns whether the document may have changed
fn apply_edit(doc: &mut Document, edit: Edit) -> bool {
    match edit {
        Edit::Apply(operation) => doc.apply(operation).is_ok(),
        Edit::Transact {
            operations,
            info,
            fail,
        } => {
            let result = doc.transact_with(info, |tx| {
                for operation in operations {
                    tx.apply(operation)?;
                }
                match fail {
                    true => Err(Problem::Torn.into()),
                    false => Ok(()),
                }
            });
            result.is_ok()
        }
        Edit::Checkpoint => {
            doc.add_checkpoint();
            true
        }
        Edit::Snapshot(info) => doc.add_snapshot(info).is_ok(),
        Edit::Undo => {
            doc.undo();
            true
        }
        Edit::Redo => {
            doc.redo();
            true
        }
    }
}

fn save(doc: &Document) -> Vec<u8> {
    let mut bytes = vec![];
    doc.write(&mut bytes).unwrap();
    bytes
}

/// Text dump of everything reachable from the root, for comparing documents.
fn dump(doc: &Document) -> String {
    fn dump_node(doc: &Document, id: NodeId, depth: usize, out: &mut String) {
        let n = doc.nodes.get(id).unwrap();
        // Undo adds them again at the end, but their order means nothing
        let mut attributes: Vec<_> = n.attributes.iter().collect();
        attributes.sort_by_key(|a| a.key);
        let mut tags = n.tags.clone();
        tags.sort();
        out.push_str(&format!(
            "{:depth$}{} {:?} {:?} {:?} {:?}\n",
            "", n.id, n.type_id, n.name, attributes, tags
        ));
        for child in &n.children {
            assert_eq!(doc.nodes.get(*child).unwrap().parent, Some(id));
            dump_node(doc, *child, depth + 1, out);
        }
    }

    let mut out = format!(
        "{:?} {:?} {:?} {:?}\n",
        doc.nodes.type_names,
        doc.nodes.attribute_names,
        doc.nodes.tag_names,
        doc.nodes.sources().collect::<Vec<_>>()
    );
    dump_node(doc, NodeId::ROOT_NODE, 0, &mut out);
    for comment in doc.nodes.comments() {
        out.push_str(&format!("{comment:?}\n"));
    }
    out
}

/// Without what stays after undo: names and sources, and comments that are marked as removed
fn state(doc: &Document) -> String {
    let dump = dump(doc);
    let lines = dump
        .lines()
        .skip(1)
        .filter(|l| !l.contains("is_removed: true"));
    lines.collect::<Vec<_>>().join("\n")
}

/// Give comments that are added an id that was never used, and the others one that exists. Returns false if the
/// operation is about a comment that doesn't exist in this document. `new` has those from the same transaction.
fn fit_comment(
    operation: &mut Operation,
    doc: &Document,
    last: &mut usize,
    new: &mut Vec<CommentId>,
) -> bool {
    let exists = |id: &CommentId| doc.nodes.comment(*id).is_some() || new.contains(id);
    match operation {
        Operation::AddComment { id, parent, .. } => {
            if !parent.iter().all(exists) {
                return false;
            }
            *last += 1;
            *id = CommentId::new(*last);
            new.push(*id);
            true
        }
        Operation::SetCommentText { id, .. }
        | Operation::ResolveComment { id, .. }
        | Operation::RemoveComment { id, .. } => exists(id),
        _ => true,
    }
}

proptest! {
    #[test]
    fn times_are_read_from_their_text(time in time()) {
        prop_assert_eq!(time.to_string().parse(), Ok(time));
    }

    #[test]
    fn texts_that_are_not_times_never_panic(text in "[-0-9PTHMSDWZ:.+\\[\\] a]{0,30}") {
        if let Ok(time) = text.parse::<Time>() {
            prop_assert_eq!(time.to_string().parse(), Ok(time));
        }
    }

    #[test]
    fn operations_round_trip(operation in operation()) {
        let mut bytes = vec![];
        operation.write(&mut bytes).unwrap();
        let mut r = bytes.as_slice();
        let copy = Operation::read(&mut r).unwrap();
        prop_assert!(r.is_empty());

        // The bytes, because NaN is not equal to itself, and an array can be written in two ways
        let mut again = vec![];
        copy.write(&mut again).unwrap();
        prop_assert_eq!(again, bytes);
    }

    /// Following along gives the same hash as reading the whole document, wherever checkpoints are
    #[test]
    fn running_hashes(edits in vec(edit(), 0..40), cuts in vec(any::<prop::sample::Index>(), 0..6)) {
        let mut doc = Document::default();
        for edit in edits {
            apply_edit(&mut doc, edit);
        }
        let journal = &doc.journal;
        let mut cuts: Vec<usize> = cuts.iter().map(|c| c.index(journal.len() + 1)).collect();
        cuts.sort();
        let mut hash = journal.running_hash(0);
        let mut start = 0;
        for cut in cuts {
            hash.add(journal, start..cut);
            start = cut;
            prop_assert_eq!(hash.value(), journal.hash_at(cut));
        }
    }

    /// Compared with doing it element by element
    #[test]
    fn arrays_are_like_lists_in_lists(
        size in vec(0..5usize, 3),
        axis in 0..3usize,
        at in vec(any::<prop::sample::Index>(), 5),
        insert in 0..4usize,
    ) {
        let index = |[a, b, c]: [usize; 3], size: &[usize]| (a * size[1] + b) * size[2] + c;
        let all = |size: Vec<usize>| {
            let (a, b, c) = (size[0], size[1], size[2]);
            (0..a).flat_map(move |i| (0..b).flat_map(move |j| (0..c).map(move |k| [i, j, k])))
        };
        let length: usize = size.iter().product();
        let old: Vec<u16> = (0..length).map(|n| n as u16 + 1).collect();
        let mut doc = Document::default();
        let array = Array::new(&size, &old).unwrap();
        doc.transact(|tx| tx.set_attribute(NodeId::ROOT_NODE, "a", array)).unwrap();
        let get = |doc: &Document| match doc.nodes.root().get_attribute(0) {
            Some(AttributeValue::Array(a)) => a.clone(),
            other => panic!("{other:?}"),
        };

        // Update a range
        let start: Vec<usize> = (0..3).map(|d| at[d].index(size[d] + 1)).collect();
        let count: Vec<usize> = (0..3).map(|d| at[4 - d].index(size[d] - start[d] + 1)).collect();
        let new: Vec<u16> = (0..count.iter().product()).map(|n| 1000 + n as u16).collect();
        let new = Array::new(&count, &new).unwrap();
        doc.transact(|tx| tx.update_array(NodeId::ROOT_NODE, "a", &start, &new)).unwrap();
        let mut expected = old;
        for p in all(count.clone()) {
            let to = [p[0] + start[0], p[1] + start[1], p[2] + start[2]];
            expected[index(to, &size)] = 1000 + index(p, &count) as u16;
        }
        prop_assert_eq!(get(&doc).elements::<u16>().unwrap(), expected.clone());

        // Splice along an axis
        let (from, remove) = (start[axis], count[axis]);
        let mut added = size.clone();
        added[axis] = insert;
        let new: Vec<u16> = (0..added.iter().product()).map(|n| 2000 + n as u16).collect();
        let new = Array::new(&added, &new).unwrap();
        doc.transact(|tx| tx.splice_array(NodeId::ROOT_NODE, "a", axis, from, remove, &new)).unwrap();
        let mut after = size.clone();
        after[axis] = size[axis] - remove + insert;
        let result: Vec<u16> = all(after.clone()).map(|mut p| {
            if p[axis] >= from && p[axis] < from + insert {
                p[axis] -= from;
                return 2000 + index(p, &added) as u16;
            }
            if p[axis] >= from {
                p[axis] = p[axis] + remove - insert;
            }
            expected[index(p, &size)]
        }).collect();
        let spliced = get(&doc);
        prop_assert_eq!(spliced.size(), &after[..]);
        prop_assert_eq!(spliced.elements::<u16>().unwrap(), result);
        doc.undo();
        prop_assert_eq!(get(&doc).elements::<u16>().unwrap(), expected);
    }

    /// The nodes must always be what a reader gets from the saved file, and an edit that fails must not
    /// change anything. This covers merging of edits, giving up a transaction, and undo.
    #[test]
    fn edits_survive_save_and_reload(edits in vec(edit(), 0..60)) {
        let mut doc = Document::default();
        for edit in edits {
            let before = (dump(&doc), save(&doc), doc.can_redo());
            if !apply_edit(&mut doc, edit) {
                prop_assert_eq!(&before, &(dump(&doc), save(&doc), doc.can_redo()));
            }
            prop_assert!(doc.journal.is_boundary(doc.revision()));
        }
        let bytes = save(&doc);
        let reloaded = Document::read(&mut bytes.as_slice()).unwrap();
        prop_assert_eq!(dump(&reloaded), dump(&doc));
        prop_assert_eq!(reloaded.hash(), doc.hash());
        prop_assert_eq!(save(&reloaded), bytes);
    }

    /// Removing the history before any revision changes nothing that can be seen after it
    #[test]
    fn compacted_documents_are_the_same(
        edits in vec(edit(), 0..60),
        at in any::<prop::sample::Index>(),
    ) {
        let mut doc = Document::default();
        for edit in edits {
            // Many files have no unused ids, which would make most edits of comments invalid
            let edit = match edit {
                Edit::Apply(o @ Operation::AddComment { .. }) => Edit::Apply(fit(o, &doc)),
                edit => edit,
            };
            apply_edit(&mut doc, edit);
        }
        let revision = at.index(doc.revision() + 1);
        let revision = match doc.journal.is_boundary(revision) {
            true => revision,
            false => doc.journal.previous_boundary(revision),
        };
        let Some(new) = doc.compact(revision).unwrap() else {
            prop_assert_eq!(revision, 0);
            return Ok(());
        };
        let new = Document::read(&mut save(&new).as_slice()).unwrap();
        prop_assert!(new.compact(new.journal.beginning()).unwrap().is_none());

        // Comments that are removed, or whose node is, may be gone
        let visible = |nodes: &NodeStore| {
            let nodes = nodes.clone();
            let shown = |c: &&binc::comments::Comment| !c.is_removed && nodes.exists(c.node);
            let comments: Vec<_> = nodes.comments().filter(shown).cloned().collect();
            let next = nodes.next_node_id();
            let tree = dump_tree(&nodes);
            let tree: Vec<_> = tree.lines().filter(|l| !l.starts_with("comment ")).collect();
            (tree.join("\n"), comments, next)
        };
        // Every state since then is still there
        let states = |doc: &Document, start: usize| -> Vec<_> {
            let transactions = doc.journal.transactions_from(start);
            let is_checkpoint = |r: &std::ops::Range<usize>| {
                matches!(doc.journal.operations()[r.start], Operation::Checkpoint { .. })
            };
            let ends = transactions.filter(|r| !is_checkpoint(r)).map(|r| r.end);
            let ends = std::iter::once(start).chain(ends);
            ends.map(|end| visible(&doc.nodes_at(end, None))).collect()
        };
        prop_assert_eq!(states(&doc, revision), states(&new, new.journal.beginning()));
        let next = |doc: &Document| doc.clone().transact(|tx| tx.add_comment(NodeId::ROOT_NODE, None, 0, "", "")).unwrap();
        prop_assert_eq!(next(&doc), next(&new));
    }

    /// A snapshot and everything before it stays in the file, and undo and redo still go through the same states as
    /// without snapshots
    #[test]
    fn snapshots_stay(edits in vec(edit(), 0..60)) {
        // Skip what has no visible effect
        let step = |doc: &mut Document, is_undo: bool| {
            let before = state(doc);
            while state(doc) == before && if is_undo { doc.can_undo() } else { doc.can_redo() } {
                if is_undo { doc.undo() } else { doc.redo() }
            }
        };
        // Names stay defined, which makes a difference for the later ones
        let is_name = |o: &Operation| matches!(o, Operation::DefineTypeName { .. }
            | Operation::DefineAttributeName { .. } | Operation::DefineTagName { .. }
            | Operation::SetSource { .. });
        let mut doc = Document::default();
        let mut other = Document::default();
        let mut kept = vec![];
        // In the document with snapshots, comments still exist after undo, so their ids are never used again here
        let mut last = 0;
        for mut edit in edits {
            let mut new = vec![];
            let is_possible = match &mut edit {
                Edit::Apply(o) => fit_comment(o, &other, &mut last, &mut new),
                Edit::Transact { operations, .. } => {
                    operations.iter_mut().all(|o| fit_comment(o, &other, &mut last, &mut new))
                }
                _ => true,
            };
            if !is_possible {
                continue;
            }
            match edit {
                Edit::Apply(o) if is_name(&o) => {}
                Edit::Transact { operations, .. } if operations.iter().any(is_name) => {}
                Edit::Undo | Edit::Redo => {
                    let is_undo = matches!(edit, Edit::Undo);
                    step(&mut doc, is_undo);
                    step(&mut other, is_undo);
                }
                Edit::Snapshot(info) => {
                    let before = (state(&doc), doc.can_undo(), doc.can_redo());
                    doc.add_snapshot(info).unwrap();
                    prop_assert_eq!(before, (state(&doc), doc.can_undo(), doc.can_redo()));
                    prop_assert!(!doc.has_changed_since_snapshot());
                    kept = save(&doc);
                }
                mut edit => {
                    // With a message, so that they are not merged, which depends on what is before them
                    let info = TransactionInfo { message: "a".to_string(), ..Default::default() };
                    edit = match edit {
                        Edit::Apply(o) => Edit::Transact { operations: vec![o], info, fail: false },
                        Edit::Transact { operations, fail, .. } => Edit::Transact { operations, info, fail },
                        edit => edit,
                    };
                    apply_edit(&mut doc, edit.clone());
                    apply_edit(&mut other, edit);
                }
            }
            prop_assert_eq!(state(&doc), state(&other));
            prop_assert!(save(&doc).starts_with(&kept));
        }
        while doc.can_undo() {
            doc.undo();
        }
        prop_assert_eq!(state(&doc), state(&Document::default()));
        prop_assert!(save(&doc).starts_with(&kept));
        let bytes = save(&doc);
        prop_assert_eq!(dump(&Document::read(&mut bytes.as_slice()).unwrap()), dump(&doc));
    }

    /// Whatever is edited, undone and redone in a shared document, another copy that gets the new operations
    /// from time to time always becomes the same. The others also make changes.
    #[test]
    fn shared_documents_stay_the_same(
        start in vec(edit(), 0..15),
        edits in vec((edit(), 0..6usize, likely_operation()), 0..40),
    ) {
        let mut doc = Document::default();
        for edit in start {
            apply_edit(&mut doc, edit);
        }
        doc.mark_synced();
        let mut other = Document::new(Journal::from_operations(doc.journal.operations().to_vec()).unwrap()).unwrap();
        let mut position = doc.num_operations();

        for (edit, action, operation) in edits {
            let before = (dump(&doc), save(&doc), doc.can_undo(), doc.can_redo());
            if !apply_edit(&mut doc, edit) {
                prop_assert_eq!(&before, &(dump(&doc), save(&doc), doc.can_undo(), doc.can_redo()));
            }
            prop_assert_eq!(doc.revision(), doc.num_operations());
            if action > 0 {
                continue;
            }

            doc.mark_synced();
            let mut data = vec![];
            doc.journal.write_operations(position..doc.num_operations(), &mut data).unwrap();
            other.append_operations(&data).unwrap();
            prop_assert_eq!(dump(&doc), dump(&other));

            let from = other.num_operations();
            if other.transact(|tx| tx.apply(operation)).is_ok() && other.num_operations() > from {
                let mut data = vec![];
                other.journal.write_operations(from..other.num_operations(), &mut data).unwrap();
                doc.append_operations(&data).unwrap();
            } else {
                other = Document::new(Journal::from_operations(doc.journal.operations().to_vec()).unwrap()).unwrap();
            }
            position = doc.num_operations();
            prop_assert_eq!(doc.hash(), other.hash());
        }
    }

    /// Undo and redo go through the same states as the edits did, except that defined names stay defined
    #[test]
    fn undo_and_redo_in_shared_documents(
        start in vec(likely_operation(), 0..15),
        edits in vec((edit(), any::<bool>()), 0..25),
    ) {
        let mut doc = Document::default();
        for operation in start {
            let _ = doc.apply(operation);
        }
        doc.mark_synced();
        let first = state(&doc);
        for (edit, sync) in edits {
            apply_edit(&mut doc, edit);
            if sync {
                doc.mark_synced();
            }
        }
        while doc.can_redo() {
            doc.redo();
        }

        let mut states = vec![state(&doc)];
        while doc.can_undo() {
            let length = doc.num_operations();
            doc.undo();
            // Nothing happens if there was only a name to restore, and that is taken
            if doc.num_operations() > length {
                states.push(state(&doc));
            }
        }
        prop_assert_eq!(&states[states.len() - 1], &first);
        states.reverse();
        for expected in &states[1..] {
            doc.redo();
            prop_assert_eq!(&state(&doc), expected);
        }
        prop_assert!(!doc.can_redo());
        let bytes = save(&doc);
        prop_assert_eq!(dump(&Document::read(&mut bytes.as_slice()).unwrap()), dump(&doc));
    }

    /// Cutting a file anywhere loses the last transaction as a whole, and nothing else.
    #[test]
    fn torn_files_keep_whole_transactions(edits in vec(edit(), 0..20), cut in any::<prop::sample::Index>()) {
        let mut doc = Document::default();
        for edit in edits {
            apply_edit(&mut doc, edit);
        }
        while doc.can_redo() {
            doc.redo();
        }
        let bytes = save(&doc);
        let cut = Journal::HEADER_LENGTH + cut.index(bytes.len() - Journal::HEADER_LENGTH + 1);

        let loaded = Document::load(&mut &bytes[..cut]).unwrap();
        let length = loaded.document.journal.file_length();
        // The end of the last transaction before the cut
        let boundaries = (0..=doc.revision()).filter(|r| doc.journal.is_boundary(*r));
        let expected = boundaries
            .map(|revision| {
                let mut start = vec![];
                doc.journal.write_until(revision, &mut start).unwrap();
                start.len()
            })
            .filter(|length| *length <= cut)
            .max();
        prop_assert_eq!(Some(length), expected);
        prop_assert_eq!(loaded.problem, (length < cut).then_some(Problem::Torn));
        prop_assert_eq!(&save(&loaded.document)[..], &bytes[..length]);
    }

    /// A server goes on with the document after rejecting a transaction, so nothing of it may remain
    #[test]
    fn rejecting_changes_nothing(
        before in vec(likely_operation(), 0..40),
        operations in vec(likely_operation(), 1..12),
    ) {
        let mut doc = Document::default();
        for operation in before {
            let _ = doc.apply(fit(operation, &doc));
        }
        // So that it gets to the end
        let mut copy = doc.clone();
        let mut possible = vec![];
        for operation in operations {
            let mut operation = fit(operation, &copy);
            if copy.apply(operation.clone()).is_ok() {
                // New things need an alias, but later operations can already use the real id
                match &mut operation {
                    Operation::AddNode { id, .. } => *id = NodeId::new(FIRST_ALIAS + id.index()),
                    Operation::AddComment { id, .. } => *id = CommentId::new(FIRST_ALIAS + id.index()),
                    _ => {}
                }
                possible.push(operation);
            }
        }
        let operations = possible;
        let mut bytes = vec![];
        let info = TransactionInfo::default();
        let count = operations.len() + 1;
        Operation::Transaction { count, info }.write(&mut bytes).unwrap();
        for operation in &operations {
            operation.write(&mut bytes).unwrap();
        }
        // Always fails, but only at the end
        Operation::RemoveNode { id: NodeId::new(0) }.write(&mut bytes).unwrap();
        let journal = Journal::parse_operations(&bytes).unwrap();
        let before = (format!("{:?}", doc.nodes), save(&doc));
        let mut places = std::iter::empty();
        let result = doc.accept(&journal, 0..journal.len(), Origin::default(), &mut AliasMap::default(), &mut places, &mut Moved::default());
        prop_assert!(result.is_err());
        prop_assert_eq!(before, (format!("{:?}", doc.nodes), save(&doc)));
    }

    /// The quick way finds the same as reading the document, also if the end of the file is missing.
    #[test]
    fn summaries(
        edits in vec((vec(summary_edit(), 1..4), any::<bool>(), edit()), 0..12),
        cut in proptest::option::of(any::<prop::sample::Index>()),
    ) {
        let mut doc = Document::default();
        for (i, (operations, together, other)) in edits.into_iter().enumerate() {
            apply_edit(&mut doc, other);
            if i % 4 == 1 {
                doc.add_checkpoint();
            }
            if together {
                let info = TransactionInfo::new("text").by(format!("person {i}")).at(i as u64);
                apply_edit(&mut doc, Edit::Transact { operations, info, fail: false });
            } else {
                operations.into_iter().for_each(|o| _ = doc.apply(o));
            }
        }
        let mut bytes = save(&doc);
        if let Some(cut) = cut {
            bytes.truncate(8 + cut.index(bytes.len() - 7));
        }
        let doc = Document::load(&mut bytes.as_slice()).unwrap().document;
        let expected = Summary {
            id: doc.id(),
            document_type: doc.string_attribute(NodeId::ROOT_NODE, "binc.type").map(Into::into),
            last_change: LastChange::of(&doc.journal),
        };
        let summary = Summary::read(std::io::Cursor::new(bytes)).unwrap();
        prop_assert_eq!(summary, Some(expected));
    }

    /// Any sequence of operations can be opened without a panic, and what is left is valid.
    #[test]
    fn random_operations_never_panic(operations in vec(likely_operation(), 0..40)) {
        let mut file = b"binc\0\0\0\x01".to_vec();
        for operation in operations {
            operation.write(&mut file).unwrap();
        }
        let loaded = Document::load(&mut file.as_slice()).unwrap();
        let bytes = save(&loaded.document);
        if !matches!(loaded.problem, Some(Problem::Checkpoint { .. })) {
            prop_assert!(Document::read(&mut bytes.as_slice()).is_ok());
            prop_assert!(file.starts_with(&bytes));
        }
        if let Ok(repaired) = repair(&mut file.as_slice()) {
            let bytes = save(&repaired.document);
            prop_assert!(Document::read(&mut bytes.as_slice()).is_ok());
        }
        if let Ok(rescued) = rescue(&mut file.as_slice()) {
            let bytes = save(&rescued.document);
            prop_assert!(Document::read(&mut bytes.as_slice()).is_ok());
        }
    }

    /// Damaged input may be rejected, but must never panic.
    #[test]
    fn decoders_survive_random_bytes(bytes in vec(any::<u8>(), 0..200)) {
        let mut file = b"binc\0\0\0\x01".to_vec();
        file.extend(bytes);
        let _ = Document::load(&mut file.as_slice());
        let _ = repair(&mut file.as_slice());
        let _ = rescue(&mut file.as_slice());
        prop_assert!(Summary::read(std::io::Cursor::new(file)).unwrap().is_some());
    }
}

#[test]
fn summaries_of_other_files() {
    let read = |bytes: &[u8]| Summary::read(std::io::Cursor::new(bytes)).unwrap();
    for bytes in [&b""[..], b"bin", b"text of a file"] {
        assert_eq!(read(bytes), None);
    }
    // Damaged, or from a later version
    for bytes in [&b"binc"[..], b"binc\0\0\0\x02abcdef"] {
        assert_eq!(read(bytes), Some(Summary::default()));
    }
    // Something large before it is skipped, and a type that is too long is left out
    let mut doc = Document::default();
    let root = NodeId::ROOT_NODE;
    let id = doc.get_or_assign_id().unwrap();
    doc.transact(|tx| tx.set_attribute(root, "data", vec![7; 1 << 20]))
        .unwrap();
    doc.transact(|tx| tx.set_string(root, "binc.type", "urn:x"))
        .unwrap();
    let summary = read(&save(&doc)).unwrap();
    assert_eq!(summary.id, Some(id));
    assert_eq!(summary.document_type.as_deref(), Some("urn:x"));
    doc.transact(|tx| tx.set_string(root, "binc.type", &"x".repeat(3000)))
        .unwrap();
    assert_eq!(read(&save(&doc)).unwrap().document_type, None);
    // Every other type of value replaces the text
    let array = Array::zeros(ElementType::U8, &[1]).unwrap();
    let image = Image::new(*b"GIF89a").unwrap();
    let values: [AttributeValue; 6] = [
        1u8.into(),
        vec![1].into(),
        image.into(),
        array.into(),
        Time::length(1).into(),
        Reference::here(root).into(),
    ];
    for value in values {
        let kind = format!("{value:?}");
        for value in ["urn:x".into(), value] {
            doc.transact(|tx| tx.set_attribute(root, "binc.type", value))
                .unwrap();
        }
        let summary = read(&save(&doc)).unwrap();
        assert_eq!(summary.document_type, None, "{kind}");
    }
}
