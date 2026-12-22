//! Finding edits of arrays with old positions (SP10).
//!
//! When somebody inserts elements into an array, those after it move. Unlike nodes, elements have no ids, so an
//! edit that was made without knowing this would change the wrong ones. It is rejected instead.

use crate::node_id::NodeId;
use crate::operation::Operation;
use std::collections::BTreeMap;

/// The arrays in which elements have moved, and the last revision where that happened
#[derive(Debug, Clone, Default)]
pub struct Moved(BTreeMap<(NodeId, usize), usize>);

impl Moved {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, node: NodeId, attribute: usize) -> bool {
        self.0.contains_key(&(node, attribute))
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
            let last = self.0.entry((*node, *attribute)).or_default();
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
                self.0.remove(&(*node, *attribute));
                true
            }
            Operation::UpdateArray {
                node, attribute, ..
            }
            | Operation::SpliceArray {
                node, attribute, ..
            } => {
                let last = self.0.get(&(*node, *attribute));
                last.is_none_or(|revision| *revision <= known)
            }
            _ => true,
        }
    }
}
