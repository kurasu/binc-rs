//! Edits that reverse other edits. Used to undo in a shared document, where the journal can only grow.

use crate::alias::{IdKind, defined_name};
use crate::attributes::AttributeValue;
use crate::node_id::NodeId;
use crate::node_store::{Node, NodeStore};
use crate::operation::Operation;
use crate::place::Place;

/// A step of undoing or redoing a transaction. It can be made much later than it was planned, when the document
/// has also been changed by others. So each step knows what the transaction did, and is only made as long as
/// that is still there: undo never overwrites a later change by someone else.
#[derive(Debug, Clone)]
pub(crate) enum Step {
    /// Set a name or a type, unless it is not what `undoes` has set any more
    Set {
        operation: Operation,
        undoes: Operation,
    },
    /// Set or remove an attribute, unless its value is not `from` any more
    SetAttribute {
        node: NodeId,
        attribute: usize,
        to: Option<AttributeValue>,
        from: Option<AttributeValue>,
    },
    /// Go back to the tags in `to`. If others changed the tags, only what was done with this one is reversed.
    SetTags {
        node: NodeId,
        tag: usize,
        to: Vec<usize>,
        from: Vec<usize>,
    },
    Move {
        id: NodeId,
        to: Position,
        from: Position,
    },
    /// Remove a node that was added, unless others changed it or put something into it. This has the node as
    /// the transaction left it.
    Remove { node: Node, parent: NodeId },
    /// Add a node that was removed, with everything below it
    Add {
        operations: Vec<Operation>,
        position: Position,
    },
}

/// Where a node is. An index alone is not enough, since others can add and remove siblings.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Position {
    pub parent: NodeId,
    pub index: usize,
    pub previous: Option<NodeId>,
    pub next: Option<NodeId>,
}

impl Position {
    /// `None` for the root
    pub fn of(nodes: &NodeStore, id: NodeId) -> Option<Position> {
        let id = nodes.resolve(id);
        let parent = nodes.get(id)?.parent?;
        let siblings = &nodes.get(parent)?.children;
        let index = siblings.iter().position(|c| *c == id)?;
        Some(Position {
            parent,
            index,
            previous: index.checked_sub(1).map(|i| siblings[i]),
            next: siblings.get(index + 1).copied(),
        })
    }

    /// Next to a sibling that it had. `None` if both are gone, and then the index counts.
    pub fn place(&self, nodes: &NodeStore, id: NodeId) -> Option<Place> {
        let siblings = &nodes.get(self.parent)?.children;
        let find = |sibling: Option<NodeId>| {
            let sibling = nodes.resolve(sibling?);
            siblings.iter().position(|c| *c == sibling)
        };
        if self.previous.is_none() {
            return Some(Place::First);
        }
        if let Some(index) = find(self.previous) {
            return Some(Place::After(siblings[index]));
        }
        let before = &siblings[..find(self.next)?];
        let id = nodes.resolve(id);
        let previous = before.iter().rev().find(|c| **c != id);
        Some(previous.map_or(Place::First, |c| Place::After(*c)))
    }

    /// Whether a node has not been moved since it was here. Then it has the same parent, and also a neighbour
    /// that it had, unless others added or removed some on both sides.
    pub fn is_still(&self, nodes: &NodeStore, id: NodeId) -> bool {
        let same = |a: Option<NodeId>, b: Option<NodeId>| {
            a.map(|id| nodes.resolve(id)) == b.map(|id| nodes.resolve(id))
        };
        Position::of(nodes, id).is_some_and(|now| {
            now.parent == nodes.resolve(self.parent)
                && (same(now.previous, self.previous) || same(now.next, self.next))
        })
    }
}

/// The steps for two single edits of the same thing that were merged into one: undo goes back to before the
/// first, as long as the result of the second is still there
pub(crate) fn merge(first: &mut Option<Vec<Step>>, second: Option<Vec<Step>>) {
    if let (Some([first]), Some(second)) = (first.as_deref_mut(), second)
        && let Some(second) = second.into_iter().next()
    {
        first.merge(second);
    }
}

impl Step {
    fn merge(&mut self, later: Step) {
        match (self, later) {
            (Step::Set { undoes, .. }, Step::Set { undoes: new, .. }) => *undoes = new,
            (Step::SetAttribute { from, .. }, Step::SetAttribute { from: new, .. }) => *from = new,
            (Step::Move { from, .. }, Step::Move { from: new, .. }) => *from = new,
            _ => {}
        }
    }
}

