use binc::document::Document;
use binc::node_id::NodeId;
use binc::node_store::{Node, NodeStore};
use binc::operation::Operation;
use std::sync::Arc;

/// A document at one moment. It doesn't change when the document does, so get a new one after an edit.
///
/// Getting one is cheap. But an edit has to copy the document as long as there is a view of it, so don't keep
/// one for longer than needed.
#[derive(Clone, Default)]
pub struct View {
    pub(crate) document: Arc<Document>,
}

impl View {
    pub fn nodes(&self) -> &NodeStore {
        &self.document.nodes
    }

    pub fn root(&self) -> &Node {
        self.nodes().root()
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes().get(id)
    }

    pub fn string_attribute(&self, node: NodeId, attribute: &str) -> Option<&str> {
        self.document.string_attribute(node, attribute)
    }

    /// The name of a type, or a description if it has none
    pub fn type_name(&self, id: Option<usize>) -> String {
        self.document.type_name(id)
    }

    pub fn attribute_name(&self, id: usize) -> String {
        self.document.attribute_name(id)
    }

    pub fn tag_name(&self, id: usize) -> String {
        self.document.tag_name(id)
    }

    /// The history of the document, including what has been undone after `revision`
    pub fn operations(&self) -> &[Operation] {
        self.document.journal.operations()
    }

    pub fn revision(&self) -> usize {
        self.document.revision()
    }

    /// False if the document has operations from a later version. It can't be edited then.
    pub fn can_edit(&self) -> bool {
        self.document.is_complete()
    }
}
