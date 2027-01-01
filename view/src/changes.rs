//! Changes in words, for the history of a document

use crate::references::describe_value;
use crate::units::{describe_attribute, describe_unit};
use binc::attributes::AttributeValue;
use binc::comments::CommentId;
use binc::diff::Difference;
use binc::node_id::NodeId;
use binc::operation::Operation;
use binc::time::Time;
use binc::unit::Unit;
use binc_repo::{LogEntry, View};

/// What a difference did, which programs show as a colour
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Added,
    Removed,
    Changed,
}

/// The name of a node, or its id if it has none
pub fn node_name(view: &View, id: NodeId) -> String {
    match view.get(id).and_then(|n| n.get_name()) {
        Some(name) => format!("“{name}”"),
        None if id.is_root() => "the root".to_string(),
        None => format!("node {id}"),
    }
}

/// A unit with the digits behind the point, such as “EUR with 2 digits”
fn in_words(unit: &Unit) -> String {
    let digits = match unit.digits {
        1 => "1 digit".to_string(),
        n => format!("{n} digits"),
    };
    match (describe_unit(&unit.code), unit.digits) {
        (code, 0) => code.to_string(),
        ("", _) => format!("{digits} behind the point"),
        (code, _) => format!("{code} with {digits}"),
    }
}

/// What an operation did, in words. The view may not have the node any more.
pub fn describe_operation(view: &View, operation: &Operation) -> String {
    let node = |id: &NodeId| node_name(view, *id);
    let commented = |id: &CommentId| match view.nodes().comment(*id) {
        Some(comment) => node_name(view, comment.node),
        None => "a node".to_string(),
    };
    match operation {
        Operation::AddNode { id, .. } => format!("Added {}", node(id)),
        Operation::MoveNode { id, .. } => format!("Moved {}", node(id)),
        Operation::RemoveNode { id } => format!("Removed {}", node(id)),
        Operation::SetName { node, name } if name.is_empty() => {
            format!("Removed the name of node {node}")
        }
        Operation::SetName { node, name } => format!("Named node {node} “{name}”"),
        Operation::SetType { node: id, type_id } => {
            let kind = view.type_name(Some(*type_id).filter(|t| *t != 0));
            format!("Changed the type of {} to {kind}", node(id))
        }
        Operation::SetAttribute {
            node: id,
            attribute,
            ..
        }
        | Operation::SetArray {
            node: id,
            attribute,
            ..
        } => format!("Set {} of {}", view.attribute_name(*attribute), node(id)),
        Operation::UpdateArray {
            node: id,
            attribute,
            ..
        } => format!(
            "Changed a part of {} of {}",
            view.attribute_name(*attribute),
            node(id)
        ),
        Operation::SpliceArray {
            node: id,
            attribute,
            splice,
            ..
        } => {
            let what = match (splice.remove, splice.insert) {
                (0, _) => "Inserted elements in",
                (_, 0) => "Removed elements from",
                _ => "Replaced elements in",
            };
            let name = view.attribute_name(*attribute);
            format!("{what} {name} of {}", node(id))
        }
        Operation::RemoveAttribute {
            node: id,
            attribute,
        } => format!(
            "Removed {} from {}",
            view.attribute_name(*attribute),
            node(id)
        ),
        Operation::SetUnit {
            node: id,
            attribute,
            unit,
        } => {
            let name = view.attribute_name(*attribute);
            match unit.is_none() {
                true => format!("Removed the unit of {name} of {}", node(id)),
                false => format!(
                    "Set the unit of {name} of {} to {}",
                    node(id),
                    in_words(unit)
                ),
            }
        }
        Operation::SetTag { node: id, tag } => {
            format!("Tagged {} as {}", node(id), view.tag_name(*tag))
        }
        Operation::RemoveTag { node: id, tag } => {
            format!("Removed the tag {} from {}", view.tag_name(*tag), node(id))
        }
        Operation::AddComment {
            node: id,
            parent,
            text,
            ..
        } => {
            let what = match parent {
                Some(_) => "Answered a comment",
                None => "Commented",
            };
            format!("{what} on {}: “{text}”", node(id))
        }
        Operation::SetCommentText { id, text, .. } => {
            format!("Changed a comment on {} to “{text}”", commented(id))
        }
        Operation::ResolveComment { id, is_resolved } => match is_resolved {
            true => format!("Resolved a comment on {}", commented(id)),
            false => format!("Reopened a comment on {}", commented(id)),
        },
        Operation::RemoveComment { id, is_removed } => match is_removed {
            true => format!("Removed a comment on {}", commented(id)),
            false => format!("Restored a comment on {}", commented(id)),
        },
        Operation::DefineTypeName { name, .. } => format!("Defined the type {name}"),
        Operation::DefineAttributeName { name, .. } => format!("Defined the attribute {name}"),
        Operation::DefineTagName { name, .. } => format!("Defined the tag {name}"),
        // The first time, it adds one
        Operation::SetSource { source, .. } => match source.name.as_str() {
            "" => "Set a source".to_string(),
            name => format!("Set the source “{name}”"),
        },
        other => other.to_string(),
    }
}

