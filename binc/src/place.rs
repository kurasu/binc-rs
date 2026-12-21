//! Where a node goes among its siblings. An index alone is wrong when others have added or removed siblings
//! in the meantime.

use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::operation::Operation;

/// The place that a client meant when it added or moved a node
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Last,
    First,
    /// After a sibling. If that is gone, the index counts.
    After(NodeId),
}

impl Place {
    /// As it is sent to a server: 0, 1, or the id of the sibling + 1. That is at least 2, because the root
    /// is nobody's sibling.
    pub fn number(self) -> u64 {
        match self {
            Place::Last => 0,
            Place::First => 1,
            Place::After(id) => id.index() as u64 + 1,
        }
    }

    pub fn from_number(number: u64) -> Place {
        match number {
            0 => Place::Last,
            1 => Place::First,
            n => Place::After(NodeId::new(usize::try_from(n - 1).unwrap_or(usize::MAX))),
        }
    }
}

/// The parent, the index, and the node if it exists already, for an operation that has a place
fn target(operation: &mut Operation) -> Option<(NodeId, &mut usize, Option<NodeId>)> {
    match operation {
        Operation::AddNode {
            parent,
            index_in_parent,
            ..
        } => Some((*parent, index_in_parent, None)),
        Operation::MoveNode {
            id,
            new_parent,
            index_in_new_parent,
        } => Some((*new_parent, index_in_new_parent, Some(*id))),
        _ => None,
    }
}

pub(crate) fn has_place(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::AddNode { .. } | Operation::MoveNode { .. }
    )
}

/// The place that an operation gives a node, before it is applied
pub(crate) fn place_of(operation: &Operation, nodes: &NodeStore) -> Option<Place> {
    let mut operation = operation.clone();
    let (parent, index, moved) = target(&mut operation)?;
    let children = &nodes.get(parent)?.children;
    let old = moved.and_then(|id| children.iter().position(|c| *c == id));
    let count = children.len() - usize::from(old.is_some());
    if *index >= count {
        return Some(Place::Last);
    }
    let Some(previous) = index.checked_sub(1) else {
        return Some(Place::First);
    };
    // The index is counted without the moved node
    let is_after_old = old.is_some_and(|old| old <= previous);
    let previous = previous + usize::from(is_after_old);
    children.get(previous).map(|id| Place::After(*id))
}

/// Change the index to match the place. Without one, only reduce an index that is larger than the number of
/// children.
pub(crate) fn set_index(operation: &mut Operation, place: Option<Place>, nodes: &NodeStore) {
    let Some((parent, index, moved)) = target(operation) else {
        return;
    };
    let Some(parent) = nodes.get(parent) else {
        return;
    };
    let children = &parent.children;
    let old = moved.and_then(|id| children.iter().position(|c| *c == id));
    let count = children.len() - usize::from(old.is_some());
    *index = match place {
        Some(Place::Last) => count,
        Some(Place::First) => 0,
        Some(Place::After(sibling)) if Some(sibling) != moved => {
            // Usually it is still where it was
            let guess = index.wrapping_sub(1);
            let found = if children.get(guess) == Some(&sibling) {
                Some(guess)
            } else {
                children.iter().position(|c| *c == sibling)
            };
            match found {
                Some(found) => found + 1 - usize::from(old.is_some_and(|old| old < found)),
                None => count.min(*index),
            }
        }
        _ => count.min(*index),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_leads_back_to_the_index() {
        let mut nodes = NodeStore::new();
        let root = NodeId::ROOT_NODE;
        let add = |id: usize| Operation::AddNode {
            id: NodeId::new(id),
            node_type: 0,
            parent: root,
            index_in_parent: id - 1,
        };
        (1..=5).for_each(|id| add(id).apply(&mut nodes).unwrap());

        let moves = (1..=5).flat_map(|id| (0..5).map(move |index| (id, index)));
        let moves = moves.map(|(id, index)| Operation::MoveNode {
            id: NodeId::new(id),
            new_parent: root,
            index_in_new_parent: index,
        });
        let adds = (0..=5).map(|index| Operation::AddNode {
            id: NodeId::new(6),
            node_type: 0,
            parent: root,
            index_in_parent: index,
        });
        for operation in moves.chain(adds) {
            let place = place_of(&operation, &nodes);
            assert!(place.is_some());
            let mut copy = operation.clone();
            if let Some(Place::After(_)) = place {
                // The index is only used when the sibling is gone
                *target(&mut copy).unwrap().1 = 100;
            }
            set_index(&mut copy, place, &nodes);
            assert_eq!(copy.to_string(), operation.to_string());
            assert_eq!(place.map(|p| Place::from_number(p.number())), place);
        }
    }
}
