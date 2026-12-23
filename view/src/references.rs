//! References to nodes (SP17) as texts. `People#2` is node 2 of the source with that name, and `#2` is in this document.

use binc::attributes::AttributeValue;
use binc::node_store::NodeStore;
use binc::source::Reference;

/// What a source is called: its name, or its id if it has none or if another one has the same
pub fn source_name(nodes: &NodeStore, id: usize) -> String {
    let name = nodes.source(id).map_or("", |s| s.name.as_str());
    let is_id = name.bytes().all(|b| b.is_ascii_digit());
    match is_id || nodes.sources().filter(|(_, s)| s.name == name).count() != 1 {
        true => id.to_string(),
        false => name.to_string(),
    }
}

/// The source with this name or id
pub fn find_source(nodes: &NodeStore, text: &str) -> Option<usize> {
    if let Ok(id) = text.parse::<usize>() {
        return nodes.source(id).map(|_| id);
    }
    let mut found = nodes.sources().filter(|(_, s)| s.name == text);
    found
        .next()
        .filter(|_| found.next().is_none())
        .map(|(id, _)| id)
}

/// Where a reference leads, as somebody can type it
pub fn reference_target(nodes: &NodeStore, reference: &Reference) -> String {
    let node = reference.node;
    match reference.source {
        Some(id) => format!("{}#{node}", source_name(nodes, id)),
        None => format!("#{node}"),
    }
}

/// The name of the node that is meant, and where it is. In this document, it is the name that the node has now.
pub fn describe_reference(nodes: &NodeStore, reference: &Reference) -> String {
    let node = nodes.get(reference.node);
    let node = node.filter(|_| reference.source.is_none());
    let name = node.and_then(|n| n.get_name()).unwrap_or(&reference.name);
    let target = reference_target(nodes, reference);
    match name {
        "" => target,
        name => format!("{name} ({target})"),
    }
}

/// A value as a text, with the names that this document has for other nodes and documents
pub fn describe_value(nodes: &NodeStore, value: &AttributeValue) -> String {
    match value {
        AttributeValue::Reference(reference) => describe_reference(nodes, reference),
        value => value.to_string(),
    }
}

/// Split a text such as `People#/Walter Sobchak` into the source, if there is one, and the rest. A source can have a # in
/// its name, and so can a node.
pub fn split_reference<'a>(
    nodes: &NodeStore,
    text: &'a str,
) -> Result<(Option<usize>, &'a str), String> {
    let mut parts = text
        .match_indices('#')
        .map(|(i, _)| (&text[..i], &text[i + 1..]));
    match parts.clone().next() {
        // Without a #, or with nothing before it
        None => return Ok((None, text)),
        Some(("", node)) => return Ok((None, node)),
        // Something in this document, where a name has a #
        Some((start, _)) if start.starts_with(['/', '$']) => return Ok((None, text)),
        Some(_) => {}
    }
    let found = parts.find_map(|(name, node)| Some((find_source(nodes, name)?, node)));
    if let Some((source, node)) = found {
        return Ok((Some(source), node));
    }
    let name = text.split('#').next().unwrap_or_default();
    let error = match nodes.sources().any(|(_, s)| s.name == name) {
        true => format!("Several sources have the name “{name}”. Use the id of one"),
        false => format!("This document has no source “{name}”"),
    };
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::document::Document;
    use binc::error::Error;
    use binc::node_id::NodeId;

    #[test]
    fn texts() {
        let mut document = Document::default();
        let id = || Document::default().get_or_assign_id().unwrap();
        let ids = [id(), id(), id(), id()];
        let edited = document.transact(|tx| -> Result<(), Error> {
            for (id, name) in ids.iter().zip(["People", "C# parts", "Twice", "Twice"]) {
                tx.add_source(*id, name, "")?;
            }
            let node = tx.add_node("", NodeId::ROOT_NODE)?;
            tx.set_name(node, "Now")
        });
        edited.unwrap();
        let nodes = &document.nodes;
        for (text, source, node) in [
            ("People#2", Some(1), "2"),
            ("1#/A/B#3", Some(1), "/A/B#3"),
            ("C# parts#/x", Some(2), "/x"),
            ("#2", None, "2"),
            ("2", None, "2"),
            ("/A#1", None, "/A#1"),
            ("4#1", Some(4), "1"),
        ] {
            assert_eq!(split_reference(nodes, text), Ok((source, node)), "{text}");
        }
        for text in ["Nobody#1", "Twice#1", "9#1", "x#"] {
            assert!(split_reference(nodes, text).is_err(), "{text}");
        }
        let node = NodeId::new(1);
        for (source, name, expected) in [
            (Some(1), "Walter", "Walter (People#1)"),
            (Some(3), "", "3#1"),
            (None, "Old", "Now (#1)"),
        ] {
            let name = name.to_string();
            let reference = Reference { source, node, name };
            assert_eq!(describe_reference(nodes, &reference), expected);
        }
        let gone = Reference::here(NodeId::new(7));
        assert_eq!(describe_reference(nodes, &gone), "#7");
    }
}
