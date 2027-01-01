//! Values, nodes, comments and changes as JSON. `docs/cli.md` describes it.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use binc::array::{Array, ElementType};
use binc::attributes::{AttributeValue, I24Ext, Image, U24Ext};
use binc::comments::Comment;
use binc::diff::Difference;
use binc::node_id::NodeId;
use binc::node_store::{Node, NodeStore};
use binc::operation::Operation;
use binc::source::Source;
use binc::unit::Unit;
use binc_repo::{LogEntry, View};
use binc_view::changes::{describe_difference, describe_edits, describe_operation};
use binc_view::input::{Known, Typed, parse_number};
use binc_view::references::reference_target;
use binc_view::units::{digits_of, plain_text, unit_of};
use serde_json::{Map, Number, Value, json};

/// Whether images, binaries and arrays have their contents, or only their size
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contents {
    All,
    Sizes,
}

/// An array with zeros takes no memory, but as JSON it would
const LARGEST_ARRAY: usize = 1 << 28;

const FORMATS: [(&str, u64); 4] = [
    ("png", Image::PNG),
    ("jpeg", Image::JPEG),
    ("gif", Image::GIF),
    ("webp", Image::WEBP),
];

fn element_type(name: &str) -> Option<ElementType> {
    let mut all = (0..256).filter_map(ElementType::from_number);
    all.find(|e| e.name() == name)
}

/// JSON has no infinity and nothing that is not a number, so those are texts
fn float(value: f64, text: String) -> Value {
    Number::from_f64(value).map_or(Value::String(text), Value::Number)
}

/// A value with its type, so that it can be read again as it was. The nodes are those of its document.
pub fn value(
    nodes: &NodeStore,
    value: &AttributeValue,
    contents: Contents,
) -> Result<Value, String> {
    let (type_name, value): (_, Value) = match value {
        AttributeValue::String(s) => ("string", s.as_str().into()),
        AttributeValue::Bool(b) => ("bool", (*b).into()),
        AttributeValue::Uuid(u) => ("uuid", u.to_string().into()),
        AttributeValue::Time(t) => ("time", t.to_string().into()),
        AttributeValue::Reference(reference) => {
            let mut object = json!({
                "type": "reference",
                "value": reference_target(nodes, reference),
                "node": reference.node.index(),
                "name": reference.name,
            });
            if let Some((id, source)) = reference
                .source
                .and_then(|id| Some((id, nodes.source(id)?)))
            {
                object["source"] = self::source(id, source);
            }
            return Ok(object);
        }
        AttributeValue::U8(n) => ("u8", (*n).into()),
        AttributeValue::U16(n) => ("u16", (*n).into()),
        AttributeValue::U24(n) => ("u24", n.to_u32().into()),
        AttributeValue::U32(n) => ("u32", (*n).into()),
        // JavaScript would round them
        AttributeValue::U64(n) => ("u64", n.to_string().into()),
        AttributeValue::I8(n) => ("i8", (*n).into()),
        AttributeValue::I16(n) => ("i16", (*n).into()),
        AttributeValue::I24(n) => ("i24", n.to_i32().into()),
        AttributeValue::I32(n) => ("i32", (*n).into()),
        AttributeValue::I64(n) => ("i64", n.to_string().into()),
        AttributeValue::F32(n) => {
            // The shortest text for it, and not the digits that it has with 64 bits
            let short = n.to_string().parse().unwrap_or(f64::from(*n));
            ("f32", float(short, n.to_string()))
        }
        AttributeValue::F64(n) => ("f64", float(*n, n.to_string())),
        AttributeValue::Binary(data) => {
            let mut object = json!({"type": "binary", "size": data.len()});
            if contents == Contents::All {
                object["value"] = BASE64_STANDARD.encode(data).into();
            }
            return Ok(object);
        }
        AttributeValue::Image(image) => {
            let format = FORMATS.iter().find(|(_, number)| *number == image.format);
            let format = format.map_or(Value::from(image.format), |(name, _)| (*name).into());
            let mut object = json!({"type": "image", "format": format, "size": image.data.len()});
            if contents == Contents::All {
                object["value"] = BASE64_STANDARD.encode(&image.data).into();
            }
            return Ok(object);
        }
        // Without the formats, as long as there is no decision about them (SP19)
        AttributeValue::Text(text) => ("text", text.to_string().into()),
        AttributeValue::Array(array) => {
            let mut object = json!({
                "type": "array",
                "element": array.element().name(),
                "shape": array.size(),
                "size": array.byte_length(),
            });
            if contents == Contents::All {
                if array.byte_length() > LARGEST_ARRAY {
                    let size = array.byte_length();
                    return Err(format!("an array with {size} bytes is too large for JSON"));
                }
                object["value"] = BASE64_STANDARD.encode(array.to_bytes()).into();
            }
            return Ok(object);
        }
    };
    Ok(json!({"type": type_name, "value": value}))
}

