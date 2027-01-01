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
use binc::unit::{Decimal, Unit};

const ROOT: NodeId = NodeId::ROOT_NODE;

type Edit = fn(&mut Transaction) -> Result<(), Error>;

/// The value and the unit of "price" of the root
fn price(doc: &Document) -> String {
    let nodes = &doc.nodes;
    let Some(id) = nodes.attribute_names.get_index("price") else {
        return "none".to_string();
    };
    match nodes.root().get_attribute(id) {
        Some(value) => match nodes.root().get_unit(id) {
            Some(unit) if unit.digits > 0 => format!("{value} {unit}/{}", unit.digits),
            Some(unit) => format!("{value} {unit}"),
            None => format!("{value} -"),
        },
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

fn cents(tx: &mut Transaction) -> Result<(), Error> {
    tx.set_decimal(ROOT, "price", "19.99".parse().unwrap(), "EUR")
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
        unit: "m".into(),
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
        let edits: [(Edit, &str); 7] = [
            (euros, "1 EUR"),
            (cents, "1999 EUR/2"),
            // Only the digits
            (
                |tx| tx.set_unit(ROOT, "price", Unit::new("EUR", 3)),
                "1999 EUR/3",
            ),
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
    let cases: [(Edit, Edit, &str); 9] = [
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
        // They changed the digits, or the number that has them
        (
            cents,
            |tx| tx.set_attribute_with_unit(ROOT, "price", 1999, "EUR"),
            "1999 EUR",
        ),
        (
            cents,
            |tx| tx.set_decimal(ROOT, "price", "5.00".parse().unwrap(), "EUR"),
            "500 EUR/2",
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
    let unit = "EUR".into();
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
            tx.set_decimal(node, "price", "19.99".parse().unwrap(), "EUR")?;
            tx.set_decimal(node, "version", "1.10".parse().unwrap(), "")?;
            tx.set_attribute(node, "count", 5)?;
            Ok::<_, Error>(node)
        })
        .unwrap();
    doc.mark_synced();
    let before = dump_tree(&doc.nodes);
    assert_eq!(before.matches(" unit ").count(), 5, "{before}");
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
            assert_eq!(old, &Some("JPY".into()));
            assert_eq!(new, &Some("EUR".into()));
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
        (Some(82.5), Some(&"kg".into()))
    );
    assert_eq!((node.unit("count"), node.unit("other")), (None, None));
}

/// A number with digits behind the point is never read as a hundred times as much
#[test]
fn exact_numbers() {
    let mut doc = Document::default();
    doc.transact(|tx| {
        let price = "19.99".parse().unwrap();
        tx.add(
            ROOT,
            NewNode::new("item").set_decimal("price", price, "EUR"),
        )?;
        cents(tx)?;
        tx.set_attribute_with_unit(ROOT, "small", 5u8, Unit::new("EUR", 2))?;
        tx.set_attribute_with_unit(ROOT, "count", 5u8, "kg")?;
        // Digits mean nothing for a float, or for a text
        tx.set_attribute_with_unit(ROOT, "float", 19.99, Unit::new("EUR", 2))?;
        tx.set_attribute_with_unit(ROOT, "text", "19", Unit::new("EUR", 2))?;
        let prices = Array::new(&[2], &[1999i64, 50])?;
        tx.set_attribute_with_unit(ROOT, "prices", prices, Unit::new("EUR", 2))
    })
    .unwrap();
    let root = doc.nodes.node(ROOT).unwrap();
    let decimal = |name| root.get::<Decimal>(name).map(|d| d.to_string());
    let text = |text: &str| Some(text.to_string());
    assert_eq!(decimal("price"), text("19.99"));
    assert_eq!(decimal("small"), text("0.05"));
    assert_eq!(decimal("count"), text("5"));
    assert_eq!((decimal("float"), decimal("text")), (None, None));
    let item = root.children().next().unwrap();
    assert_eq!(item.get::<Decimal>("price"), root.get("price"));

    assert_eq!(root.get("price"), Some(19.99));
    assert_eq!(root.get("small"), Some(0.05f32));
    assert_eq!(root.get("float"), Some(19.99));
    assert_eq!(root.get("text"), Some("19"));
    assert_eq!(root.get::<i64>("price"), None);
    assert_eq!(root.get::<u8>("small"), None);
    assert_eq!(root.get("count"), Some(5u8));
    assert!(root.get::<Array>("prices").is_some());

    // What is stored is there as well
    let value: &AttributeValue = root.get("price").unwrap();
    assert!(value.is_same(&1999i64.into()));
    assert_eq!(root.unit("price"), Some(&Unit::new("EUR", 2)));
}

/// Larger than what 64 bits can have, with and without a sign
#[test]
fn the_largest_exact_numbers() {
    let set = |text: &str| {
        let mut doc = Document::default();
        let result = doc.transact(|tx| tx.set_decimal(ROOT, "price", text.parse().unwrap(), ""));
        result.map(|()| price(&doc))
    };
    assert_eq!(
        set("184467440737095516.15").unwrap(),
        "18446744073709551615 /2"
    );
    assert!(matches!(set("184467440737095516.16"), Err(Error::TooLarge)));
    assert_eq!(
        set("-92233720368547758.08").unwrap(),
        "-9223372036854775808 /2"
    );
    assert!(matches!(set("-92233720368547758.09"), Err(Error::TooLarge)));
}
