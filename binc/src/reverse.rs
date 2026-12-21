//! Edits that reverse other edits. Used to undo in a shared document, where the journal can only grow.

use crate::node_id::NodeId;
use crate::node_store::{Node, NodeStore};
use crate::operation::Operation;

/// A step of undoing or redoing a transaction. It can be made later than planned, when the document has
/// also been changed by others.
#[derive(Debug, Clone)]
pub(crate) enum Step {
    Apply(Operation),
    /// There is no operation for this, see `unset_attribute`
    UnsetAttribute {
        node: NodeId,
        attribute: usize,
    },
}

/// The steps that reverse an operation, which has not been applied yet. `None` if that is not possible.
///
/// A name that is defined for the first time stays defined, since others may already use it.
pub(crate) fn reverse(operation: &Operation, nodes: &NodeStore) -> Option<Vec<Step>> {
    let operations = match operation {
        Operation::AddNode { id, .. } => vec![Operation::RemoveNode { id: *id }],
        Operation::RemoveNode { id } => add_subtree(nodes, *id)?,
        Operation::MoveNode { id, .. } => {
            let (new_parent, index_in_new_parent) = position(nodes, *id)?;
            vec![Operation::MoveNode {
                id: *id,
                new_parent,
                index_in_new_parent,
            }]
        }
        Operation::SetType { node, .. } => vec![Operation::SetType {
            node: *node,
            type_id: nodes.get(*node)?.type_id.unwrap_or(0),
        }],
        Operation::SetName { node, .. } => vec![Operation::SetName {
            node: *node,
            name: nodes.get(*node)?.name.clone().unwrap_or_default(),
        }],
        Operation::SetAttribute {
            node, attribute, ..
        } => match nodes.get(*node)?.get_attribute(*attribute) {
            Some(value) => vec![Operation::SetAttribute {
                node: *node,
                attribute: *attribute,
                value: value.clone(),
            }],
            None if node.is_root() => return None,
            None => {
                return Some(vec![Step::UnsetAttribute {
                    node: *node,
                    attribute: *attribute,
                }]);
            }
        },
        Operation::SetTag { node, tag } | Operation::RemoveTag { node, tag } => {
            let tags = &nodes.get(*node)?.tags;
            let is_set = tags.contains(tag);
            match operation {
                Operation::SetTag { .. } if !is_set => vec![Operation::RemoveTag {
                    node: *node,
                    tag: *tag,
                }],
                Operation::RemoveTag { .. } if !is_set => vec![],
                // Set all tags again, because their order matters
                _ => {
                    let remove = tags.iter().map(|tag| Operation::RemoveTag {
                        node: *node,
                        tag: *tag,
                    });
                    let add = tags.iter().map(|tag| Operation::SetTag {
                        node: *node,
                        tag: *tag,
                    });
                    remove.chain(add).collect()
                }
            }
        }
        Operation::DefineTypeName { id, .. } => {
            let name = nodes.type_names.get(*id).map(str::to_string);
            let define = |name| Operation::DefineTypeName { id: *id, name };
            name.map(define).into_iter().collect()
        }
        Operation::DefineAttributeName { id, .. } => {
            let name = nodes.attribute_names.get(*id).map(str::to_string);
            let define = |name| Operation::DefineAttributeName { id: *id, name };
            name.map(define).into_iter().collect()
        }
        Operation::DefineTagName { id, .. } => {
            let name = nodes.tag_names.get(*id).map(str::to_string);
            let define = |name| Operation::DefineTagName { id: *id, name };
            name.map(define).into_iter().collect()
        }
        Operation::AddComment { .. } => return None,
        Operation::Transaction { .. }
        | Operation::Checksum { .. }
        | Operation::Snapshot { .. }
        | Operation::UnknownOperation { .. } => return None,
    };
    Some(operations.into_iter().map(Step::Apply).collect())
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