/// The value of an attribute, with its unit (SP21) and the digits behind the point (SP24), if it has them. Such a number is a
/// text, because most readers of JSON would make a float out of it.
pub fn attribute(
    nodes: &NodeStore,
    node: &Node,
    attribute: usize,
    contents: Contents,
) -> Result<Value, String> {
    let value = node.get_attribute(attribute).ok_or("it is not there")?;
    let mut object = self::value(nodes, value, contents)?;
    if let Some(unit) = unit_of(node, attribute) {
        object["unit"] = unit.into();
    }
    let digits = digits_of(node, attribute);
    if digits > 0 {
        object["digits"] = digits.into();
        if !matches!(value, AttributeValue::Array(_)) {
            object["value"] = plain_text(value, digits).into();
        }
    }
    Ok(object)
}

/// A document that another one refers to
pub fn source(id: usize, source: &Source) -> Value {
    json!({
        "id": id,
        "document": source.document.to_string(),
        "name": source.name,
        "address": source.address,
    })
}

/// A value that somebody wrote: with a type as above, or as an ordinary value of JSON. That gets the type that is `known`, or
/// else the one that it looks like. Also returns how many digits are behind the point, or `None` for an array that doesn't say.
pub fn parse_value(
    value: &Value,
    known: Option<Known>,
) -> Result<(AttributeValue, Option<u8>), String> {
    let wanted = match value.get("digits") {
        None => None,
        Some(digits) => {
            let digits = digits.as_u64().and_then(|n| n.try_into().ok());
            Some(digits.ok_or("the digits have to be a whole number from 0 to 255")?)
        }
    };
    let digits = wanted.or(known.map(|known| known.digits)).unwrap_or(0);
    let known = known.map(|known| known.type_name);
    let (value, digits) = parse_with_digits(value, known, digits)?;
    if wanted.is_some_and(|digits| digits > 0) && !value.can_have_digits() {
        return Err("only a whole number can have digits behind the point".to_string());
    }
    Ok(match value {
        AttributeValue::Array(_) => (value, wanted),
        value => (value, Some(digits)),
    })
}

fn parse_with_digits(
    value: &Value,
    known: Option<&'static str>,
    digits: u8,
) -> Result<(AttributeValue, u8), String> {
    let as_type = |type_name: &str, value: &Value| {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Bool(_) | Value::Number(_) => value.to_string(),
            _ => return Err(format!("“{value}” is not a value of the type {type_name}")),
        };
        match (type_name, value) {
            // Not as somebody would type it, where quotes can be around it
            ("string", _) => Ok((text.into(), 0)),
            _ => match parse_number(type_name, &text, digits)? {
                Typed::Value(value, digits) => Ok((value, digits)),
                _ => Err(format!(
                    "a value of the type {type_name} is written as an object"
                )),
            },
        }
    };
    if let Value::Object(object) = value {
        return parse_object(object, as_type);
    }
    if let Some(type_name) = known.filter(|t| !matches!(*t, "image" | "binary" | "reference")) {
        return as_type(type_name, value);
    }
    let value = match value {
        Value::String(text) => text.as_str().into(),
        Value::Bool(value) => (*value).into(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(n), _, _) => n.into(),
            (_, Some(n), _) => n.into(),
            (_, _, Some(n)) => n.into(),
            _ => return Err(format!("{n} is not a number for a document")),
        },
        Value::Null => {
            return Err("null is not a value. To remove an attribute, use unset".to_string());
        }
        _ => return Err("a list is not a value. An array is an object with a type".to_string()),
    };
    Ok((value, 0))
}

