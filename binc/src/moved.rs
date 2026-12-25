//! Finding edits of arrays with old positions (SP10), and correcting those of texts (SP19).
//!
//! When somebody inserts elements into an array, those after it move. Unlike nodes, elements have no ids, so an
//! edit that was made without knowing this would change the wrong ones. It is rejected instead. In a text, the position
//! is moved, unless somebody has replaced the whole text.

use crate::alias::AliasMap;
use crate::error::InvalidOperation;
use crate::node_id::NodeId;
use crate::operation::Operation;
use crate::place::Place;
use crate::shift::{Movable, Shift, Shifts, cross};
use crate::text::TextId;
use std::collections::{BTreeMap, BTreeSet};

/// The arrays in which elements have moved, and the last revision where that happened
#[derive(Debug, Clone, Default)]
pub struct Moved {
    /// Also texts, if nobody can tell where their positions are now
    arrays: BTreeMap<TextId, usize>,
    /// What is known, if everything else is not. Otherwise everything is.
    only_known: Option<Known>,
    /// What others have done to positions in texts. Only for `Document::accept`.
    shifts: Shifts,
}

#[derive(Debug, Clone, Default)]
struct Known {
    arrays: BTreeSet<TextId>,
    /// Everything in a new node is known
    nodes: BTreeSet<NodeId>,
}

impl Moved {
    /// For edits by somebody who didn't tell what they knew, so no position is right until an array is set
    pub fn nothing_known() -> Moved {
        Moved {
            only_known: Some(Known::default()),
            ..Moved::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.arrays.is_empty() && self.only_known.is_none()
    }

    pub fn contains(&self, node: NodeId, attribute: usize) -> bool {
        let array = TextId::attribute(node, attribute);
        self.arrays.contains_key(&array)
    }

    /// Remember an operation that others have made
    pub fn note(&mut self, operation: &Operation, revision: usize) {
        if let Operation::SetArray {
            node, attribute, ..
        }
        | Operation::SpliceArray {
            node, attribute, ..
        } = operation
        {
            let array = TextId::attribute(*node, *attribute);
            let last = self.arrays.entry(array).or_default();
            *last = revision.max(*last);
        }
    }

    /// Remember that the positions in an array are not known
    pub(crate) fn note_array(&mut self, node: NodeId, attribute: usize) {
        let array = TextId::attribute(node, attribute);
        self.arrays.insert(array, usize::MAX);
    }

    /// Like `note`, and positions in a text are not known after changes of it either
    pub(crate) fn note_all(&mut self, operation: &Operation, revision: usize) {
        self.note(operation, revision);
        for text in Shift::of(operation).iter().flat_map(Shift::texts) {
            self.arrays.insert(text, revision);
        }
    }

    /// Remember how an operation that others have made moves the positions in a text
    pub fn note_shift(&mut self, operation: &Operation) {
        if let Some(shift) = Shift::of(operation) {
            self.shifts.push(shift);
        }
    }

    /// Move the positions in an operation past what others did. Call this for all their operations in order. It can
    /// become several operations, or none if there is nothing left to do.
    pub(crate) fn correct(
        &mut self,
        operation: Operation,
    ) -> Result<Vec<Operation>, InvalidOperation> {
        let mut operations = vec![operation];
        let result = cross(&mut operations, &mut self.shifts, &AliasMap::default());
        result.map_err(|_| InvalidOperation::OldPosition)?;
        Ok(operations)
    }

    /// Where a node goes after what others did, see `Shifts::place`. `rest` are the operations from the one that adds or moves
    /// it on, as they were sent.
    pub(crate) fn place(&self, place: Place, rest: &[Operation], aliases: &AliasMap) -> Place {
        self.shifts.place(place, rest, aliases)
    }

    /// Whether the positions in an operation are right, if whoever made it knew everything up to a revision.
    /// Call this for all their operations in order, because the positions are known after setting an array.
    pub fn check(&mut self, operation: &Operation, known: usize) -> bool {
        let is_known = |text: TextId| {
            let last = self.arrays.get(&text);
            let only = self.only_known.as_ref();
            only.is_none_or(|k| k.arrays.contains(&text) || k.nodes.contains(&text.node))
                && last.is_none_or(|revision| *revision <= known)
        };
        match operation {
            Operation::AddNode { id, .. } => {
                if let Some(known) = &mut self.only_known {
                    known.nodes.insert(*id);
                }
                true
            }
            Operation::UpdateArray {
                node, attribute, ..
            }
            | Operation::SpliceArray {
                node, attribute, ..
            } => is_known(TextId::attribute(*node, *attribute)),
            Operation::SpliceText { text, .. } | Operation::FormatText { text, .. } => {
                is_known(*text)
            }
            Operation::MoveText { from, to, .. } => is_known(*from) && is_known(*to),
            Operation::SetArray {
                node, attribute, ..
            } => self.set(TextId::attribute(*node, *attribute)),
            _ => match operation.shift(&AliasMap::default()) {
                Some(Shift::Replace { text }) => self.set(text),
                _ => true,
            },
        }
    }

    fn set(&mut self, text: TextId) -> bool {
        self.arrays.remove(&text);
        if let Some(known) = &mut self.only_known {
            known.arrays.insert(text);
        }
        true
    }
}
