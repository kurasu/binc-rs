//! Reading nodes and their attributes by name.

use crate::attributes::{AttributeValue, FromValue};
use crate::comments::Comment;
use crate::node_id::NodeId;
use crate::node_store::{Node, NodeStore};
use crate::unit::Unit;

/// A node together with the names of its document, for reading it. It is small, and can be copied. See
/// [`NodeStore::node`].
///
/// ```
/// use binc::document::Document;
/// use binc::node_id::ROOT;
/// use binc::new_node::NewNode;
///
/// let mut doc = Document::default();
/// let list = doc.transact(|tx| {
///     let list = tx.add(ROOT, NewNode::new("list").name("Shopping"))?;
///     tx.add(list, NewNode::new("item").name("Milk").set("amount", 2u8))?;
///     tx.add(list, NewNode::new("item").name("Bread"))?;
///     Ok(list)
/// })?;
/// let list = doc.nodes.node(list).unwrap();
/// let amounts: Vec<_> = list.children().map(|item| item.get("amount").unwrap_or(1)).collect();
/// assert_eq!(amounts, [2, 1]);
/// # Ok::<(), binc::error::Error>(())
/// ```
#[derive(Clone, Copy)]
pub struct NodeRef<'a> {
    nodes: &'a NodeStore,
    node: &'a Node,
}

impl<'a> NodeRef<'a> {
    pub fn id(self) -> NodeId {
        self.node.id
    }

    /// The name, which is empty if there is none
    pub fn name(self) -> &'a str {
        self.node.get_name().unwrap_or("")
    }

    pub fn has_type(self, type_name: &str) -> bool {
        self.node.type_id.is_some()
            && self.node.type_id == self.nodes.type_names.get_index(type_name)
    }

    pub fn has_tag(self, tag: &str) -> bool {
        let tag = self.nodes.tag_names.get_index(tag);
        tag.is_some_and(|tag| self.node.tags.contains(&tag))
    }

    /// The value of an attribute. `None` if there is no such attribute, or if it isn't a `T`, see [`FromValue`].
    pub fn get<T: FromValue<'a>>(self, attribute: &str) -> Option<T> {
        let id = self.nodes.attribute_names.get_index(attribute)?;
        let value = self.node.get_attribute(id)?;
        T::from_value_with_digits(value, self.node.get_unit(id).map_or(0, |unit| unit.digits))
    }

    /// What the number or the array in an attribute is measured in (SP21), if it has a unit. See [`Node::get_unit`].
    pub fn unit(self, attribute: &str) -> Option<&'a Unit> {
        let id = self.nodes.attribute_names.get_index(attribute)?;
        self.node.get_unit(id)
    }

    /// The characters of a text in pieces with the same formats, or a string as one piece without any. It is empty if
    /// there is neither. [`Transaction::set_spans`](crate::transaction::Transaction::set_spans) is the opposite.
    pub fn spans(self, attribute: &str) -> Vec<Span> {
        match self.get::<&AttributeValue>(attribute) {
            Some(AttributeValue::String(text)) if !text.is_empty() => vec![Span::new(text)],
            Some(AttributeValue::Text(text)) => {
                let runs = text.runs().into_iter();
                runs.map(|(range, formats)| Span {
                    text: text.string(range),
                    formats: formats
                        .iter()
                        .map(|(id, value)| (self.nodes.attribute_name(id), value.clone()))
                        .collect(),
                })
                .collect()
            }
            _ => vec![],
        }
    }

    /// `None` for the root
    pub fn parent(self) -> Option<NodeRef<'a>> {
        self.nodes.node(self.node.parent?)
    }

    pub fn children(self) -> impl DoubleEndedIterator<Item = NodeRef<'a>> {
        let children = self.node.children.iter();
        children.filter_map(move |id| self.nodes.node(*id))
    }

    /// This node and everything below it, in the order in which a tree shows it
    pub fn walk(self) -> impl Iterator<Item = NodeRef<'a>> {
        // Not recursive, since it can be deeper than the stack
        let mut next = vec![self];
        std::iter::from_fn(move || {
            let node = next.pop()?;
            next.extend(node.children().rev());
            Some(node)
        })
    }

    /// The comments that aren't removed, in the order in which they were added. [`NodeStore::discussions`] has them
    /// with their answers.
    pub fn comments(self) -> impl DoubleEndedIterator<Item = &'a Comment> {
        let comments = self.nodes.comments_on(self.node.id);
        comments.filter(|comment| !comment.is_removed)
    }

    /// The node itself, with ids instead of names
    pub fn node(self) -> &'a Node {
        self.node
    }
}

impl std::fmt::Debug for NodeRef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.node.fmt(f)
    }
}

impl NodeStore {
    /// A node, for reading it by the names of its attributes
    pub fn node(&self, id: NodeId) -> Option<NodeRef<'_>> {
        let node = self.get(id)?;
        Some(NodeRef { nodes: self, node })
    }

    /// All nodes of a type, in the order in which a tree shows them
    pub fn find<'a>(&'a self, type_name: &str) -> impl Iterator<Item = NodeRef<'a>> + use<'a> {
        let type_id = self.type_names.get_index(type_name);
        let root = type_id.and_then(|_| self.node(NodeId::ROOT_NODE));
        let nodes = root.into_iter().flat_map(NodeRef::walk);
        nodes.filter(move |node| node.node.type_id == type_id)
    }
}

/// Some characters with the same formats, which are names with values. See [`NodeRef::spans`].
#[derive(Debug, Clone)]
pub struct Span {
    pub text: String,
    /// If the same name is there twice, the last one counts
    pub formats: Vec<(String, AttributeValue)>,
}

impl Span {
    pub fn new(text: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            formats: vec![],
        }
    }

    /// Add a format
    pub fn with(mut self, format: impl Into<String>, value: impl Into<AttributeValue>) -> Span {
        self.formats.push((format.into(), value.into()));
        self
    }
}

impl From<&str> for Span {
    fn from(text: &str) -> Span {
        Span::new(text)
    }
}

impl From<String> for Span {
    fn from(text: String) -> Span {
        Span::new(text)
    }
}
