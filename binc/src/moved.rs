//! Finding edits of arrays with old positions (SP10), and correcting those of texts (SP19).
//!
//! When somebody inserts elements into an array, those after it move. Unlike nodes, elements have no ids, so an
//! edit that was made without knowing this would change the wrong ones. It is rejected instead. In a text, the position
//! is moved, unless somebody has replaced the whole text.

use crate::alias::AliasMap;
use crate::attributes::AttributeValue;
use crate::node_id::NodeId;
use crate::operation::Operation;
use crate::shift::{Shift, cross};
use std::collections::{BTreeMap, BTreeSet};

/// The arrays in which elements have moved, and the last revision where that happened
#[derive(Debug, Clone, Default)]
pub struct Moved {
    arrays: BTreeMap<(NodeId, usize), usize>,
    /// Those that are known, if the others are not. Otherwise all others are.
    only_known: Option<BTreeSet<(NodeId, usize)>>,
    /// What others have done to positions in texts. Only for `Document::accept`.
    shifts: Vec<Shift>,
}

impl Moved {
    /// For edits by somebody who didn't tell what they knew, so no position is right until an array is set
    pub fn nothing_known() -> Moved {
        Moved {
            arrays: BTreeMap::new(),
            only_known: Some(BTreeSet::new()),
            shifts: vec![],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.arrays.is_empty() && self.only_known.is_none()
    }

    pub fn contains(&self, node: NodeId, attribute: usize) -> bool {
        self.arrays.contains_key(&(node, attribute))
    }

    /// Remember an operation that others have made
    pub fn note(&mut self, operation: &Operation, revision: usize) {
        if let Operation::SetArray {
            node, attribute, ..
        }
        | Operation::SpliceArray {
            node, attribute, ..
        }
        | Operation::SetAttribute {
            node,
            attribute,
            value: AttributeValue::Text(_),
        } = operation
        {
            let last = self.arrays.entry((*node, *attribute)).or_default();
            *last = revision.max(*last);
        }
    }

    /// Remember that the positions in an array or a text are not known
    pub(crate) fn note_array(&mut self, node: NodeId, attribute: usize) {
        self.arrays.insert((node, attribute), usize::MAX);
    }

    /// Like `note`, and positions in a text are not known after changes of it either
    pub(crate) fn note_all(&mut self, operation: &Operation, revision: usize) {
        self.note(operation, revision);
        if let Operation::SpliceText {
            node, attribute, ..
        } = operation
        {
            self.arrays.insert((*node, *attribute), revision);
        }
    }

    /// Remember how an operation that others have made moves the positions in a text
    pub fn note_shift(&mut self, operation: &Operation) {
        self.shifts.extend(Shift::of(operation));
    }

    /// Move the positions in an operation past what others did. Call this for all their operations in order. It can
    /// become several operations, or none if there is nothing left to do.
    pub(crate) fn correct(&mut self, operation: Operation) -> Vec<Operation> {
        if self.shifts.is_empty() {
            return vec![operation];
        }
        let mut operations = vec![operation];
        let shifts = std::mem::take(&mut self.shifts);
        self.shifts = cross(&mut operations, shifts, &AliasMap::default());
        operations
    }

    /// Whether the positions in an operation are right, if whoever made it knew everything up to a revision.
    /// Call this for all their operations in order, because the positions are known after setting an array.
    pub fn check(&mut self, operation: &Operation, known: usize) -> bool {
        match operation {
            Operation::SetArray {
                node, attribute, ..
            }
            | Operation::SetAttribute {
                node,
                attribute,
                value: AttributeValue::Text(_),
            } => {
                self.arrays.remove(&(*node, *attribute));
                if let Some(known) = &mut self.only_known {
                    known.insert((*node, *attribute));
                }
                true
            }
            Operation::UpdateArray {
                node, attribute, ..
            }
            | Operation::SpliceArray {
                node, attribute, ..
            }
            | Operation::SpliceText {
                node, attribute, ..
            }
            | Operation::FormatText {
                node, attribute, ..
            } => {
                let last = self.arrays.get(&(*node, *attribute));
                let is_known = |arrays: &BTreeSet<_>| arrays.contains(&(*node, *attribute));
                self.only_known.as_ref().is_none_or(is_known)
                    && last.is_none_or(|revision| *revision <= known)
            }
            _ => true,
        }
    }
}
