//! Addresses of nodes: a document, and after `#` the id of a node, or the names on the way to it, such as
//! `soups.binc#12`, `soups.binc#/Soups/Tomato` or `soups.binc#12/Basil`

use crate::output::{Failure, Kind, Result};
use binc::node_id::NodeId;
use binc::node_store::{Node, NodeStore};
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use std::path::Path;

pub fn is_url(document: &str) -> bool {
    document.contains("://")
}

/// Which node
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeRef {
    start: Start,
    /// The names of the nodes from there
    names: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Start {
    #[default]
    Root,
    Id(usize),
    /// Something that was added earlier in the same transaction
    Label(String),
}

/// A document, and a node in it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub document: String,
    /// `None` if there was no `#`
    pub node: Option<NodeRef>,
}

/// The parts between slashes. A name can have one itself, as `\/`.
fn split_names(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let last = parts.last_mut().expect("there is always one");
        match c {
            '\\' => last.push(chars.next().unwrap_or('\\')),
            '/' => parts.push(String::new()),
            c => last.push(c),
        }
    }
    parts
}

/// A name as it is written in an address
pub fn escape_name(name: &str) -> String {
    name.replace('\\', "\\\\").replace('/', "\\/")
}

impl NodeRef {
    pub fn parse(text: &str) -> Result<NodeRef> {
        let text = text.strip_prefix('#').unwrap_or(text);
        let mut names = split_names(text);
        let start = match names.remove(0).as_str() {
            "" => Start::Root,
            first => match (first.parse(), first.strip_prefix('$')) {
                (Ok(id), _) => Start::Id(id),
                (_, Some(label)) => Start::Label(label.to_string()),
                _ => {
                    let help = "write an id such as #12, or names such as #/Soups/Tomato";
                    return Err(Failure::usage(format!("“{text}” is not a node: {help}")));
                }
            },
        };
        // The slash of `/` alone, or at the end
        if names.last().is_some_and(String::is_empty) {
            names.pop();
        }
        if names.iter().any(String::is_empty) {
            return Err(Failure::usage(format!("“{text}” has an empty name")));
        }
        Ok(NodeRef { start, names })
    }

    pub fn find(&self, nodes: &NodeStore, labels: &HashMap<String, NodeId>) -> Result<NodeId> {
        let not_found = |text: String| Err(Failure::new(Kind::NotFound, text));
        let start = match &self.start {
            Start::Root => NodeId::ROOT_NODE,
            Start::Id(id) => NodeId::new(*id),
            Start::Label(label) => match labels.get(label) {
                Some(id) => *id,
                None => return not_found(format!("nothing was added as “{label}” before")),
            },
        };
        let Some(first) = nodes.get(start) else {
            return not_found(format!("there is no node {start}"));
        };
        // All that fit so far, because several nodes can have the same name
        let mut found: Vec<&Node> = vec![first];
        for name in &self.names {
            let children = found.iter().flat_map(|n| &n.children);
            let children = children.filter_map(|id| nodes.get(*id));
            found = children.filter(|n| n.get_name() == Some(name)).collect();
            if found.is_empty() {
                return not_found(format!("there is no node “{name}” at that place"));
            }
        }
        match found[..] {
            [node] => Ok(node.id),
            _ => {
                let ids = found.iter().take(20).map(|n| format!("#{}", n.id));
                let ids: Vec<_> = ids.collect();
                let more = if found.len() > 20 { ", and more" } else { "" };
                let count = found.len();
                let text = format!(
                    "{count} nodes have that name. Use an id: {}{more}",
                    ids.join(", ")
                );
                Err(Failure::new(Kind::Ambiguous, text))
            }
        }
    }
}

impl<'de> Deserialize<'de> for NodeRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(
            untagged,
            expecting = "expected the id of a node, or a text such as /Soups/Tomato"
        )]
        enum Written {
            Id(usize),
            Text(String),
        }
        Ok(match Written::deserialize(deserializer)? {
            Written::Id(id) => NodeRef {
                start: Start::Id(id),
                names: vec![],
            },
            Written::Text(text) => {
                NodeRef::parse(&text).map_err(|e| serde::de::Error::custom(e.message))?
            }
        })
    }
}

impl Address {
    pub fn parse(text: &str) -> Result<Address> {
        let is_there = |document: &str| is_url(document) || Path::new(document).exists();
        let whole = Address {
            document: text.to_string(),
            node: None,
        };
        // The name of a file can have a # itself
        if !is_url(text) && is_there(text) {
            return Ok(whole);
        }
        let mut parts = text
            .match_indices('#')
            .map(|(i, _)| (&text[..i], &text[i + 1..]));
        let looks_right = |(_, node): &(&str, &str)| {
            let first = node.split('/').next().unwrap_or_default();
            first.bytes().all(|b| b.is_ascii_digit())
        };
        let right: Vec<_> = parts.clone().filter(looks_right).collect();
        let best = right.iter().find(|(document, _)| is_there(document));
        // Without any, this says how to write it
        let wrong = || parts.find(|(document, _)| is_there(document));
        match best.or(right.first()).copied().or_else(wrong) {
            Some((document, node)) => Ok(Address {
                document: document.to_string(),
                node: Some(NodeRef::parse(node)?),
            }),
            None => Ok(whole),
        }
    }

