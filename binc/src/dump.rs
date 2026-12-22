//! Text descriptions of a document that are the same for every implementation. The format is defined in
//! `conformance/README.md`.

use crate::attributes::{AttributeValue, attribute_type};
use crate::document::Loaded;
use crate::error::Problem;
use crate::name_dictionary::NameDictionary;
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use std::fmt::Write;

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\0'..='\x1f' | '\x7f' => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The names and nodes of a document
pub fn dump_tree(nodes: &NodeStore) -> String {
    let mut out = String::new();
    let mut names = |kind: &str, dictionary: &NameDictionary| {
        for (id, name) in dictionary.iter() {
            let _ = writeln!(out, "{kind} {id} {}", quote(name));
        }
    };
    names("type", &nodes.type_names);
    names("attribute", &nodes.attribute_names);
    names("tag", &nodes.tag_names);

    // Not recursive, since the tree can be deeper than the stack
    let mut next = vec![(NodeId::ROOT_NODE, 0)];
    while let Some((id, depth)) = next.pop() {
        let node = nodes.get(id).expect("children exist");
        let indent = " ".repeat(depth);
        let _ = write!(out, "{indent}node {id}");
        if let Some(type_id) = node.type_id {
            let _ = write!(out, " type {type_id}");
        }
        if let Some(name) = node.get_name() {
            let _ = write!(out, " name {}", quote(name));
        }
        out.push('\n');

        let mut attributes: Vec<_> = node.attributes.iter().collect();
        attributes.sort_by_key(|a| a.key);
        for attribute in attributes {
            let value = match &attribute.value {
                AttributeValue::String(s) => quote(s),
                // Languages write numbers with a fraction differently, so these are their bytes
                AttributeValue::F32(f) => format!("{:08x}", f.to_bits()),
                AttributeValue::F64(f) => format!("{:016x}", f.to_bits()),
                other => other.to_string(),
            };
            let kind = attribute_type(&attribute.value).to_lowercase();
            let _ = writeln!(out, "{indent} set {} {kind} {value}", attribute.key);
        }
        let mut tags = node.tags.clone();
        tags.sort();
        for tag in tags {
            let _ = writeln!(out, "{indent} tag {tag}");
        }
        next.extend(node.children.iter().rev().map(|child| (*child, depth + 1)));
    }
    out
}

/// What was found when reading a file
pub fn dump_info(loaded: &Loaded) -> String {
    let problem = match &loaded.problem {
        None => "none".to_string(),
        Some(Problem::Torn) => "torn".to_string(),
        Some(Problem::Invalid { revision, .. }) => format!("invalid {revision}"),
        Some(Problem::Checksum { revision }) => format!("checksum {revision}"),
    };
    let document = &loaded.document;
    let hash: String = document.hash().iter().map(|b| format!("{b:02x}")).collect();
    let complete = if document.is_complete() { "yes" } else { "no" };
    format!(
        "problem {problem}\ncomplete {complete}\nrevision {}\ntransactions {}\nlength {}\nhash {hash}\n",
        document.revision(),
        document.journal.transactions().count(),
        document.journal.file_length(),
    )
}
