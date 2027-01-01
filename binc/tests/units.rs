//! What numbers and arrays are measured in (SP21)

use binc::array::Array;
use binc::attributes::AttributeValue;
use binc::diff::{Difference, compare};
use binc::document::Document;
use binc::dump::dump_tree;
use binc::error::{Error, InvalidOperation};
use binc::new_node::NewNode;
use binc::node_id::NodeId;
use binc::operation::Operation;
use binc::transaction::Transaction;

const ROOT: NodeId = NodeId::ROOT_NODE;

type Edit = fn(&mut Transaction) -> Result<(), Error>;

/// The value and the unit of "price" of the root
fn price(doc: &Document) -> String {
    let nodes = &doc.nodes;
    let Some(id) = nodes.attribute_names.get_index("price") else {
        return "none".to_string();
    };
    match nodes.root().get_attribute(id) {
        Some(value) => format!("{value} {}", nodes.root().get_unit(id).unwrap_or("-")),
        None => {
            assert_eq!(nodes.root().get_unit(id), None);
            "none".to_string()
        }
    }
}

fn start(edit: Edit) -> Document {
    let mut doc = Document::default();
    doc.transact(edit).unwrap();
    doc
}

fn yen(tx: &mut Transaction) -> Result<(), Error> {
    tx.set_attribute_with_unit(ROOT, "price", 100, "JPY")
}

fn euros(tx: &mut Transaction) -> Result<(), Error> {
    tx.set_attribute_with_unit(ROOT, "price", 1, "EUR")
}

#[test]
fn a_unit_belongs_to_the_attribute() {
    let mut doc = start(yen);
    assert_eq!(price(&doc), "100 JPY");
    let mut edit = |edit: Edit| {
        doc.transact(edit).unwrap();
        price(&doc)
    };
    assert_eq!(edit(|tx| tx.set_attribute(ROOT, "price", 200)), "200 JPY");
    assert_eq!(edit(|tx| tx.set_attribute(ROOT, "price", 2.5)), "2.5 JPY");
    assert_eq!(edit(|tx| tx.set_unit(ROOT, "price", "")), "2.5 -");
    assert_eq!(edit(euros), "1 EUR");
    assert_eq!(edit(|tx| tx.remove_attribute(ROOT, "price")), "none");
    // It doesn't come back with another value
    assert_eq!(edit(|tx| tx.set_attribute(ROOT, "price", 3)), "3 -");
}

#[test]
fn an_attribute_has_to_exist_for_an_edit_but_not_in_a_file() {
    let mut doc = start(yen);
    let result = doc.transact(|tx| tx.set_unit(ROOT, "size", "m"));
    let reason = |error| {
        matches!(
            error,
            Error::Invalid(InvalidOperation::AttributeNotFound(_))
        )
    };
    assert!(reason(result.unwrap_err()));
    let set = |node, attribute| Operation::SetUnit {
        node,
        attribute,
        unit: "m".to_string(),
    };
    // Somebody else has removed the attribute in the meantime
    doc.apply(set(ROOT, 7)).unwrap();
    assert_eq!(doc.nodes.root().get_unit(7), None);
    assert!(doc.apply(set(NodeId::new(5), 0)).is_err());
}

#[test]
fn only_numbers_and_arrays_have_units() {
    let array = Array::new(&[2], &[1.5f32, 2.5]).unwrap();
    for value in [1u8.into(), (-1i64).into(), 0.5f32.into(), array.into()] {
        let value: AttributeValue = value;
        assert!(value.can_have_unit(), "{value}");
    }
    for value in [true.into(), "1".into(), vec![1u8].into()] {
        let value: AttributeValue = value;
        assert!(!value.can_have_unit(), "{value}");
    }
}

