//! Reading and editing with names, instead of ids and operations

use binc::alias::{AliasMap, Origin};
use binc::array::{Array, ElementType};
use binc::attributes::{AttributeValue, FromValue, Image};
use binc::document::Document;
use binc::error::{Error, InvalidOperation};
use binc::journal::Journal;
use binc::moved::Moved;
use binc::new_node::NewNode;
use binc::node_id::{NodeId, ROOT};
use binc::node_ref::{NodeRef, Span};
use binc::operation::TransactionInfo;
use binc::replica::Replica;
use binc::source::Reference;
use binc::text::{Inherit, Text};
use binc::time::Time;
use uuid::Uuid;

fn names<'a>(nodes: impl Iterator<Item = NodeRef<'a>>) -> Vec<&'a str> {
    nodes.map(NodeRef::name).collect()
}

/// A list with Bread, Milk and a group with Eggs, and then another item
fn example() -> (Document, NodeId) {
    let mut doc = Document::default();
    let list = doc.transact(|tx| {
        let list = tx.add(ROOT, NewNode::new("list").name("Shopping"))?;
        tx.add(list, NewNode::new("item").name("Milk"))?;
        tx.add(list, NewNode::new("item").name("Bread").at(0).tag("urgent"))?;
        let group = tx.add(list, "")?;
        tx.add(group, NewNode::new("item").name("Eggs"))?;
        tx.add(ROOT, NewNode::new("item").name("Other"))?;
        Ok(list)
    });
    (doc, list.unwrap())
}

#[test]
fn nodes() {
    let (doc, list) = example();
    let list = doc.nodes.node(list).unwrap();
    assert!(list.has_type("list") && !list.has_type("item") && !list.has_type("unknown"));
    assert_eq!(names(list.children()), ["Bread", "Milk", ""]);
    assert_eq!(names(list.children().rev()), ["", "Milk", "Bread"]);
    assert_eq!(
        names(list.walk()),
        ["Shopping", "Bread", "Milk", "", "Eggs"]
    );

    let bread = list.children().next().unwrap();
    assert!(bread.has_tag("urgent") && !bread.has_tag("unknown") && !list.has_tag("urgent"));
    assert_eq!(bread.parent().unwrap().id(), list.id());
    assert_eq!(list.parent().unwrap().id(), ROOT);
    assert!(list.parent().unwrap().parent().is_none());

    assert_eq!(
        names(doc.nodes.find("item")),
        ["Bread", "Milk", "Eggs", "Other"]
    );
    // Neither is a type of the nodes that have none
    assert_eq!(
        doc.nodes.find("").count() + doc.nodes.find("unknown").count(),
        0
    );
    let group = list.children().next_back().unwrap();
    assert!(!group.has_type("") && !group.has_type("unknown"));
    assert!(doc.nodes.node(NodeId::new(99)).is_none());
}

fn read<'a, T: FromValue<'a>>(value: &'a AttributeValue) -> Option<T> {
    T::from_value(value)
}

#[test]
fn numbers() {
    let small = [
        5u8.into(),
        5u16.into(),
        AttributeValue::uint24(5).unwrap(),
        5u32.into(),
        5u64.into(),
        5i8.into(),
        5i16.into(),
        AttributeValue::int24(5).unwrap(),
        5i32.into(),
        5i64.into(),
    ];
    for value in &small {
        assert_eq!((read::<u8>(value), read::<i64>(value)), (Some(5), Some(5)));
        assert_eq!(
            (read::<usize>(value), read::<f64>(value)),
            (Some(5), Some(5.))
        );
        assert_eq!(read::<bool>(value), None);
        assert_eq!(read::<&str>(value), None);
    }

    let value = AttributeValue::int24(-2).unwrap();
    assert_eq!(
        (read::<i8>(&value), read::<f32>(&value)),
        (Some(-2), Some(-2.))
    );
    assert_eq!((read::<u64>(&value), read::<usize>(&value)), (None, None));
    let value = 300u16.into();
    assert_eq!((read::<u8>(&value), read::<i16>(&value)), (None, Some(300)));
    let value = u64::MAX.into();
    assert_eq!(
        (read::<i64>(&value), read::<u64>(&value)),
        (None, Some(u64::MAX))
    );

    // No integer from a float, also if it has no fraction
    let value = 1.5f64.into();
    assert_eq!(
        (read::<f64>(&value), read::<f32>(&value)),
        (Some(1.5), Some(1.5))
    );
    assert_eq!(
        (read::<i64>(&2f64.into()), read::<f64>(&2f32.into())),
        (None, Some(2.))
    );
}

