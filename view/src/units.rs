//! What numbers and arrays are measured in (SP21), and exact numbers with digits behind the point (SP24), as people write them.

use crate::references::describe_value;
use binc::attributes::{AttributeValue, FromValue};
use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_store::{Node, NodeStore};
use binc::transaction::Transaction;
use binc::unit::Decimal;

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
    let unit = node.get_unit(attribute)?;
    (value.can_have_unit() && !unit.code.is_empty()).then_some(&*unit.code)
}

/// How many digits of an attribute are behind the point. 0 as well if that means nothing for its value.
pub fn digits_of(node: &Node, attribute: usize) -> u8 {
    let value = node.get_attribute(attribute);
    match node.get_unit(attribute) {
        Some(unit) if value.is_some_and(AttributeValue::can_have_digits) => unit.digits,
        _ => 0,
    }
}

/// The same as [`digits_of`], by the name of the attribute
pub fn digits_by_name(nodes: &NodeStore, id: NodeId, name: &str) -> u8 {
    let node = nodes.get(id).zip(nodes.attribute_names.get_index(name));
    node.map_or(0, |(node, key)| digits_of(node, key))
}

/// A number with its point, if so many digits are behind that
fn with_point(value: &AttributeValue, digits: u8) -> Option<Decimal> {
    Decimal::from_value_with_digits(value, digits).filter(|_| digits > 0)
}

/// A value as a text without its unit, as it can be typed
pub fn plain_text(value: &AttributeValue, digits: u8) -> String {
    match with_point(value, digits) {
        Some(number) => number.to_string(),
        None => value.to_string(),
    }
}

/// The value of an attribute as people read it, such as `19.99 EUR` or `21.5 °C`. Empty if there is none.
pub fn describe_attribute(nodes: &NodeStore, node: &Node, attribute: usize) -> String {
    let Some(value) = node.get_attribute(attribute) else {
        return String::new();
    };
    let text = match with_point(value, digits_of(node, attribute)) {
        Some(number) => number.to_string(),
        None => describe_value(nodes, value),
    };
    match unit_of(node, attribute) {
        Some(unit) => format!("{text} {}", describe_unit(unit)),
        None => text,
    }
}

/// Set an attribute. If it has a unit, that is written as well: if two people change it at once, the later one wins with
/// the number and the unit. Without `digits`, as many as before are behind the point.
pub fn set_value(
    tx: &mut Transaction,
    node: NodeId,
    attribute: &str,
    value: impl Into<AttributeValue>,
    digits: Option<u8>,
) -> Result<(), Error> {
    let value = value.into();
    let old = tx.nodes().node(node).and_then(|n| n.unit(attribute));
    let mut unit = old.cloned().unwrap_or_default();
    unit.digits = match value.can_have_digits() {
        true => digits.unwrap_or(unit.digits),
        false => 0,
    };
    match value.can_have_unit() && (old.is_some() || !unit.is_none()) {
        true => tx.set_attribute_with_unit(node, attribute, value, unit),
        false => tx.set_attribute(node, attribute, value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::operation::Operation;
    use binc::unit::Unit;
    use binc_repo::Repo;

    #[test]
    fn units() {
        const ROOT: NodeId = NodeId::ROOT_NODE;
        let doc = Repo::new().create();
        doc.transact(|tx| tx.set_attribute_with_unit(ROOT, "outside", 21.5, "Cel"))
            .unwrap();
        doc.transact(|tx| set_value(tx, ROOT, "outside", 22.5, None))
            .unwrap();
        doc.transact(|tx| {
            set_value(tx, ROOT, "count", 3, None)?;
            set_value(tx, ROOT, "version", 110, Some(2))?;
            tx.set_decimal(ROOT, "price", "19.99".parse().unwrap(), "EUR")?;
            set_value(tx, ROOT, "price", 2000u16, None)?;
            tx.set_attribute_with_unit(ROOT, "float", 2.5, Unit::new("EUR", 2))?;
            tx.set_attribute_with_unit(ROOT, "note", "warm", "Cel")
        })
        .unwrap();
        let view = doc.view();
        let root = view.nodes().root();
        let shown = |name| {
            let id = view.nodes().attribute_names.get_index(name).unwrap();
            describe_attribute(view.nodes(), root, id)
        };
        assert_eq!(shown("outside"), "22.5 °C");
        assert_eq!(shown("count"), "3");
        assert_eq!(shown("note"), "warm");
        assert_eq!(shown("version"), "1.10");
        assert_eq!(shown("price"), "20.00 EUR");
        assert_eq!(shown("float"), "2.5 EUR");
        // The second edit has written the unit again
        let timeline = doc.timeline();
        let operations = timeline.operations(0..timeline.revision()).iter();
        let units = operations.filter(|o| matches!(o, Operation::SetUnit { .. }));
        assert_eq!(units.count(), 7);
        assert_eq!(describe_unit("EUR"), "EUR");
    }
}
