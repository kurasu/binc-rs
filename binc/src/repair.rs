//! Earlier versions of binc-rs wrote files that are invalid under the rules in SP6. This rewrites them.

use crate::attributes::AttributeValue;
use crate::document::Document;
use crate::error::{Error, InvalidOperation, Problem};
use crate::journal::Journal;
use crate::name_dictionary::NameDictionary;
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::operation::{Operation, TransactionInfo};
use crate::readwrite::ReadExt;
use std::io::Read;
use uuid::Uuid;

pub struct Repaired {
    pub document: Document,
    /// Descriptions of what was changed. Empty if the file had no problems.
    pub changes: Vec<String>,
}

/// Read a file from an earlier version, and rewrite the operations that are no longer valid:
/// - A name for type 0, which is the undefined type. The name moves to a new type, together with the nodes
///   that were set to it.
/// - A move within a parent to one past the last position. It becomes a move to the end.
/// - A name that another id already has. It gets a number at the end.
/// - A snapshot with the old id 16.
/// - The id of the document (SP4), if it is a text. It is the same id as a UUID then.
///
/// Fails if the file has any other problem, except for an incomplete last change.
pub fn repair<T: Read>(r: &mut T) -> Result<Repaired, Error> {
    repair_with(r, false)
}

/// Like `repair`, but if there is damage, leave out everything from the change with it on. That can be most of the
/// file, so write the result to another one. `changes` says what is missing.
///
/// Still fails if a checkpoint doesn't match, because then nobody knows where the damage is.
pub fn rescue<T: Read>(r: &mut T) -> Result<Repaired, Error> {
    repair_with(r, true)
}

fn repair_with<T: Read>(r: &mut T, is_rescue: bool) -> Result<Repaired, Error> {
    let (mut journal, problem) = Journal::load(r)?;
    // Each with its revision
    let mut changes: Vec<(usize, String)> = vec![];
    let left_out = |problem: &Problem, journal: &Journal| {
        let start = journal.len() + 1;
        format!("Left out everything from operation {start} on, because {problem}")
    };
    let mut missing = match problem {
        None => None,
        Some(Problem::Torn) => Some("Removed an incomplete change at the end".to_string()),
        Some(problem) if is_rescue => Some(left_out(&problem, &journal)),
        Some(problem) => return Err(problem.into()),
    };
    // Don't hide damage by writing new checkpoints
    if let Some(revision) = journal.find_wrong_checkpoint(0) {
        return Err(Problem::Checkpoint { revision }.into());
    }

    let mut nodes = NodeStore::new();
    let new_type = highest_type(&journal).saturating_add(1);
    let mut type_0_has_name = false;
    let mut is_changed = false;

    for index in 0..journal.len() {
        let mut fixed = journal.operations()[index].clone();
        let mut change = None;
        match &mut fixed {
            Operation::DefineTypeName { id, name } => {
                if *id == 0 {
                    *id = new_type;
                    type_0_has_name = true;
                    change = Some(format!("moved the type '{name}' from id 0 to {new_type}"));
                }
                change = make_unique(&nodes.type_names, *id, name).or(change);
            }
            // Before type 0 had a name, this set the type to undefined
            Operation::SetType { type_id, .. } if *type_id == 0 && type_0_has_name => {
                *type_id = new_type;
                change = Some(format!("changed the type from 0 to {new_type}"));
            }
            Operation::DefineAttributeName { id, name } => {
                change = make_unique(&nodes.attribute_names, *id, name);
            }
            Operation::DefineTagName { id, name } => {
                change = make_unique(&nodes.tag_names, *id, name);
            }
            Operation::MoveNode {
                id,
                new_parent,
                index_in_new_parent,
            } => {
                let siblings = nodes.get(*new_parent).map(|parent| &parent.children);
                if let Some(siblings) = siblings
                    && siblings.contains(id)
                    && *index_in_new_parent == siblings.len()
                {
                    *index_in_new_parent -= 1;
                    change = Some(format!("moved node {id} to the end"));
                }
            }
            Operation::SetAttribute {
                node: NodeId::ROOT_NODE,
                attribute,
                value,
            } if nodes.attribute_names.get(*attribute) == Some(Document::ID_ATTRIBUTE) => {
                if let AttributeValue::String(text) = value
                    && let Ok(id) = Uuid::parse_str(text)
                {
                    *value = id.into();
                    change = Some("stored the id of the document as a UUID".to_string());
                }
            }
            // Only outside of a transaction, where a snapshot can be
            Operation::UnknownOperation { operation, data }
                if *operation == OLD_SNAPSHOT
                    && journal.is_boundary(index)
                    && journal.is_boundary(index + 1) =>
            {
                if let Some(info) = read_old_snapshot(data) {
                    fixed = Operation::Snapshot { info };
                    change = Some("converted an old snapshot".to_string());
                }
            }
            Operation::Checkpoint { hash } if is_changed => *hash = journal.hash_at(index),
            _ => {}
        }

        let revision = index + 1;
        if let Err(reason) = fixed.apply(&mut nodes) {
            let is_too_large = reason == InvalidOperation::TooLarge;
            let problem = Problem::invalid(revision, reason, nodes.is_complete());
            // An array that is too large for this program is not damage, and neither is what it doesn't know
            let is_damage = matches!(problem, Problem::Invalid { .. }) && !is_too_large;
            if !is_rescue || !is_damage {
                return Err(problem.into());
            }
            journal.truncate(journal.previous_boundary(revision));
            changes.retain(|(revision, _)| *revision <= journal.len());
            missing = Some(left_out(&problem, &journal));
            break;
        }
        let is_checkpoint = matches!(fixed, Operation::Checkpoint { .. });
        if change.is_some() || (is_checkpoint && is_changed) {
            journal.replace(index, fixed);
        }
        if let Some(change) = change {
            changes.push((revision, format!("Operation {revision}: {change}")));
            is_changed = true;
        }
    }

    Ok(Repaired {
        document: Document::new(journal)?,
        changes: missing
            .into_iter()
            .chain(changes.into_iter().map(|(_, change)| change))
            .collect(),
    })
}

/// The id of snapshots in earlier versions of binc-rs, with only an author and a message
const OLD_SNAPSHOT: u64 = 16;

fn read_old_snapshot(mut data: &[u8]) -> Option<TransactionInfo> {
    Some(TransactionInfo {
        author: data.read_string().ok()?,
        message: data.read_string().ok()?,
        ..Default::default()
    })
}

fn highest_type(journal: &Journal) -> usize {
    let types = journal.operations().iter().map(|o| match o {
        Operation::AddNode { node_type, .. } => *node_type,
        Operation::SetType { type_id, .. } => *type_id,
        Operation::DefineTypeName { id, .. } => *id,
        _ => 0,
    });
    types.max().unwrap_or(0)
}

fn make_unique(names: &NameDictionary, id: usize, name: &mut String) -> Option<String> {
    let is_taken = |name: &str| names.get_index(name).is_some_and(|other| other != id);
    if !is_taken(name) {
        return None;
    }
    let mut number = 2;
    while is_taken(&format!("{name} ({number})")) {
        number += 1;
    }
    let old = std::mem::replace(name, format!("{name} ({number})"));
    Some(format!("renamed the second '{old}' to '{name}'"))
}
