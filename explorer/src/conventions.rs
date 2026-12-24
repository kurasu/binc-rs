//! Tasks, people, events, bookmarks and folders as in `docs/conventions`, without anything that draws them. What is unknown is as if it was
//! missing, but stays in the document.

use binc::attributes::{AttributeValue, Image};
use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_store::{Node, NodeStore};
use binc::source::Reference;
use binc::time::{Time, TimeKind};
use binc::transaction::Transaction;
use uuid::Uuid;

pub const TASK: &str = "binc.task";
pub const PERSON: &str = "binc.person";
pub const CONTACT: &str = "binc.contact";
pub const PARTICIPANT: &str = "binc.participant";
pub const EVENT: &str = "binc.event";
pub const EVENT_CHANGE: &str = "binc.event.change";
pub const BOOKMARK: &str = "binc.bookmark";
pub const FOLDER: &str = "binc.folder";

/// Whoever knows a type may add nodes of it to a document of this type
const OPEN_DOCUMENT: &str = "https://github.com/kurasu/binc#data";

pub const STATUS: &str = "status";
pub const COMPLETED: &str = "completed";
pub const UID: &str = "uid";
pub const URL: &str = "url";
pub const ADDED: &str = "added";
pub const ICON: &str = "icon";

pub const CONTACT_KINDS: [&str; 4] = ["email", "phone", "address", "url"];
pub const REPLIES: [&str; 3] = ["accepted", "declined", "tentative"];
pub const TASK_STATUSES: [(&str, &str); 4] = [
    ("needs-action", "Open"),
    ("in-process", "Started"),
    ("completed", "Done"),
    ("cancelled", "Cancelled"),
];

/// What a new node of a type needs. Only what can be exchanged with other programs has an id of its own.
pub fn prepare(tx: &mut Transaction, id: NodeId, type_name: &str, now: u64) -> Result<(), Error> {
    match type_name {
        TASK | PERSON | EVENT => tx.set_string(id, UID, &Uuid::new_v4().to_string()),
        BOOKMARK => match Time::moment(now as i64) {
            Some(now) => tx.set_attribute(id, ADDED, now),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

pub fn has_type(nodes: &NodeStore, node: &Node, type_name: &str) -> bool {
    node.type_id.is_some() && node.type_id == nodes.type_names.get_index(type_name)
}

pub fn attribute<'a>(nodes: &'a NodeStore, id: NodeId, name: &str) -> Option<&'a AttributeValue> {
    let key = nodes.attribute_names.get_index(name)?;
    nodes.get(id)?.get_attribute(key)
}

pub fn text<'a>(nodes: &'a NodeStore, id: NodeId, name: &str) -> Option<&'a str> {
    nodes.string_attribute(id, name)
}

pub fn time<'a>(nodes: &'a NodeStore, id: NodeId, name: &str) -> Option<&'a Time> {
    match attribute(nodes, id, name)? {
        AttributeValue::Time(time) => Some(time),
        _ => None,
    }
}

pub fn reference<'a>(nodes: &'a NodeStore, id: NodeId, name: &str) -> Option<&'a Reference> {
    match attribute(nodes, id, name)? {
        AttributeValue::Reference(reference) => Some(reference),
        _ => None,
    }
}

pub fn image<'a>(nodes: &'a NodeStore, id: NodeId, name: &str) -> Option<&'a Image> {
    match attribute(nodes, id, name)? {
        AttributeValue::Image(image) => Some(image),
        _ => None,
    }
}

/// What a time in a field of a type is for
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeUse {
    /// A day, or a time on the clock
    Planned,
    /// A day, or one in every year
    Birthday,
    /// How long an event takes
    Duration,
    /// When something has happened
    Moment,
}

impl TimeUse {
    pub fn accepts(self, time: &Time) -> bool {
        use TimeKind::{Clock, Day, DayInEveryYear, Length, LengthInDays, Moment};
        match self {
            TimeUse::Planned => matches!(time.kind(), Day | Clock),
            TimeUse::Birthday => matches!(time.kind(), Day | DayInEveryYear),
            TimeUse::Duration => matches!(time.kind(), Length | LengthInDays) && time.value() > 0,
            TimeUse::Moment => time.kind() == Moment,
        }
    }

    pub fn examples(self) -> &'static str {
        match self {
            TimeUse::Planned => "2027-01-11, or 2027-01-11 18:00[Europe/Berlin]",
            TimeUse::Birthday => "1980-05-01, or --05-01 without the year",
            TimeUse::Duration => "PT1H30M, or P2D for days",
            TimeUse::Moment => "2027-01-11T17:00:00Z",
        }
    }
}

/// The status, which is `needs-action` if there is none. Anything can be in it.
pub fn task_status(nodes: &NodeStore, id: NodeId) -> &str {
    text(nodes, id, STATUS).unwrap_or(TASK_STATUSES[0].0)
}