#[test]
fn values() {
    let mut doc = Document::default();
    let png = Image::new(vec![0x89, b'P', b'N', b'G']).unwrap();
    let day = Time::day(2027, 3, 20).unwrap();
    let array = Array::new(&[2], &[1u8, 2]).unwrap();
    let id = Uuid::from_u128(7);
    let node = doc.transact(|tx| {
        let node = NewNode::new("all")
            .set("text", "one")
            .set("yes", true)
            .set("id", id)
            .set("bytes", vec![1, 2, 3])
            .set("image", png.clone())
            .set("day", day.clone())
            .set("array", array)
            .set("rich", Text::from("two"));
        let node = tx.add(ROOT, node)?;
        let reference = Reference::here(node);
        tx.set_attribute(node, "itself", reference)?;
        Ok(node)
    });
    let node = node.unwrap();
    let all = doc.nodes.node(node).unwrap();
    assert_eq!(all.get("text"), Some("one"));
    assert_eq!(all.get("text"), Some("one".to_string()));
    assert_eq!(all.get("yes"), Some(true));
    assert_eq!(all.get("id"), Some(id));
    assert_eq!(all.get("bytes"), Some(&[1u8, 2, 3][..]));
    assert_eq!(all.get("image"), Some(&png));
    assert_eq!(
        (all.get("day"), all.get("day")),
        (Some(&day), Some(day.clone()))
    );
    assert_eq!(all.get::<&Array>("array").unwrap().size(), [2]);
    assert_eq!(all.get::<Reference>("itself").unwrap().node, node);
    assert_eq!(all.get::<&Text>("rich").unwrap().to_string(), "two");

    let any = all.get::<&AttributeValue>("yes");
    assert!(matches!(any, Some(AttributeValue::Bool(true))));
    // There is no such attribute, or it has another type
    assert_eq!(
        (all.get::<bool>("no"), all.get::<bool>("text")),
        (None, None)
    );
    assert_eq!(all.get::<&str>("rich"), None);
    assert_eq!(doc.nodes.node(ROOT).unwrap().get::<bool>("yes"), None);
}

#[test]
fn types_of_applications() {
    #[derive(Debug, PartialEq)]
    enum Status {
        Open,
        Done,
    }
    impl FromValue<'_> for Status {
        fn from_value(value: &AttributeValue) -> Option<Status> {
            match read(value)? {
                "open" => Some(Status::Open),
                "done" => Some(Status::Done),
                _ => None,
            }
        }
    }
    let mut doc = Document::default();
    let task = NewNode::new("task").set("a", "done").set("b", "else");
    let task = doc.transact(|tx| tx.add(ROOT, task)).unwrap();
    let task = doc.nodes.node(task).unwrap();
    assert_eq!(
        (task.get("a"), task.get::<Status>("b")),
        (Some(Status::Done), None)
    );
    assert_eq!(read(&"open".into()), Some(Status::Open));
}

#[test]
fn a_node_that_cant_be_added() {
    let (mut doc, list) = example();
    let count = doc.nodes.len();
    let too_far = doc.transact(|tx| tx.add(list, NewNode::new("item").at(4)));
    assert!(matches!(
        too_far,
        Err(Error::Invalid(InvalidOperation::IndexOutOfRange {
            index: 4,
            count: 3
        }))
    ));

    // There is no source 5. The application goes on, and there is no half of a node.
    let reference = Reference::to(5, list, "");
    let node = NewNode::new("item").name("Half").set("of", reference);
    doc.transact(|tx| {
        assert!(tx.add(list, node).is_err());
        tx.set_name(list, "Still here")
    })
    .unwrap();
    assert_eq!(doc.nodes.len(), count);
    assert_eq!(doc.nodes.node(list).unwrap().children().count(), 3);
    doc.undo();
    assert_eq!(doc.nodes.node(list).unwrap().name(), "Shopping");
}

fn show(spans: &[Span]) -> Vec<String> {
    let show = |span: &Span| {
        let formats = span
            .formats
            .iter()
            .map(|(name, value)| format!(" {name}={value}"));
        format!("{}{}", span.text, formats.collect::<String>())
    };
    spans.iter().map(show).collect()
}

#[test]
fn spans() {
    let mut doc = Document::default();
    let note = doc.transact(|tx| {
        let note = tx.add(
            ROOT,
            NewNode::new("note").set("plain", "Köln").set("empty", ""),
        )?;
        let train = Span::new("train")
            .with("strong", true)
            .with("size", 1u8)
            .with("size", 2u8);
        tx.set_spans(note, "text", ["Take the ".into(), train, " there".into()])?;
        tx.splice_text(note, "text", 9, 0, "night ", Inherit::After)?;
        tx.set_spans(note, "strings", ["one ", "two"])?;
        tx.set_spans(note, "nothing", [""; 0])?;
        Ok(note)
    });
    let note = note.unwrap();
    let spans = doc.nodes.node(note).unwrap().spans("text");
    assert_eq!(
        show(&spans),
        ["Take the ", "night train strong=true size=2", " there"]
    );

    // The same again
    doc.transact(|tx| tx.set_spans(note, "copy", spans.clone()))
        .unwrap();
    let node = doc.nodes.node(note).unwrap();
    assert_eq!(node.get::<&Text>("copy"), node.get::<&Text>("text"));

    assert_eq!(show(&node.spans("strings")), ["one two"]);
    assert_eq!(show(&node.spans("plain")), ["Köln"]);
    assert!(node.get::<&Text>("nothing").unwrap().is_empty());
    for name in ["empty", "nothing", "unknown"] {
        assert!(node.spans(name).is_empty());
    }
}

