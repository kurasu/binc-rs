//! What numbers and arrays are measured in (SP21), as people write it.

use binc::attributes::AttributeValue;
use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::transaction::Transaction;

/// Units of UCUM whose codes are not what people write. All others, and money, are shown as they are.
const SYMBOLS: [(&str, &str); 9] = [
    ("Cel", "°C"),
    ("[degF]", "°F"),
    ("deg", "°"),
    ("Ohm", "Ω"),
    ("um", "µm"),
    ("us", "µs"),
    ("ug", "µg"),
    ("m2", "m²"),
    ("m3", "m³"),
];

/// A unit as people write it, such as °C for `Cel`
pub fn describe_unit(unit: &str) -> &str {
    let symbol = SYMBOLS.iter().find(|(code, _)| *code == unit);
    symbol.map_or(unit, |(_, symbol)| symbol)
}

/// The code of the unit that an attribute has. `None` as well if its value is one for which that means nothing.
pub fn unit_of(node: &Node, attribute: usize) -> Option<&str> {
    let value = node.get_attribute(attribute)?;
    node.get_unit(attribute).filter(|_| value.can_have_unit())
}

/// The text for a value, followed by its unit, if it has one
pub fn with_unit(text: String, node: &Node, attribute: usize) -> String {
    match unit_of(node, attribute) {
        Some(unit) => format!("{text} {}", describe_unit(unit)),
        None => text,
    }
}

/// Set an attribute. If it has a unit, that is written as well: if two people change it at once, the later one wins with
/// the number and the unit.
pub fn set_value(
    tx: &mut Transaction,
    node: NodeId,
    attribute: &str,
    value: impl Into<AttributeValue>,
) -> Result<(), Error> {
    let value = value.into();
    let nodes = tx.nodes();
    let unit = nodes.node(node).and_then(|n| n.unit(attribute));
    match unit.filter(|_| value.can_have_unit()).map(str::to_string) {
        Some(unit) => tx.set_attribute_with_unit(node, attribute, value, &unit),
        None => tx.set_attribute(node, attribute, value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::operation::Operation;
    use binc_repo::Repo;

    #[test]
    fn units() {
        const ROOT: NodeId = NodeId::ROOT_NODE;
        let doc = Repo::new().create();
        doc.transact(|tx| tx.set_attribute_with_unit(ROOT, "outside", 21.5, "Cel"))
            .unwrap();
        doc.transact(|tx| set_value(tx, ROOT, "outside", 22.5))
            .unwrap();
        doc.transact(|tx| {
            set_value(tx, ROOT, "count", 3)?;
            tx.set_attribute_with_unit(ROOT, "note", "warm", "Cel")
        })
        .unwrap();
        let view = doc.view();
        let root = view.nodes().root();
        let shown = |name| {
            let id = view.nodes().attribute_names.get_index(name).unwrap();
            with_unit(root.get_attribute(id).unwrap().to_string(), root, id)
        };
        assert_eq!(shown("outside"), "22.5 °C");
        assert_eq!(shown("count"), "3");
        assert_eq!(shown("note"), "warm");
        // The second edit has written the unit again
        let timeline = doc.timeline();
        let operations = timeline.operations(0..timeline.revision()).iter();
        let units = operations.filter(|o| matches!(o, Operation::SetUnit { .. }));
        assert_eq!(units.count(), 3);
        assert_eq!(describe_unit("EUR"), "EUR");
    }
}