/// `None` if the time was not stored, or is after the year 9999
pub fn format_time(milliseconds: u64) -> Option<String> {
    let milliseconds = i64::try_from(milliseconds).ok().filter(|ms| *ms >= 1000)?;
    // Such as 2027-01-11T17:00:00Z
    let text = Time::moment(milliseconds)?.to_string();
    Some(format!("{} {} UTC", &text[..10], &text[11..16]))
}

/// One line about a transaction or a snapshot
pub fn describe_entry(view: &View, entry: &LogEntry) -> String {
    let mut text = match &entry.range {
        Some(range) => format!("{}  ", range.end),
        None => "not sent yet  ".to_string(),
    };
    text.extend(format_time(entry.info.time).map(|t| t + "  "));
    if !entry.info.author.is_empty() {
        text += &format!("{}:  ", entry.info.author);
    }
    text + &describe_edits(view, entry)
}

/// The same without who and when
pub fn describe_edits(view: &View, entry: &LogEntry) -> String {
    let mut text = String::new();
    if entry.is_snapshot {
        text += "Snapshot";
        if !entry.info.message.is_empty() {
            text += &format!(" “{}”", entry.info.message);
        }
    } else if !entry.info.message.is_empty() {
        text += &entry.info.message;
    } else if let Some(first) = &entry.first {
        text += &describe_operation(view, first);
        if entry.count > 1 {
            text += &format!(", and {} more", entry.count - 1);
        }
    }
    // A row of the list has one line
    let is_long = text.chars().count() > 200;
    let line: String = text.replace(['\n', '\r'], " ").chars().take(200).collect();
    if is_long { line + "…" } else { line }
}

/// A difference in words. The views are those that were compared.
pub fn describe_difference(
    old: &View,
    new: &View,
    id: NodeId,
    difference: &Difference,
) -> (String, Kind) {
    use Kind::{Added, Changed, Removed};
    let node = node_name(new, id);
    let value = |value: Option<String>| value.unwrap_or("nothing".to_string());
    match difference {
        Difference::Added => (format!("+ {node}"), Added),
        Difference::Removed => (format!("- {}", node_name(old, id)), Removed),
        Difference::Moved => (format!("{node} moved"), Changed),
        Difference::Name { old, new } => {
            let (old, new) = (value(old.clone()), value(new.clone()));
            (format!("node {id}, name: {old} ➡ {new}"), Changed)
        }
        Difference::Type { old: o, new: n } => {
            let text = format!(
                "{node}, type: {} ➡ {}",
                old.type_name(*o),
                new.type_name(*n)
            );
            (text, Changed)
        }
        Difference::Attribute {
            id: attribute,
            old: o,
            new: n,
        } => {
            let name = new.attribute_name(*attribute);
            let describe = |view: &View, v: &AttributeValue| match view.get(id) {
                Some(node) => describe_attribute(view.nodes(), node, *attribute),
                None => describe_value(view.nodes(), v),
            };
            let (o, n) = (o.as_ref(), n.as_ref());
            let (o, n) = (
                value(o.map(|v| describe(old, v))),
                value(n.map(|v| describe(new, v))),
            );
            // Arrays and images are described by their size
            let text = match o == n {
                true => format!("{node}, {name}: {n}, with other contents"),
                false => format!("{node}, {name}: {o} ➡ {n}"),
            };
            (text, Changed)
        }
        Difference::Unit { id, old, new: unit } => {
            let name = new.attribute_name(*id);
            let shown = |unit: &Option<Unit>| value(unit.as_ref().map(in_words));
            let text = format!("{node}, unit of {name}: {} ➡ {}", shown(old), shown(unit));
            (text, Changed)
        }
        Difference::Tag { id, is_set } => {
            let sign = if *is_set { "+" } else { "-" };
            (format!("{node}, tag: {sign}{}", new.tag_name(*id)), Changed)
        }
        Difference::Comment { old, new } => match (old, new) {
            (None, Some(c)) => (format!("+ {node}, comment: {}", c.text), Added),
            (Some(c), None) => (format!("- {node}, comment: {}", c.text), Removed),
            (Some(old), Some(new)) if old.text != new.text => {
                let text = format!("{node}, comment: {} ➡ {}", old.text, new.text);
                (text, Changed)
            }
            (_, new) => {
                let is_resolved = new.as_ref().is_some_and(|c| c.is_resolved);
                let state = if is_resolved { "resolved" } else { "open" };
                let text = new.as_ref().map_or("", |c| &c.text);
                (format!("{node}, comment: {text} ({state})"), Changed)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        for (milliseconds, expected) in [
            (1, None),
            (1000, Some("1970-01-01 00:00 UTC")),
            (951_782_400_000, Some("2000-02-29 00:00 UTC")),
            (1_798_761_599_000, Some("2026-12-31 23:59 UTC")),
            (4_107_542_400_000, Some("2100-03-01 00:00 UTC")),
        ] {
            assert_eq!(format_time(milliseconds).as_deref(), expected);
        }
        // Not in a year that anybody can mean, but in a file
        assert_eq!(format_time(u64::MAX), None);
    }
}