#[test]
fn undo_and_redo() {
    for is_shared in [false, true] {
        let mut doc = start(yen);
        if is_shared {
            doc.mark_synced();
        }
        let edits: [(Edit, &str); 4] = [
            (euros, "1 EUR"),
            (|tx| tx.set_unit(ROOT, "price", "USD"), "1 USD"),
            (|tx| tx.remove_attribute(ROOT, "price"), "none"),
            (yen, "100 JPY"),
        ];
        let mut states = vec![price(&doc)];
        for (edit, expected) in edits {
            doc.transact(edit).unwrap();
            assert_eq!(price(&doc), expected);
            states.push(expected.to_string());
        }
        for _ in 0..2 {
            for expected in states.iter().rev().skip(1) {
                doc.undo();
                assert_eq!(price(&doc), *expected, "shared: {is_shared}");
            }
            for expected in &states[1..] {
                doc.redo();
                assert_eq!(price(&doc), *expected, "shared: {is_shared}");
            }
        }
    }
}

/// Single edits of the same unit are one step, also if the first one changes nothing
#[test]
fn undo_of_merged_edits() {
    for is_shared in [false, true] {
        let mut doc = start(yen);
        if is_shared {
            doc.mark_synced();
        }
        for unit in ["JPY", "EUR", "USD"] {
            doc.transact(|tx| tx.set_unit(ROOT, "price", unit)).unwrap();
        }
        let length = doc.num_operations();
        assert_eq!(length, start(yen).num_operations() + 1);
        assert_eq!(price(&doc), "100 USD");
        doc.undo();
        assert_eq!(price(&doc), "100 JPY", "shared: {is_shared}");
    }
}

/// Undo never leaves somebody's number with a unit that they didn't mean
#[test]
fn undo_after_edits_of_others() {
    let cases: [(Edit, Edit, &str); 7] = [
        // They changed the number, which they saw in euros
        (euros, |tx| tx.set_attribute(ROOT, "price", 2), "2 EUR"),
        (
            |tx| tx.set_unit(ROOT, "price", "EUR"),
            |tx| tx.set_attribute(ROOT, "price", 2),
            "2 EUR",
        ),
        // They changed the unit
        (
            |tx| tx.set_attribute(ROOT, "price", 1),
            |tx| tx.set_unit(ROOT, "price", "EUR"),
            "1 EUR",
        ),
        (
            euros,
            |tx| tx.set_attribute_with_unit(ROOT, "price", 1, "USD"),
            "1 USD",
        ),
        (euros, |tx| tx.remove_attribute(ROOT, "price"), "none"),
        // They set again what was there in the middle of the edit
        (
            |tx| {
                tx.set_attribute_with_unit(ROOT, "price", 1, "EUR")?;
                tx.set_attribute_with_unit(ROOT, "price", 2, "EUR")
            },
            |tx| tx.set_attribute_with_unit(ROOT, "price", 1, "EUR"),
            "1 EUR",
        ),
        // Something else
        (euros, |tx| tx.set_name(ROOT, "theirs"), "100 JPY"),
    ];
    for (i, (mine, theirs, expected)) in cases.into_iter().enumerate() {
        let mut doc = start(yen);
        doc.mark_synced();
        doc.transact(mine).unwrap();
        let mut saved = vec![];
        doc.write(&mut saved).unwrap();
        let mut other = Document::read(&mut saved.as_slice()).unwrap();
        other.mark_synced();
        let length = other.num_operations();
        other.transact(theirs).unwrap();
        let mut bytes = vec![];
        for operation in &other.journal.operations()[length..] {
            operation.write(&mut bytes).unwrap();
        }
        doc.append_operations(&bytes).unwrap();
        doc.undo();
        assert_eq!(price(&doc), expected, "case {i}");
    }
}

