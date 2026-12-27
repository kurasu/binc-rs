use std::fmt::Display;

#[derive(PartialEq, Clone, Copy, Debug, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId {
    pub(crate) id: usize,
}

impl NodeId {
    /// The root always exists, and is not created by an operation
    pub const ROOT_NODE: NodeId = NodeId { id: 0 };

    pub const fn new(id: usize) -> NodeId {
        NodeId { id }
    }

    pub fn index(&self) -> usize {
        self.id
    }

    pub fn is_root(&self) -> bool {
        *self == Self::ROOT_NODE
    }
}

/// Short for `NodeId::ROOT_NODE`
pub const ROOT: NodeId = NodeId::ROOT_NODE;

impl Display for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.id)
    }
}