#[test]
fn arrays() {
    let array = Array::new(&[2, 3], &[1u16, 2, 3, 4, 5, 6]).unwrap();
    assert_eq!(
        (array.get(&[0, 0]), array.get(&[1, 2])),
        (Some(1u16), Some(6u16))
    );
    assert_eq!(array.get(&[1, 0]), Some(4u16));
    for position in [&[2, 0][..], &[0, 3], &[0], &[0, 0, 0], &[]] {
        assert_eq!(array.get::<u16>(position), None);
    }
    assert_eq!(array.get::<u8>(&[0, 0]), None);
    // Larger than the memory
    let large = Array::zeros(ElementType::F64, &[1 << 40, 100]).unwrap();
    assert_eq!(large.get(&[(1 << 40) - 1, 99]), Some(0f64));

    let mut doc = Document::default();
    let node = NewNode::new("photo").set("pixels", array).set("no", true);
    let node = doc.transact(|tx| tx.add(ROOT, node)).unwrap();
    doc.transact(|tx| tx.cut_array(node, "pixels", 1, 0..2))
        .unwrap();
    let pixels = |doc: &Document| {
        doc.nodes
            .node(node)
            .unwrap()
            .get::<Array>("pixels")
            .unwrap()
    };
    assert_eq!(pixels(&doc).elements::<u16>(), Some(vec![3, 6]));

    let revision = doc.revision();
    doc.transact(|tx| tx.cut_array(node, "pixels", 0, 1..1))
        .unwrap();
    assert_eq!(doc.revision(), revision);
    #[expect(clippy::reversed_empty_ranges)]
    for (axis, range) in [(0, 0..3), (0, 3..3), (0, 2..1), (2, 0..1)] {
        let result = doc.transact(|tx| tx.cut_array(node, "pixels", axis, range));
        assert!(matches!(
            result,
            Err(Error::Invalid(InvalidOperation::Array(_)))
        ));
    }
    for name in ["no", "unknown"] {
        let result = doc.transact(|tx| tx.cut_array(node, name, 0, 0..1));
        assert!(matches!(
            result,
            Err(Error::Invalid(InvalidOperation::NotAnArray))
        ));
    }
    doc.transact(|tx| tx.cut_array(node, "pixels", 0, 0..2))
        .unwrap();
    assert_eq!(pixels(&doc).size(), [0, 1]);
}

#[test]
fn comments() {
    let mut doc = Document::default();
    doc.transact(|tx| {
        let first = tx.add_comment(ROOT, None, 0, "Ann", "one")?;
        tx.add_comment(ROOT, None, 0, "Ben", "two")?;
        tx.remove_comment(first)
    })
    .unwrap();
    let texts = doc
        .nodes
        .node(ROOT)
        .unwrap()
        .comments()
        .map(|c| c.text.as_str());
    assert_eq!(texts.collect::<Vec<_>>(), ["two"]);
}

#[test]
fn info() {
    let info = TransactionInfo::new("Plan").by("Ann").at(5);
    assert_eq!(
        (&*info.message, &*info.author, info.time, info.id),
        ("Plan", "Ann", 5, None)
    );
}

/// New nodes have temporary ids until the server has confirmed them, and those stay valid
#[test]
fn on_a_server() {
    let mut replica = Replica::new(Uuid::from_u128(1));
    let mut added = vec![];
    replica
        .transact(|tx| {
            let list = tx.add(ROOT, NewNode::new("list").name("Shopping"))?;
            let milk = NewNode::new("item").name("Milk").set("amount", 2u8);
            added = vec![list, tx.add(list, milk.tag("cold"))?];
            Ok(())
        })
        .unwrap();
    let check = |replica: &Replica| {
        let nodes = replica.nodes();
        let milk = nodes.node(added[1]).unwrap();
        assert_eq!((milk.name(), milk.get("amount")), ("Milk", Some(2)));
        assert!(milk.has_type("item") && milk.has_tag("cold"));
        assert_eq!(milk.parent().unwrap().name(), "Shopping");
        assert_eq!(
            names(nodes.node(added[0]).unwrap().walk()),
            ["Shopping", "Milk"]
        );
        assert_eq!(names(nodes.find("item")), ["Milk"]);
        milk.id()
    };
    assert_eq!(check(&replica), added[1]);

    let mut server = Document::default();
    let draft = Journal::parse_operations(&replica.drafts().next().unwrap().encode()).unwrap();
    server
        .accept(
            &draft,
            0..draft.len(),
            Origin::default(),
            &mut AliasMap::default(),
            &mut std::iter::empty(),
            &mut Moved::default(),
        )
        .unwrap();
    let mut operations = vec![];
    let all = 0..server.journal.len();
    server
        .journal
        .write_operations(all, &mut operations)
        .unwrap();
    replica.receive(&operations).unwrap();
    replica.update_view();
    assert_eq!(replica.drafts().len(), 0);
    assert_ne!(check(&replica), added[1]);
}