fn parse_object(
    object: &Map<String, Value>,
    as_type: impl Fn(&str, &Value) -> Result<(AttributeValue, u8), String>,
) -> Result<(AttributeValue, u8), String> {
    let text = |key: &str| object.get(key).and_then(Value::as_str);
    let example = r#"such as {"type": "u8", "value": 40}"#;
    let type_name =
        text("type").ok_or(format!("a value that is an object has a type, {example}"))?;
    let Some(value) = object.get("value") else {
        return Err(match object.contains_key("size") {
            true => "this has only the size and not the contents, which export writes".to_string(),
            false => format!("an object for a value needs the value, {example}"),
        });
    };
    let bytes = || {
        let error = || "the contents have to be Base64".to_string();
        let text = value.as_str().ok_or_else(error)?;
        BASE64_STANDARD.decode(text).map_err(|_| error())
    };
    match type_name {
        "binary" => Ok((bytes()?.into(), 0)),
        "image" => {
            let data = bytes()?;
            let image = match object.get("format") {
                None => Image::new(data).ok_or("the image is not a PNG, JPEG, GIF or WebP")?,
                Some(format) => {
                    let known = FORMATS
                        .iter()
                        .find(|(name, _)| format.as_str() == Some(name));
                    let format = known.map(|(_, number)| *number).or(format.as_u64());
                    let format = format.ok_or("this format of images is unknown")?;
                    let data = data.into();
                    Image { format, data }
                }
            };
            Ok((image.into(), 0))
        }
        "array" => {
            let element = text("element").and_then(element_type);
            let element = element.ok_or("the type of the elements is missing or unknown")?;
            let shape = object.get("shape").and_then(Value::as_array);
            let shape = shape
                .into_iter()
                .flatten()
                .map(|n| n.as_u64()?.try_into().ok());
            let shape: Option<Vec<usize>> = shape.collect();
            let shape = shape
                .filter(|s| !s.is_empty())
                .ok_or("the shape is missing or wrong")?;
            let array = Array::from_bytes(element, &shape, &bytes()?);
            Ok((array.map_err(|e| e.to_string())?.into(), 0))
        }
        _ => as_type(type_name, value),
    }
}

pub fn comment(comment: &Comment) -> Value {
    let mut object = Map::new();
    let mut set = |key: &str, value: Value| object.insert(key.to_string(), value);
    set("id", comment.id.index().into());
    if let Some(parent) = comment.parent {
        set("answers", parent.index().into());
    }
    set("author", comment.author.as_str().into());
    set("time", comment.time.into());
    // It is only here because there are answers
    match comment.is_removed {
        true => set("removed", true.into()),
        false => set("text", comment.text.as_str().into()),
    };
    if comment.edited != 0 {
        set("edited", comment.edited.into());
    }
    set("resolved", comment.is_resolved.into());
    object.into()
}

/// Everything about a node, without what is below it
pub fn node(view: &View, node: &Node, contents: Contents) -> Result<Map<String, Value>, String> {
    let mut object = Map::new();
    let mut set = |key: &str, value: Value| object.insert(key.to_string(), value);
    set("id", node.id.index().into());
    if let Some(parent) = node.parent {
        set("parent", parent.index().into());
    }
    if node.type_id.is_some() {
        set("type", view.type_name(node.type_id).into());
    }
    if let Some(name) = node.get_name() {
        set("name", name.into());
    }
    let tags: Vec<_> = node.tags.iter().map(|tag| view.tag_name(*tag)).collect();
    set("tags", tags.into());
    let mut attributes = Map::new();
    for attribute in node.attributes.iter() {
        let name = view.attribute_name(attribute.key);
        let json = self::attribute(view.nodes(), node, attribute.key, contents);
        let json = json.map_err(|e| format!("{name} of node {}: {e}", node.id))?;
        attributes.insert(name, json);
    }
    set("attributes", attributes.into());
    let comments = view.nodes().discussions(node.id).into_iter();
    let comments: Vec<_> = comments.map(|(_, c)| comment(c)).collect();
    set("comments", comments.into());
    let children: Vec<_> = node.children.iter().map(NodeId::index).collect();
    set("children", children.into());
    Ok(object)
}