/// The elements would be put back into an array that is measured in something else now
#[test]
fn undo_in_an_array_with_another_unit() {
    let mut doc = Document::default();
    doc.transact(|tx| {
        let array = Array::new(&[3], &[1u8, 2, 3])?;
        tx.set_attribute_with_unit(ROOT, "price", array, "JPY")
    })
    .unwrap();
    doc.mark_synced();
    let nodes = |doc: &Document| dump_tree(&doc.nodes);
    let before = nodes(&doc);
    let update = |doc: &mut Document| {
        doc.transact(|tx| tx.update_array(ROOT, "price", &[1], &Array::new(&[1], &[7u8])?))
            .unwrap();
    };
    update(&mut doc);
    doc.undo();
    assert_eq!(nodes(&doc), before);
    update(&mut doc);
    let attribute = doc.nodes.attribute_names.get_index("price").unwrap();
    let mut theirs = vec![];
    let unit = "EUR".to_string();
    let set = Operation::SetUnit {
        node: ROOT,
        attribute,
        unit,
    };
    set.write(&mut theirs).unwrap();
    doc.append_operations(&theirs).unwrap();
    let now = nodes(&doc);
    doc.undo();
    assert_eq!(nodes(&doc), now);
}

#[test]
fn removed_nodes_and_old_history() {
    let mut doc = Document::default();
    let array = Array::new(&[2], &[1.5f32, 2.5]).unwrap();
    // More than what goes into one operation
    let large = Array::new(&[300_000], &vec![1u8; 300_000]).unwrap();
    let node = doc
        .transact(|tx| {
            let node = tx.add_node("", ROOT)?;
            tx.set_attribute_with_unit(node, "values", array, "Cel")?;
            tx.set_attribute_with_unit(node, "large", large, "m/s")?;
            tx.set_attribute_with_unit(node, "size", 5, "m")?;
            tx.set_attribute(node, "count", 5)?;
            Ok::<_, Error>(node)
        })
        .unwrap();
    doc.mark_synced();
    let before = dump_tree(&doc.nodes);
    assert_eq!(before.matches(" unit ").count(), 3, "{before}");
    assert!(
        before.contains("  set 3 i32 5\n  unit 3 \"m\"\n") || before.contains(" unit 2 \"m\"\n")
    );

    // Undo adds the node again with its units
    doc.transact(|tx| tx.remove_node(node)).unwrap();
    doc.undo();
    assert_eq!(dump_tree(&doc.nodes), before);

    let compacted = doc.compact(doc.revision()).unwrap().unwrap();
    assert_eq!(dump_tree(&compacted.nodes), before);
    let mut saved = vec![];
    compacted.write(&mut saved).unwrap();
    let again = Document::read(&mut saved.as_slice()).unwrap();
    assert_eq!(dump_tree(&again.nodes), before);
}

#[test]
fn differences() {
    let changed = |edit: Edit| {
        let mut doc = start(yen);
        let old = doc.nodes.clone();
        doc.transact(edit).unwrap();
        compare(&old, &doc.nodes)
            .into_iter()
            .map(|(_, d)| d)
            .collect::<Vec<_>>()
    };
    let only_unit = changed(|tx| tx.set_unit(ROOT, "price", "EUR"));
    match only_unit.as_slice() {
        [Difference::Unit { old, new, .. }] => {
            assert_eq!(old.as_deref(), Some("JPY"));
            assert_eq!(new.as_deref(), Some("EUR"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(changed(euros).len(), 2);
    assert_eq!(changed(yen).len(), 0);
    assert_eq!(changed(|tx| tx.remove_attribute(ROOT, "price")).len(), 1);
}

#[test]
fn by_name() {
    let mut doc = Document::default();
    let node = NewNode::new("item").set_with_unit("weight", 82.5, "kg");
    let id = doc
        .transact(|tx| tx.add(ROOT, node.set("count", 2)))
        .unwrap();
    let node = doc.nodes.node(id).unwrap();
    assert_eq!(
        (node.get("weight"), node.unit("weight")),
        (Some(82.5), Some("kg"))
    );
    assert_eq!((node.unit("count"), node.unit("other")), (None, None));
}
