//! Finding edits of arrays with old positions (SP10).
//!
//! When somebody inserts elements into an array, those after it move. Unlike nodes, elements have no ids, so an
//! edit that was made without knowing this would change the wrong ones. It is rejected instead.

use crate::node_id::NodeId;
use crate::operation::Operation;
use std::collections::{BTreeMap, BTreeSet};

/// The arrays in which elements have moved, and the last revision where that happened
#[derive(Debug, Clone, Default)]
pub struct Moved {
    arrays: BTreeMap<(NodeId, usize), usize>,
    /// Those that are known, if the others are not. Otherwise all others are.
    only_known: Option<BTreeSet<(NodeId, usize)>>,
}

impl Moved {
    /// For edits by somebody who didn't tell what they knew, so no position is right until an array is set
    pub fn nothing_known() -> Moved {
        Moved {
            arrays: BTreeMap::new(),
            only_known: Some(BTreeSet::new()),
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
        } = operation
        {
            let last = self.arrays.entry((*node, *attribute)).or_default();
            *last = revision.max(*last);
        }
    }

    /// Whether the positions in an operation are right, if whoever made it knew everything up to a revision.
    /// Call this for all their operations in order, because the positions are known after setting an array.
    pub fn check(&mut self, operation: &Operation, known: usize) -> bool {
        match operation {
            Operation::SetArray {
                node, attribute, ..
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