/// Only the status and the time of its completion change
pub fn set_task_status(
    tx: &mut Transaction,
    id: NodeId,
    status: &str,
    now: u64,
) -> Result<(), Error> {
    if status == TASK_STATUSES[0].0 {
        tx.remove_attribute(id, STATUS)?;
    } else {
        tx.set_string(id, STATUS, status)?;
    }
    match Time::moment(now as i64).filter(|_| status == "completed") {
        Some(now) => tx.set_attribute(id, COMPLETED, now),
        None => tx.remove_attribute(id, COMPLETED),
    }
}

/// The nodes of a type that are directly in another one
pub fn children(nodes: &NodeStore, id: NodeId, type_name: &str) -> Vec<NodeId> {
    let children = nodes.get(id).map_or(&[][..], |node| &node.children);
    let is_one = |id: &&NodeId| {
        nodes
            .get(**id)
            .is_some_and(|n| has_type(nodes, n, type_name))
    };
    children.iter().filter(is_one).copied().collect()
}

/// The smaller tasks of a task, with how deep they are. There can be groups without a type between them.
pub fn tasks_in(nodes: &NodeStore, id: NodeId) -> Vec<(usize, NodeId)> {
    let mut result = vec![];
    // Not recursive, since it can be deeper than the stack
    let below = |id: NodeId, depth: usize| {
        let children = nodes.get(id).map_or(&[][..], |node| &node.children);
        children.iter().rev().map(move |id| (depth, *id))
    };
    let mut next: Vec<_> = below(id, 0).collect();
    while let Some((depth, id)) = next.pop() {
        let is_task = nodes.get(id).is_some_and(|n| has_type(nodes, n, TASK));
        if is_task {
            result.push((depth, id));
        }
        next.extend(below(id, depth + usize::from(is_task)));
    }
    result
}

/// All people in a document, with their names
pub fn people(nodes: &NodeStore) -> impl Iterator<Item = (NodeId, &str)> {
    let person = nodes.type_names.get_index(PERSON);
    let nodes = nodes.nodes();
    let people = nodes.filter(move |n| person.is_some() && n.type_id == person);
    people.map(|n| (n.id, n.get_name().unwrap_or("")))
}