    /// For commands that are about a whole document
    pub fn parse_document(text: &str) -> Result<String> {
        let address = Address::parse(text)?;
        match address.node {
            None => Ok(address.document),
            Some(_) => Err(Failure::usage(
                "this is about a whole document, not about a node",
            )),
        }
    }

    pub fn find(&self, nodes: &NodeStore) -> Result<NodeId> {
        let node = self.node.clone().unwrap_or_default();
        node.find(nodes, &HashMap::new())
    }
}

/// The names on the way to a node, or `None` if one of them has none
pub fn path_of(nodes: &NodeStore, id: NodeId) -> Option<String> {
    let mut names = vec![];
    let mut node = nodes.get(id)?;
    while let Some(parent) = node.parent {
        names.push(escape_name(node.get_name()?));
        node = nodes.get(parent)?;
    }
    names.reverse();
    Some(format!("/{}", names.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::document::Document;

    #[test]
    fn addresses() {
        let folder = std::env::temp_dir().join(format!("binc-address-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = |name: &str| folder.join(name).to_str().unwrap().to_string();
        for name in ["a.binc", "a#1.binc", "C#", "x#5"] {
            std::fs::write(file(name), "").unwrap();
        }
        for (text, document, node) in [
            ("binc://h/a", "binc://h/a", None),
            ("binc://h/a#12", "binc://h/a", Some("12")),
            ("binc://h/a#/A/#1", "binc://h/a", Some("/A/#1")),
            ("missing#/A", "missing", Some("/A")),
            ("missing#x", "missing#x", None),
            (&file("a.binc#/A"), &file("a.binc"), Some("/A")),
            (&file("a.binc#"), &file("a.binc"), Some("")),
            (&file("a#1.binc"), &file("a#1.binc"), None),
            (&file("a#1.binc#3/B"), &file("a#1.binc"), Some("3/B")),
            (&file("C##2"), &file("C#"), Some("2")),
            (&file("x#5"), &file("x#5"), None),
        ] {
            let address = Address::parse(text).unwrap();
            assert_eq!(address.document, document, "{text}");
            let node = node.map(|n| NodeRef::parse(n).unwrap());
            assert_eq!(address.node, node, "{text}");
        }
        for text in ["binc://h/a#Soups", &file("a.binc#Soups"), "binc://h/a#//b"] {
            assert_eq!(Address::parse(text).unwrap_err().kind, Kind::Usage);
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn finding_nodes() {
        let mut document = Document::default();
        let ids = document.transact(|tx| -> std::result::Result<_, binc::error::Error> {
            let mut ids = vec![];
            for (parent, name) in [(0, "A"), (0, "A"), (0, "a/b\\"), (1, "x"), (2, "y")] {
                let parent = match parent {
                    0 => NodeId::ROOT_NODE,
                    i => ids[i - 1],
                };
                let node = tx.add_node("", parent)?;
                tx.set_name(node, name)?;
                ids.push(node);
            }
            ids.push(tx.add_node("", ids[4])?);
            Ok(ids)
        });
        let (ids, nodes) = (ids.unwrap(), &document.nodes);
        let labels = HashMap::from([("new".to_string(), ids[1])]);
        let find = |text: &str| NodeRef::parse(text).unwrap().find(nodes, &labels);
        // Only one of those with the name A has x in it
        for (text, expected) in [
            ("/A/x", ids[3]),
            ("/A/y/", ids[4]),
            ("#/a\\/b\\\\", ids[2]),
            ("2/y", ids[4]),
            ("$new/y", ids[4]),
            ("$new", ids[1]),
            ("", NodeId::ROOT_NODE),
            ("/", NodeId::ROOT_NODE),
            ("0", NodeId::ROOT_NODE),
        ] {
            assert_eq!(find(text).unwrap(), expected, "{text}");
        }
        let ambiguous = find("/A").unwrap_err();
        assert_eq!(ambiguous.kind, Kind::Ambiguous);
        assert!(ambiguous.message.contains("#1, #2"), "{ambiguous:?}");
        for text in ["/B", "/A/z", "99", "$old", "/a"] {
            assert_eq!(find(text).unwrap_err().kind, Kind::NotFound, "{text}");
        }
        assert_eq!(path_of(nodes, ids[2]).as_deref(), Some("/a\\/b\\\\"));
        assert_eq!(find(&path_of(nodes, ids[2]).unwrap()).unwrap(), ids[2]);
        assert_eq!(path_of(nodes, ids[5]), None);
        assert_eq!(path_of(nodes, NodeId::ROOT_NODE).as_deref(), Some("/"));
    }
}
