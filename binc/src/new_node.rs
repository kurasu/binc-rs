//! Adding nodes with everything that belongs to them.

use crate::attributes::AttributeValue;

/// What a new node is going to be, for [`Transaction::add`](crate::transaction::Transaction::add). A type is enough,
/// so `"item"` can be used instead of `NewNode::new("item")`.
#[derive(Debug, Clone, Default)]
pub struct NewNode {
    pub(crate) type_name: String,
    pub(crate) name: String,
    pub(crate) index: Option<usize>,
    pub(crate) attributes: Vec<(String, AttributeValue)>,
    pub(crate) tags: Vec<String>,
}

impl NewNode {
    /// An empty name of a type means that it is undefined
    pub fn new(type_name: impl Into<String>) -> NewNode {
        NewNode {
            type_name: type_name.into(),
            ..NewNode::default()
        }
    }

    pub fn name(mut self, name: impl Into<String>) -> NewNode {
        self.name = name.into();
        self
    }

    /// Its index among the children of the parent. Without this, it is the last one.
    pub fn at(mut self, index: usize) -> NewNode {
        self.index = Some(index);
        self
    }

    /// Give it an attribute
    pub fn set(
        mut self,
        attribute: impl Into<String>,
        value: impl Into<AttributeValue>,
    ) -> NewNode {
        self.attributes.push((attribute.into(), value.into()));
        self
    }

    pub fn tag(mut self, tag: impl Into<String>) -> NewNode {
        self.tags.push(tag.into());
        self
    }
}

impl From<&str> for NewNode {
    fn from(type_name: &str) -> NewNode {
        NewNode::new(type_name)
    }
}
