//! Adding nodes with everything that belongs to them.

use crate::attributes::AttributeValue;
use crate::unit::{Decimal, Unit};

/// What a new node is going to be, for [`Transaction::add`](crate::transaction::Transaction::add). A type is enough,
/// so `"item"` can be used instead of `NewNode::new("item")`.
#[derive(Debug, Clone, Default)]
pub struct NewNode {
    pub(crate) type_name: String,
    pub(crate) name: String,
    pub(crate) index: Option<usize>,
    pub(crate) attributes: Vec<(String, AttributeValue)>,
    pub(crate) units: Vec<(String, Unit)>,
    pub(crate) decimals: Vec<(String, Decimal, String)>,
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

    /// Give it a number or an array with what that is measured in (SP21), such as `kg` or `EUR`
    pub fn set_with_unit(
        mut self,
        attribute: impl Into<String>,
        value: impl Into<AttributeValue>,
        unit: impl Into<Unit>,
    ) -> NewNode {
        let attribute = attribute.into();
        self.units.push((attribute.clone(), unit.into()));
        self.set(attribute, value)
    }

    /// Give it an exact number, see [`Transaction::set_decimal`](crate::transaction::Transaction::set_decimal)
    pub fn set_decimal(
        mut self,
        attribute: impl Into<String>,
        number: Decimal,
        unit: impl Into<String>,
    ) -> NewNode {
        self.decimals.push((attribute.into(), number, unit.into()));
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