/// The step that reverses an operation, which has been applied between the two states. `None` if that is not
/// possible, and an empty list if there is nothing to do.
///
/// A name that is defined for the first time stays defined, since others may already use it.
pub(crate) fn reverse(
    operation: &Operation,
    before: &Before,
    after: &NodeStore,
) -> Option<Vec<Step>> {
    let set = |reverse| Step::Set {
        operation: reverse,
        undoes: operation.clone(),
    };
    let step = match (operation, before) {
        (Operation::AddNode { id, parent, .. }, _) => Step::Remove {
            node: after.get(*id)?.clone(),
            parent: *parent,
        },
        (Operation::RemoveNode { .. }, Before::Subtree(operations, position)) => Step::Add {
            operations: operations.clone(),
            position: position.clone(),
        },
        (Operation::MoveNode { id, .. }, Before::Position(position)) => Step::Move {
            id: *id,
            to: position.clone(),
            from: Position::of(after, *id)?,
        },
        (Operation::SetType { node, .. }, Before::Type(type_id)) => set(Operation::SetType {
            node: *node,
            type_id: type_id.unwrap_or(0),
        }),
        (Operation::SetName { node, .. }, Before::Name(name)) => set(Operation::SetName {
            node: *node,
            name: name.clone().unwrap_or_default(),
        }),
        (
            Operation::SetAttribute {
                node,
                attribute,
                value,
            },
            Before::Attribute(old),
        ) => {
            if node.is_root() && old.is_none() {
                return None;
            }
            Step::SetAttribute {
                node: *node,
                attribute: *attribute,
                to: old.clone(),
                from: Some(value.clone()),
            }
        }
        (
            Operation::SetTag { node, tag } | Operation::RemoveTag { node, tag },
            Before::Tags(tags),
        ) => {
            let from = after.get(*node)?.tags.clone();
            if from == *tags {
                return Some(vec![]);
            }
            Step::SetTags {
                node: *node,
                tag: *tag,
                to: tags.clone(),
                from,
            }
        }
        (_, Before::DefinedName(None)) => return Some(vec![]),
        (Operation::DefineTypeName { id, .. }, Before::DefinedName(Some(name))) => {
            set(Operation::DefineTypeName {
                id: *id,
                name: name.clone(),
            })
        }
        (Operation::DefineAttributeName { id, .. }, Before::DefinedName(Some(name))) => {
            set(Operation::DefineAttributeName {
                id: *id,
                name: name.clone(),
            })
        }
        (Operation::DefineTagName { id, .. }, Before::DefinedName(Some(name))) => {
            set(Operation::DefineTagName {
                id: *id,
                name: name.clone(),
            })
        }
        _ => return None,
    };
    Some(vec![step])
}

/// What an operation is about to change
pub(crate) enum Before {
    /// Nothing that `reverse` has to know, or it can't be reversed
    Nothing,
    Subtree(Vec<Operation>, Position),
    Position(Position),
    Type(Option<usize>),
    Name(Option<String>),
    Attribute(Option<AttributeValue>),
    Tags(Vec<usize>),
    DefinedName(Option<String>),
}

impl Before {
    pub fn new(operation: &Operation, nodes: &NodeStore) -> Before {
        Self::find(operation, nodes).unwrap_or(Before::Nothing)
    }

    fn find(operation: &Operation, nodes: &NodeStore) -> Option<Before> {
        if let Some((kind, id, _)) = defined_name(operation) {
            let name = nodes.names(kind).and_then(|n| n.get(id));
            return Some(Before::DefinedName(name.map(str::to_string)));
        }
        Some(match operation {
            Operation::RemoveNode { id } => {
                Before::Subtree(add_subtree(nodes, *id)?, Position::of(nodes, *id)?)
            }
            Operation::MoveNode { id, .. } => Before::Position(Position::of(nodes, *id)?),
            Operation::SetType { node, .. } => Before::Type(nodes.get(*node)?.type_id),
            Operation::SetName { node, .. } => Before::Name(nodes.get(*node)?.name.clone()),
            Operation::SetAttribute {
                node, attribute, ..
            } => Before::Attribute(nodes.get(*node)?.get_attribute(*attribute).cloned()),
            Operation::SetTag { node, .. } | Operation::RemoveTag { node, .. } => {
                Before::Tags(nodes.get(*node)?.tags.clone())
            }
            _ => Before::Nothing,
        })
    }
}

/// Whether what an operation has set is still the same
pub(crate) fn is_still_set(operation: &Operation, nodes: &NodeStore) -> bool {
    let mut operation = operation.clone();
    nodes.resolve_operation(&mut operation);
    if let Some((kind, id, name)) = defined_name(&operation) {
        return nodes.names(kind).and_then(|n| n.get(id)) == Some(name);
    }
    match &operation {
        Operation::SetType { node, type_id } => nodes
            .get(*node)
            .is_some_and(|n| nodes.resolve_id(IdKind::Type, n.type_id.unwrap_or(0)) == *type_id),
        Operation::SetName { node, name } => nodes
            .get(*node)
            .is_some_and(|n| n.name.as_deref().unwrap_or_default() == name),
        _ => false,
    }
}