/// A transaction or snapshot, without its edits
pub fn entry(view: &View, entry: &LogEntry) -> Map<String, Value> {
    let kind = match (entry.is_snapshot, entry.is_beginning) {
        (true, _) => "snapshot",
        (_, true) => "beginning",
        _ => "transaction",
    };
    let value = json!({
        "revision": entry.range.as_ref().map(|r| r.end),
        "kind": kind,
        "author": entry.info.author,
        "time": entry.info.time,
        "message": entry.info.message,
        "edits": entry.count,
        "text": describe_edits(view, entry),
    });
    match value {
        Value::Object(object) => object,
        _ => unreachable!("it was written as an object"),
    }
}

/// The node that an operation is about
fn changed_node(view: &View, operation: &Operation) -> Option<NodeId> {
    let of_comment = |id| Some(view.nodes().comment(id)?.node);
    match operation {
        Operation::AddNode { id, .. }
        | Operation::MoveNode { id, .. }
        | Operation::RemoveNode { id } => Some(*id),
        Operation::SetType { node, .. }
        | Operation::SetName { node, .. }
        | Operation::SetAttribute { node, .. }
        | Operation::SetArray { node, .. }
        | Operation::UpdateArray { node, .. }
        | Operation::SpliceArray { node, .. }
        | Operation::RemoveAttribute { node, .. }
        | Operation::SetUnit { node, .. }
        | Operation::SetTag { node, .. }
        | Operation::RemoveTag { node, .. }
        | Operation::AddComment { node, .. } => Some(*node),
        Operation::SetCommentText { id, .. }
        | Operation::ResolveComment { id, .. }
        | Operation::RemoveComment { id, .. } => of_comment(*id),
        _ => None,
    }
}

/// The edits of a transaction, without those that only give a name to an id
pub fn edits(view: &View, operations: &[Operation]) -> Vec<(Option<NodeId>, String)> {
    let is_shown = |operation: &&Operation| {
        !matches!(
            operation,
            Operation::Transaction { .. }
                | Operation::Snapshot { .. }
                | Operation::Checkpoint { .. }
                | Operation::DefineTypeName { .. }
                | Operation::DefineAttributeName { .. }
                | Operation::DefineTagName { .. }
        )
    };
    let shown = operations.iter().filter(is_shown);
    shown
        .map(|o| (changed_node(view, o), describe_operation(view, o)))
        .collect()
}

