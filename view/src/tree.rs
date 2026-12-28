//! The rows of a tree

use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::View;

/// A node that is visible, because all nodes above it are expanded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub id: NodeId,
    pub depth: usize,
}

/// The nodes that are visible, in order, but not more than the limit
pub fn visible_rows(view: &View, is_expanded: impl Fn(Row) -> bool, limit: usize) -> Vec<Row> {
    let mut rows = vec![];
    // Not recursive, since the tree can be deeper than the stack
    let mut next = vec![Row {
        id: NodeId::ROOT_NODE,
        depth: 0,
    }];
    while let Some(row) = next.pop().filter(|_| rows.len() < limit) {
        rows.push(row);
        if let Some(node) = view.get(row.id).filter(|_| is_expanded(row)) {
            let depth = row.depth + 1;
            next.extend(node.children.iter().rev().map(|id| Row { id: *id, depth }));
        }
    }
    rows
}

/// What people know a node by: its name, or else the first text in it
pub fn title(node: &Node) -> Option<&str> {
    let mut texts = node.attributes.iter().filter_map(|a| match &a.value {
        AttributeValue::String(text) if !text.is_empty() => Some(text.as_str()),
        _ => None,
    });
    node.get_name().or_else(|| texts.next())
}

/// The nodes above a node, up to the root
pub fn ancestors(view: &View, id: NodeId) -> impl Iterator<Item = NodeId> {
    let parent = |id: NodeId| view.get(id).and_then(|node| node.parent);
    std::iter::successors(parent(id), move |id| parent(*id))
}