/// Whether a new node of a type can be added without asking: the document has others already, or belongs to no other
/// application
pub fn may_add(nodes: &NodeStore, document_type: Option<&str>, type_name: &str) -> bool {
    let known = nodes.type_names.get_index(type_name);
    matches!(document_type, None | Some(OPEN_DOCUMENT))
        || known.is_some() && nodes.nodes().any(|n| n.type_id == known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc_repo::Repo;
    use serde_json::{Map, Value, json};
    use std::path::Path;

    /// The fields that the forms show, in the form of the files next to the examples
    fn describe(nodes: &NodeStore, id: NodeId, fields: &[(&str, char)]) -> Map<String, Value> {
        let mut result = Map::new();
        let name = nodes.get(id).and_then(|n| n.get_name());
        if let Some(name) = name {
            result.insert("name".to_string(), name.into());
        }
        for (field, kind) in fields {
            let value = match kind {
                't' => text(nodes, id, field).map(Value::from),
                'm' => time(nodes, id, field).map(|t| t.to_string().into()),
                'p' => {
                    let time = time(nodes, id, field).filter(|t| TimeUse::Planned.accepts(t));
                    time.map(|t| t.to_string().into())
                }
                'b' => {
                    let time = time(nodes, id, field).filter(|t| TimeUse::Birthday.accepts(t));
                    time.map(|t| t.to_string().into())
                }
                'M' => {
                    let time = time(nodes, id, field).filter(|t| TimeUse::Moment.accepts(t));
                    time.map(|t| t.to_string().into())
                }
                'i' => image(nodes, id, field)
                    .map(|i| json!({"format": i.format_name(), "bytes": i.data.len()})),
                _ => panic!("{kind}"),
            };
            result.extend(value.map(|v| (field.to_string(), v)));
        }
        result
    }

    fn task(nodes: &NodeStore, id: NodeId) -> Value {
        let fields = [("uid", 't'), ("due", 'p'), ("start", 'p'), ("text", 't')];
        let mut result = describe(nodes, id, &fields);
        let status = task_status(nodes, id);
        result.insert("node".to_string(), id.index().into());
        result.insert("status".to_string(), status.into());
        if status == "completed" {
            result.extend(describe(nodes, id, &[(COMPLETED, 'm')]));
        }
        let below = tasks_in(nodes, id);
        let below = below.iter().filter(|(depth, _)| *depth == 0);
        let below: Vec<_> = below.map(|(_, id)| task(nodes, *id)).collect();
        if !below.is_empty() {
            result.insert("tasks".to_string(), below.into());
        }
        result.into()
    }

    /// Without what other tests look at
    fn without(mut value: Value, names: &[&str]) -> Value {
        match &mut value {
            Value::Object(map) => {
                names.iter().for_each(|name| _ = map.remove(*name));
                for value in map.values_mut() {
                    *value = without(value.take(), names);
                }
            }
            Value::Array(values) => {
                for value in values {
                    *value = without(value.take(), names);
                }
            }
            _ => {}
        }
        value
    }

    fn example(name: &str) -> (binc_repo::View, Value) {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/conventions/examples");
        let bytes = std::fs::read(folder.join(format!("{name}.binc"))).unwrap();
        let json = std::fs::read(folder.join(format!("{name}.json"))).unwrap();
        let view = Repo::new().open_bytes(&bytes).unwrap().view();
        (view, serde_json::from_slice(&json).unwrap())
    }

    #[test]
    fn example_tasks() {
        let (view, expected) = example("tasks");
        let nodes = view.nodes();
        let top = tasks_in(nodes, NodeId::ROOT_NODE);
        let top = top.iter().filter(|(depth, _)| *depth == 0);
        let found: Vec<_> = top.map(|(_, id)| task(nodes, *id)).collect();
        let expected = without(expected["tasks"].clone(), &["tags"]);
        assert_eq!(Value::from(found), expected);
    }

    #[test]
    fn example_people() {
        let (view, expected) = example("people");
        let nodes = view.nodes();
        let fields = [
            ("uid", 't'),
            ("organization", 't'),
            ("birthday", 'b'),
            ("photo", 'i'),
        ];
        let found = people(nodes).map(|(id, _)| {
            let mut person = describe(nodes, id, &fields);
            person.insert("node".to_string(), id.index().into());
            let contacts = children(nodes, id, CONTACT).into_iter();
            let fields = [("kind", 't'), ("value", 't'), ("label", 't')];
            let contacts: Vec<Value> = contacts
                .map(|id| describe(nodes, id, &fields).into())
                .collect();
            if !contacts.is_empty() {
                person.insert("contacts".to_string(), contacts.into());
            }
            Value::from(person)
        });
        assert_eq!(Value::from(found.collect::<Vec<_>>()), expected["people"]);
    }

    #[test]
    fn example_bookmarks() {
        let (view, expected) = example("bookmarks");
        let nodes = view.nodes();
        let kind = nodes.type_names.get_index(BOOKMARK);
        let mut all: Vec<_> = nodes.nodes().filter(|n| n.type_id == kind).collect();
        // They were added in the order of the document
        all.sort_by_key(|node| node.id.index());
        let fields = [(URL, 't'), ("text", 't'), (ADDED, 'M'), (ICON, 'i')];
        let found = all.iter().map(|node| {
            let mut bookmark = describe(nodes, node.id, &fields);
            bookmark.insert("node".to_string(), node.id.index().into());
            bookmark.entry("name").or_insert("".into());
            Value::from(bookmark)
        });
        let expected = without(expected["bookmarks"].clone(), &["tags"]);
        assert_eq!(Value::from(found.collect::<Vec<_>>()), expected);
        for (id, count) in [(8, 2), (13, 1), (15, 1)] {
            assert_eq!(children(nodes, NodeId::new(id), BOOKMARK).len(), count);
        }
    }

    #[test]
    fn finishing_a_task() {
        let doc = Repo::new().create();
        let (id, before) = doc
            .transact(|tx| {
                let id = tx.add_node(TASK, NodeId::ROOT_NODE)?;
                tx.set_string(id, "com.example.color", "red")?;
                tx.set_string(id, STATUS, "waiting")?;
                Ok((id, tx.nodes().get(id).unwrap().attributes.len()))
            })
            .unwrap();
        assert_eq!(task_status(doc.view().nodes(), id), "waiting");
        let set = |status: &str| {
            doc.transact(|tx| set_task_status(tx, id, status, 1000))
                .unwrap();
            doc.view()
        };
        let view = set("completed");
        let time = time(view.nodes(), id, COMPLETED).unwrap();
        assert_eq!(time.to_string(), "1970-01-01T00:00:01Z");
        assert_eq!(view.get(id).unwrap().attributes.len(), before + 1);
        drop(view);
        let view = set("needs-action");
        assert_eq!(task_status(view.nodes(), id), "needs-action");
        assert_eq!(view.get(id).unwrap().attributes.len(), 1);
    }

    #[test]
    fn where_nodes_may_be_added() {
        let (view, _) = example("tasks");
        assert!(may_add(view.nodes(), Some("com.example.plan"), TASK));
        assert!(!may_add(view.nodes(), Some("com.example.plan"), PERSON));
        assert!(may_add(view.nodes(), Some(OPEN_DOCUMENT), PERSON));
        assert!(may_add(view.nodes(), None, PERSON));
    }
}