/// Compares the bytes, because NaN is not equal to itself
pub(crate) fn is_same_value(a: Option<&AttributeValue>, b: Option<&AttributeValue>) -> bool {
    let encode = |value: Option<&AttributeValue>| {
        let set = |value: &AttributeValue| Operation::SetAttribute {
            node: NodeId::ROOT_NODE,
            attribute: 0,
            value: value.clone(),
        };
        value.map(|v| set(v).encode())
    };
    encode(a) == encode(b)
}

/// Whether a node is as it was: its type, name, attributes, tags and comments, but not its children
pub(crate) fn has_same_content(old: &Node, now: &Node, nodes: &NodeStore) -> bool {
    let sorted = |node: &Node| {
        let mut operations: Vec<Vec<u8>> = content(node)
            .chain([Operation::SetType {
                node: node.id,
                type_id: node.type_id.unwrap_or(0),
            }])
            .map(|mut operation| {
                nodes.resolve_operation(&mut operation);
                operation.encode()
            })
            .collect();
        operations.sort();
        operations
    };
    sorted(old) == sorted(now)
}

/// The node whose content an operation changes, if it changes nothing else
pub(crate) fn changed_node(operation: &Operation) -> Option<NodeId> {
    match operation {
        Operation::SetType { node, .. }
        | Operation::SetName { node, .. }
        | Operation::SetAttribute { node, .. }
        | Operation::SetTag { node, .. }
        | Operation::RemoveTag { node, .. }
        | Operation::AddComment { node, .. } => Some(*node),
        _ => None,
    }
}

/// The operations that remove an attribute from a node, by replacing the node with a new one that has the
/// same id. Its children are kept. Not possible for the root.
pub(crate) fn unset_attribute(
    nodes: &NodeStore,
    id: NodeId,
    attribute: usize,
) -> Option<Vec<Operation>> {
    let node = nodes.get(id)?;
    let (parent, index) = position(nodes, id)?;
    let siblings = nodes.get(parent)?.children.len();
    let move_child = |child: &NodeId, new_parent, index_in_new_parent| Operation::MoveNode {
        id: *child,
        new_parent,
        index_in_new_parent,
    };

    let mut operations = vec![];
    for (i, child) in node.children.iter().enumerate() {
        operations.push(move_child(child, parent, siblings + i));
    }
    operations.push(Operation::RemoveNode { id });
    operations.push(add_node(node, parent, index));
    operations.extend(content(node).filter(
        |operation| !matches!(operation, Operation::SetAttribute { attribute: a, .. } if *a == attribute),
    ));
    for (i, child) in node.children.iter().enumerate() {
        operations.push(move_child(child, id, i));
    }
    Some(operations)
}

/// The parent of a node, and the index in it. `None` for the root.
fn position(nodes: &NodeStore, id: NodeId) -> Option<(NodeId, usize)> {
    let parent = nodes.get(id)?.parent?;
    let index = nodes.get(parent)?.children.iter().position(|c| *c == id)?;
    Some((parent, index))
}

fn add_node(node: &Node, parent: NodeId, index_in_parent: usize) -> Operation {
    Operation::AddNode {
        id: node.id,
        node_type: node.type_id.unwrap_or(0),
        parent,
        index_in_parent,
    }
}

/// The operations that add a node as it is now, with everything below it
fn add_subtree(nodes: &NodeStore, id: NodeId) -> Option<Vec<Operation>> {
    let (parent, index) = position(nodes, id)?;
    let mut operations = vec![];
    // Not recursive, since the tree can be deeper than the stack
    let mut next = vec![(id, parent, index)];
    while let Some((id, parent, index)) = next.pop() {
        let node = nodes.get(id)?;
        operations.push(add_node(node, parent, index));
        operations.extend(content(node));
        let children = node.children.iter().enumerate().rev();
        next.extend(children.map(|(index, child)| (*child, id, index)));
    }
    Some(operations)
}

/// The operations that give a new node the same content
fn content(node: &Node) -> impl Iterator<Item = Operation> {
    let id = node.id;
    let name = node.name.iter().map(move |name| Operation::SetName {
        node: id,
        name: name.clone(),
    });
    let attributes = node
        .attributes
        .iter()
        .map(move |a| Operation::SetAttribute {
            node: id,
            attribute: a.key,
            value: a.value.clone(),
        });
    let tags = node.tags.iter();
    let tags = tags.map(move |tag| Operation::SetTag {
        node: id,
        tag: *tag,
    });
    let comments = node.comments.comments.iter();
    let comments = comments.map(move |c| Operation::AddComment {
        node: id,
        comment: c.text.clone(),
        author: c.author.clone(),
        response_to: c.response_to.unwrap_or(0),
    });
    name.chain(attributes).chain(tags).chain(comments)
}
