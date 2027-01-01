//! Text descriptions of a document that are the same for every implementation. The format is defined in
//! `conformance/README.md`.

use crate::attributes::{AttributeValue, attribute_type};
use crate::document::Loaded;
use crate::error::Problem;
use crate::name_dictionary::NameDictionary;
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::text::Text;
use sha2::{Digest, Sha256};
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The number of bytes, and the bytes or their hash
fn data(bytes: &[u8]) -> String {
    match bytes.len() {
        0 => "0".to_string(),
        length @ 1..=64 => format!("{length} {}", hex(bytes)),
        length => format!("{length} sha256 {}", hex(&Sha256::digest(bytes))),
    }
}

/// The characters, and the formats of those that have any
fn show_text(text: &Text) -> String {
    let mut out = quote(&text.to_string());
    for (range, formats) in text.runs() {
        if formats.is_empty() {
            continue;
        }
        let _ = write!(out, " {}+{}", range.start, range.len());
        for (id, value) in formats.iter() {
            let _ = write!(out, " {id}={}", show_value(value));
        }
    }
    out
}

fn show_value(value: &AttributeValue) -> String {
    match value {
        AttributeValue::String(s) => quote(s),
        // Languages write numbers with a fraction differently, so these are their bytes
        AttributeValue::F32(f) => format!("{:08x}", f.to_bits()),
        AttributeValue::F64(f) => format!("{:016x}", f.to_bits()),
        AttributeValue::Binary(bytes) => data(bytes),
        AttributeValue::Image(image) => format!("{} {}", image.format, data(&image.data)),
        AttributeValue::Array(array) => {
            let size: Vec<_> = array.size().iter().map(usize::to_string).collect();
            let element = array.element().name();
            format!("{element} {} {}", size.join("x"), data(&array.to_bytes()))
        }
        AttributeValue::Time(time) => {
            let zone = match time.zone() {
                "" => String::new(),
                zone => format!(" {}", quote(zone)),
            };
            format!("{} {}{zone}", time.kind().number(), time.value())
        }
        AttributeValue::Reference(reference) => {
            let name = match reference.name.as_str() {
                "" => String::new(),
                name => format!(" {}", quote(name)),
            };
            let source = reference.source.unwrap_or(0);
            format!("{source} {}{name}", reference.node)
        }
        AttributeValue::Text(text) => show_text(text),
        other => other.to_string(),
    }
}

/// The names, nodes and comments of a document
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
    for (id, source) in nodes.sources() {
        let (name, address) = (quote(&source.name), quote(&source.address));
        let _ = writeln!(out, "source {id} {} {name} {address}", source.document);
    }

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
            let value = show_value(&attribute.value);
            let kind = attribute_type(&attribute.value).to_lowercase();
            let _ = writeln!(out, "{indent} set {} {kind} {value}", attribute.key);
            if let Some(unit) = node.get_unit(attribute.key) {
                let _ = write!(out, "{indent} unit {} {}", attribute.key, quote(&unit.code));
                let _ = match unit.digits {
                    0 => writeln!(out),
                    digits => writeln!(out, " {digits}"),
                };
            }
        }
        let mut tags = node.tags.clone();
        tags.sort();
        for tag in tags {
            let _ = writeln!(out, "{indent} tag {tag}");
        }
        next.extend(node.children.iter().rev().map(|child| (*child, depth + 1)));
    }

    for comment in nodes.comments() {
        let _ = write!(out, "comment {} node {}", comment.id, comment.node);
        if let Some(parent) = comment.parent {
            let _ = write!(out, " parent {parent}");
        }
        if comment.time != 0 {
            let _ = write!(out, " time {}", comment.time);
        }
        let (author, text) = (quote(&comment.author), quote(&comment.text));
        let _ = write!(out, " author {author} text {text}");
        if comment.edited != 0 {
            let _ = write!(out, " edited {}", comment.edited);
        }
        if comment.is_resolved {
            out.push_str(" resolved");
        }
        if comment.is_removed {
            out.push_str(" removed");
        }
        out.push('\n');
    }
    out
}

/// What was found when reading a file
pub fn dump_info(loaded: &Loaded) -> String {
    let problem = match &loaded.problem {
        None => "none".to_string(),
        Some(Problem::Torn) => "torn".to_string(),
        Some(Problem::Invalid { revision, .. } | Problem::NeedsNewerVersion { revision, .. }) => {
            format!("invalid {revision}")
        }
        Some(Problem::Checkpoint { revision }) => format!("checkpoint {revision}"),
    };
    let document = &loaded.document;
    let hash = hex(&document.hash());
    let complete = if document.is_complete() { "yes" } else { "no" };
    format!(
        "problem {problem}\ncomplete {complete}\nrevision {}\ntransactions {}\nlength {}\nhash {hash}\n",
        document.revision(),
        document.journal.transactions().count(),
        document.journal.file_length(),
    )
}
