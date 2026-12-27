use binc::document::Document;
use binc::node_id::NodeId;
use binc::node_ref::NodeRef;
use binc::node_store::{Node, NodeStore};
use std::sync::Arc;

/// A document at one moment. It doesn't change when the document does, so get a new one after an edit.
///
/// Getting one is cheap. But an edit has to copy the document as long as there is a view of it, so don't keep
/// one for longer than needed.
#[derive(Clone)]
pub struct View(pub(crate) Source);

#[derive(Clone)]
pub(crate) enum Source {
    Document(Arc<Document>),
    Nodes(Arc<NodeStore>),
}

impl Default for View {
    /// A view of an empty document
    fn default() -> Self {
        View(Source::Document(Arc::default()))
    }
}

impl View {
    pub fn nodes(&self) -> &NodeStore {
        match &self.0 {
            Source::Document(document) => &document.nodes,
            Source::Nodes(nodes) => nodes,
        }
    }

    pub fn root(&self) -> &Node {
        self.nodes().root()
    }

    /// A new node of a document on a server has a temporary id, which stays valid. Its `Node::id` changes when
    /// the server has confirmed it, so use `resolve` before comparing ids.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes().get(id)
    }

    /// A node, for reading it by the names of its attributes
    pub fn node(&self, id: NodeId) -> Option<NodeRef<'_>> {
        self.nodes().node(id)
    }

    /// All nodes of a type, in the order in which a tree shows them
    pub fn find<'a>(&'a self, type_name: &str) -> impl Iterator<Item = NodeRef<'a>> + use<'a> {
        self.nodes().find(type_name)
    }

    /// The id that a node has now, see `get`
    pub fn resolve(&self, id: NodeId) -> NodeId {
        self.nodes().resolve(id)
    }

    pub fn string_attribute(&self, node: NodeId, attribute: &str) -> Option<&str> {
        self.nodes().string_attribute(node, attribute)
    }

    /// The name of a type, or a description if it has none
    pub fn type_name(&self, id: Option<usize>) -> String {
        self.nodes().type_name(id)
    }

    pub fn attribute_name(&self, id: usize) -> String {
        self.nodes().attribute_name(id)
    }

    pub fn tag_name(&self, id: usize) -> String {
        self.nodes().tag_name(id)
    }

    /// What kind of document it is, usually a URI, if it tells (SP7)
    pub fn document_type(&self) -> Option<&str> {
        self.string_attribute(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE)
    }

    /// False if the document has operations from a later version. It can't be edited then.
    pub fn can_edit(&self) -> bool {
        self.nodes().is_complete()
    }
}
