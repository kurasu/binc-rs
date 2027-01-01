//! With the example files of the conventions for places and organizations

use binc::document::Document;
use binc::node_id::NodeId;
use binc_conventions::place::{MEMBER_OF, Position, address, position};
use serde_json::Value;
use std::fs;
use std::path::Path;

fn read(name: &str) -> (Document, Value) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/conventions/examples");
    let file = fs::read(folder.join(format!("{name}.binc"))).unwrap();
    let expected = fs::read_to_string(folder.join(format!("{name}.json"))).unwrap();
    let document = Document::read(&mut file.as_slice()).unwrap();
    (document, serde_json::from_str(&expected).unwrap())
}

fn node(found: &Value) -> NodeId {
    NodeId::new(found["node"].as_u64().unwrap() as usize)
}

#[test]
fn addresses_and_positions() {
    let (document, expected) = read("places");
    let mut waiting: Vec<_> = expected["places"].as_array().unwrap().iter().collect();
    let mut count = 0;
    while let Some(place) = waiting.pop() {
        let id = node(place);
        let expected = place.get("position").and_then(Value::as_str);
        let expected = expected.map(|p| Position::read(p).unwrap());
        assert_eq!(position(&document.nodes, id), expected, "{place}");
        let expected = place.get("address").and_then(Value::as_str);
        assert_eq!(address(&document.nodes, id), expected, "{place}");
        waiting.extend(place["parts"].as_array().into_iter().flatten());
        count += 1;
    }
    assert_eq!(count, 9);
}

#[test]
fn organizations_of_people() {
    let (document, expected) = read("organizations");
    for person in expected["people"].as_array().unwrap() {
        let found = MEMBER_OF.read(&document.nodes, node(person));
        let member_of = person.get("member-of");
        let has_reference = found.is_some_and(|f| f.reference.is_some());
        assert_eq!(has_reference, member_of.is_some(), "{person}");
        let text = person.get("organization").or(member_of.map(|m| &m["name"]));
        let text = text.and_then(Value::as_str).filter(|t| !t.is_empty());
        assert_eq!(found.map(|f| f.text), text, "{person}");
    }
}