pub fn difference(
    old: &View,
    new: &View,
    id: NodeId,
    difference: &Difference,
) -> Map<String, Value> {
    let mut object = Map::new();
    let mut set = |key: &str, value: Value| object.insert(key.to_string(), value);
    set("node", id.index().into());
    let of = |view: &View, value: &Option<AttributeValue>| match value {
        Some(v) => self::value(view.nodes(), v, Contents::Sizes).unwrap_or_default(),
        None => Value::Null,
    };
    let type_name =
        |view: &View, id: &Option<usize>| -> Value { id.map(|id| view.type_name(Some(id))).into() };
    let (kind, fields) = match difference {
        Difference::Added => ("added", vec![]),
        Difference::Removed => ("removed", vec![]),
        Difference::Moved => ("moved", vec![]),
        Difference::Name { old, new } => {
            let fields = vec![("old", old.clone().into()), ("new", new.clone().into())];
            ("name", fields)
        }
        Difference::Type {
            old: before,
            new: after,
        } => {
            let fields = vec![
                ("old", type_name(old, before)),
                ("new", type_name(new, after)),
            ];
            ("type", fields)
        }
        Difference::Attribute {
            id,
            old: before,
            new: after,
        } => {
            let name = new.attribute_name(*id).into();
            let fields = vec![
                ("attribute", name),
                ("old", of(old, before)),
                ("new", of(new, after)),
            ];
            ("attribute", fields)
        }
        Difference::Unit {
            id,
            old: before,
            new: after,
        } => {
            let code = |unit: &Option<Unit>| match unit {
                Some(unit) if !unit.code.is_empty() => unit.code.to_string().into(),
                _ => Value::Null,
            };
            let digits = |unit: &Option<Unit>| unit.as_ref().map_or(0, |unit| unit.digits).into();
            let fields = vec![
                ("attribute", new.attribute_name(*id).into()),
                ("old", code(before)),
                ("new", code(after)),
                ("old_digits", digits(before)),
                ("new_digits", digits(after)),
            ];
            ("unit", fields)
        }
        Difference::Tag { id, is_set } => {
            let key = if *is_set { "new" } else { "old" };
            ("tag", vec![(key, new.tag_name(*id).into())])
        }
        Difference::Comment { old, new } => {
            let of = |c: &Option<Comment>| c.as_ref().map_or(Value::Null, comment);
            ("comment", vec![("old", of(old)), ("new", of(new))])
        }
    };
    set("change", kind.into());
    for (key, value) in fields {
        set(key, value);
    }
    set(
        "text",
        describe_difference(old, new, id, difference).0.into(),
    );
    object
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::attributes::attribute_type;
    use binc::time::{Time, TimeKind};

    fn type_only(type_name: &'static str) -> Option<Known> {
        Some(Known {
            type_name,
            digits: 0,
        })
    }

    fn is_same(value: AttributeValue) {
        let json = self::value(&NodeStore::default(), &value, Contents::All).unwrap();
        let text = json.to_string();
        let again = parse_value(&serde_json::from_str(&text).unwrap(), type_only("bool"));
        let (again, _) = again.unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(attribute_type(&again), attribute_type(&value), "{text}");
        assert_eq!(format!("{again:?}"), format!("{value:?}"), "{text}");
    }

    #[test]
    fn values_stay_the_same() {
        for value in [
            "\"40\"".into(),
            true.into(),
            uuid::Uuid::from_u128(5).into(),
            Time::moment(-1).unwrap().into(),
            Time::clock(1, "Europe/Berlin").unwrap().into(),
            Time::length_in_days(-3).into(),
            Time::new(TimeKind::Unknown(99), 5, "\"]").unwrap().into(),
            u8::MAX.into(),
            u16::MAX.into(),
            u32::MAX.into(),
            u64::MAX.into(),
            i8::MIN.into(),
            i16::MIN.into(),
            AttributeValue::int24(-5).unwrap(),
            i32::MIN.into(),
            i64::MIN.into(),
            0.1f32.into(),
            f32::NEG_INFINITY.into(),
            f32::MIN_POSITIVE.into(),
            (-0.0f64).into(),
            1e300.into(),
            f64::NAN.into(),
            vec![0u8, 255].into(),
            Image::new(*b"GIF89a").unwrap().into(),
            Image {
                format: 99,
                data: [1u8].into(),
            }
            .into(),
            Array::new(&[2, 2], &[1.5f32, 0.0, -1.0, 2.0])
                .unwrap()
                .into(),
            Array::new(&[0], &[0u8; 0]).unwrap().into(),
        ] {
            is_same(value);
        }
        // Many more, because the text of an f32 goes through an f64
        let mut bits = 1u32;
        for _ in 0..200_000 {
            bits = bits.wrapping_mul(0x9E37_79B1).wrapping_add(12345);
            let value = f32::from_bits(bits);
            let json = self::value(&NodeStore::default(), &value.into(), Contents::All).unwrap();
            let Ok((AttributeValue::F32(again), _)) = parse_value(&json, None) else {
                panic!("{json}");
            };
            assert!(again.to_bits() == bits || value.is_nan(), "{value} {json}");
        }
    }

    #[test]
    fn written_by_hand() {
        let parse = |json: Value, known| {
            let read = parse_value(&json, known);
            read.map(|(v, _)| (attribute_type(&v).to_string(), v.to_string()))
        };
        for (json, known, kind, text) in [
            (json!(40), None, "I64", "40"),
            (json!(40), Some("u8"), "U8", "40"),
            (json!("40"), Some("u8"), "U8", "40"),
            (json!(40), Some("string"), "String", "40"),
            (json!("40"), None, "String", "40"),
            (json!("\"40\""), None, "String", "\"40\""),
            (json!(1.5), None, "F64", "1.5"),
            (json!("2027-03-20"), Some("time"), "Time", "2027-03-20"),
            (json!("2027-03-20"), None, "String", "2027-03-20"),
            (json!(u64::MAX), None, "U64", "18446744073709551615"),
            (json!({"type": "u8", "value": 4}), Some("bool"), "U8", "4"),
            (json!({"type": "u24", "value": 4}), None, "U24", "4"),
        ] {
            let expected = (kind.to_string(), text.to_string());
            let known = known.and_then(type_only);
            assert_eq!(parse(json.clone(), known), Ok(expected), "{json}");
        }
        for json in [
            json!(null),
            json!([1]),
            json!({"value": 1}),
            json!({"type": "u8"}),
            json!({"type": "u8", "value": 300}),
            json!({"type": "time", "value": 300}),
            json!({"type": "u8", "value": [1]}),
            json!({"type": "binary", "size": 3}),
            json!({"type": "binary", "value": "?"}),
            json!({"type": "image", "value": "AAAA"}),
            json!({"type": "nothing", "value": "AAAA"}),
            json!({"type": "array", "element": "u8", "shape": [2], "value": "AAAA"}),
            json!({"type": "array", "element": "x", "shape": [3], "value": "AAAA"}),
        ] {
            assert!(parse(json.clone(), None).is_err(), "{json}");
        }
        assert!(parse(json!(300), type_only("u8")).is_err());
    }

    /// What is stored, and how many digits are behind the point
    #[test]
    fn exact_numbers() {
        let parse = |json: Value, digits| {
            let type_name = "u16";
            let read = parse_value(&json, Some(Known { type_name, digits }));
            read.map(|(v, digits)| (attribute_type(&v).to_string(), v.to_string(), digits))
        };
        for (json, digits, kind, stored, expected) in [
            (json!(20), 2, "U16", "2000", 2),
            (json!("19.99"), 2, "U16", "1999", 2),
            (json!(19.99), 2, "U16", "1999", 2),
            (json!({"type": "i32", "value": "19.9"}), 2, "I32", "1990", 2),
            (
                json!({"type": "i32", "value": "1.5", "digits": 1}),
                0,
                "I32",
                "15",
                1,
            ),
            (
                json!({"type": "i32", "value": 20, "digits": 0}),
                2,
                "I32",
                "20",
                0,
            ),
            (
                json!({"type": "decimal", "value": "1.50"}),
                0,
                "I64",
                "150",
                2,
            ),
            (json!({"type": "f64", "value": 1.5}), 2, "F64", "1.5", 0),
        ] {
            let expected = (kind.to_string(), stored.to_string(), Some(expected));
            assert_eq!(parse(json.clone(), digits), Ok(expected), "{json}");
        }
        let array = json!({"type": "array", "element": "u8", "shape": [1], "value": "AA=="});
        assert_eq!(parse(array, 2).unwrap().2, None);
        for json in [
            json!(19.999),
            json!(1000),
            json!({"type": "i32", "value": 1, "digits": 256}),
            json!({"type": "i32", "value": 1, "digits": "2"}),
            json!({"type": "f64", "value": 1.5, "digits": 2}),
            json!({"type": "string", "value": "1.5", "digits": 2}),
        ] {
            assert!(parse(json.clone(), 2).is_err(), "{json}");
        }
    }
}
