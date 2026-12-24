//! Sources and references (SP17): other documents that a document uses, and values that stand for a node, here or in
//! one of those. Nothing in a document depends on what is in its sources, or on whether they can be found.

use crate::alias::{IdKind, Key};
use crate::attributes::AttributeValue;
use crate::error::InvalidOperation;
use crate::node_id::NodeId;
use crate::node_store::{FIRST_ALIAS, NodeStore};
use crate::text::can_be_format;
use std::fmt::{Display, Formatter};
use uuid::Uuid;

/// Another document that this one uses
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The `binc.id` of the document. It never changes.
    pub document: Uuid,
    /// For people
    pub name: String,
    /// Where it is. It can be relative to the address of this document, and is percent-encoded. It is empty if nobody
    /// knows.
    pub address: String,
}

/// The value of an attribute that stands for a node. The node may be gone, or may never have existed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The id of the source, or `None` for a node of this document
    pub source: Option<usize>,
    /// The root stands for the whole document
    pub node: NodeId,
    /// What the node was called when the reference was made, to show if it can't be found. It can be empty.
    pub name: String,
}

impl Reference {
    /// To a node of the same document
    pub fn here(node: NodeId) -> Reference {
        Reference {
            source: None,
            node,
            name: String::new(),
        }
    }

    /// To a node of a source, which has to be confirmed by the server of that document. The name is what the node is
    /// called now.
    pub fn to(source: usize, node: NodeId, name: &str) -> Reference {
        Reference {
            source: Some(source),
            node,
            name: name.to_string(),
        }
    }
}

impl Reference {
    pub(crate) fn for_each_id(&mut self, mut f: impl FnMut(IdKind, &mut usize)) {
        // A node of a source has an id from there
        match &mut self.source {
            Some(source) => f(IdKind::Source, source),
            None => f(IdKind::Node, &mut self.node.id),
        }
    }
}

/// The name, and the node as in the address of a document
impl Display for Reference {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        if !self.name.is_empty() {
            write!(f, "{} ", self.name)?;
        }
        match self.source {
            Some(source) => write!(f, "(source {source} #{})", self.node),
            None => write!(f, "(#{})", self.node),
        }
    }
}

impl NodeStore {
    /// The other documents that this one uses, by id
    pub fn sources(&self) -> impl DoubleEndedIterator<Item = (usize, &Source)> {
        self.sources.iter().map(|(id, source)| (*id, source))
    }

    /// In a `Replica`, this also takes an alias
    pub fn source(&self, id: usize) -> Option<&Source> {
        self.sources.get(&self.resolve_id(IdKind::Source, id))
    }

    /// The id of the source that is a document
    pub fn find_source(&self, document: Uuid) -> Option<usize> {
        let mut sources = self.sources();
        sources.find_map(|(id, s)| (s.document == document).then_some(id))
    }

    pub(crate) fn set_source(
        &mut self,
        id: usize,
        source: &Source,
    ) -> Result<(), InvalidOperation> {
        self.check_id(id)?;
        if id == 0 {
            return Err(InvalidOperation::SourceZero);
        }
        match self.find(IdKind::Source, Key::Document(source.document)) {
            Some(other) if other != id => return Err(InvalidOperation::DuplicateSource(other)),
            None if self.sources.contains_key(&id) => {
                return Err(InvalidOperation::OtherDocument(id));
            }
            _ => {}
        }
        self.sources.insert(id, source.clone());
        self.mark_used(IdKind::Source, id);
        Ok(())
    }

    /// Whether an attribute can have this value
    pub(crate) fn check_value(&self, value: &AttributeValue) -> Result<(), InvalidOperation> {
        match value {
            AttributeValue::Reference(reference) => self.check_reference(reference),
            AttributeValue::Text(text) => {
                if text.len() > self.max_array_size {
                    return Err(InvalidOperation::TooLarge);
                }
                text.chunks().try_for_each(|(_, formats)| {
                    formats.iter().try_for_each(|(id, value)| {
                        self.check_id(id)?;
                        self.check_format(value)
                    })
                })
            }
            _ => Ok(()),
        }
    }

    /// Whether characters of a text can have this value as a format
    pub(crate) fn check_format(&self, value: &AttributeValue) -> Result<(), InvalidOperation> {
        match value {
            AttributeValue::Reference(reference) => self.check_reference(reference),
            value if can_be_format(value) => Ok(()),
            _ => Err(InvalidOperation::NotAFormat),
        }
    }

    /// Whether an attribute can have a reference as its value. The node is not checked, because nobody could do that
    /// in another document, and because it can be removed later.
    pub(crate) fn check_reference(&self, reference: &Reference) -> Result<(), InvalidOperation> {
        let node = reference.node.index();
        match reference.source {
            None => self.check_id(node),
            Some(source) => {
                self.check_id(source)?;
                if !self.sources.contains_key(&source) {
                    return Err(InvalidOperation::SourceNotFound(source));
                }
                // An alias there means nothing here
                match node < FIRST_ALIAS {
                    true => Ok(()),
                    false => Err(InvalidOperation::IdOutOfRange(node)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attributes::AttributeValue;
    use crate::document::Document;
    use crate::error::Error;
    use crate::replica::{Replica, Unconfirmed};
    use crate::transaction::Transaction;

    const ROOT: NodeId = NodeId::ROOT_NODE;
    const PEOPLE: Uuid = Uuid::from_u128(1);

    fn reference(nodes: &NodeStore, node: NodeId) -> Option<Reference> {
        let key = nodes.attribute_names.get_index("who")?;
        match nodes.get(node)?.get_attribute(key) {
            Some(AttributeValue::Reference(reference)) => Some(reference.clone()),
            _ => None,
        }
    }

    #[test]
    fn what_is_valid() {
        let mut doc = Document::default();
        let invalid = |doc: &mut Document, source: Option<usize>, node: usize| {
            let node = NodeId::new(node);
            let name = String::new();
            let reference = Reference { source, node, name };
            match doc.transact(|tx| tx.set_attribute(ROOT, "who", reference)) {
                Ok(()) => None,
                Err(Error::Invalid(reason)) => Some(reason),
                Err(other) => panic!("{other}"),
            }
        };
        use InvalidOperation::*;
        assert_eq!(invalid(&mut doc, Some(1), 1), Some(SourceNotFound(1)));
        let people = doc.transact(|tx| tx.add_source(PEOPLE, "People", "people.binc"));
        assert_eq!(people.unwrap(), 1);
        assert_eq!(invalid(&mut doc, Some(1), 1), None);
        let alias = IdOutOfRange(FIRST_ALIAS);
        assert_eq!(invalid(&mut doc, Some(1), FIRST_ALIAS), Some(alias.clone()));
        assert_eq!(invalid(&mut doc, None, FIRST_ALIAS), Some(alias));
        // The node doesn't have to exist
        assert_eq!(invalid(&mut doc, None, 99), None);

        let set = |id, document| {
            let (name, address) = Default::default();
            let source = Source {
                document,
                name,
                address,
            };
            crate::operation::Operation::SetSource { id, source }
        };
        for (operation, expected) in [
            (set(0, Uuid::from_u128(2)), SourceZero),
            (set(1, Uuid::from_u128(2)), OtherDocument(1)),
            (set(2, PEOPLE), DuplicateSource(1)),
            (
                set(FIRST_ALIAS, Uuid::from_u128(2)),
                IdOutOfRange(FIRST_ALIAS),
            ),
        ] {
            match doc.apply(operation) {
                Err(Error::Invalid(reason)) => assert_eq!(reason, expected),
                other => panic!("{other:?} instead of {expected}"),
            }
        }
        // It exists already, so it stays as it is
        let again = doc.transact(|tx| tx.add_source(PEOPLE, "Others", "others.binc"));
        assert_eq!(again.unwrap(), 1);
        assert_eq!(doc.nodes.source(1).unwrap().name, "People");
    }

    /// References and sources that are made without a server have aliases until it answers
    #[test]
    fn aliases() {
        let replica = |n| {
            Replica::resume(
                Uuid::from_u128(n),
                Document::default(),
                Unconfirmed::default(),
            )
        };
        let mut ann = replica(1);
        let id = ann.transact(|tx| {
            let task = tx.add_node("task", ROOT)?;
            let source = tx.add_source(PEOPLE, "People", "people.binc")?;
            tx.set_attribute(task, "who", Reference::to(source, NodeId::new(7), "Walter"))?;
            let person = tx.add_node("person", ROOT)?;
            // The server still knows which one it was
            tx.remove_node(person)?;
            tx.set_attribute(ROOT, "who", Reference::here(person))?;
            Ok(task)
        });
        let task = id.unwrap();
        let nodes = ann.nodes();
        assert!(reference(nodes, task).unwrap().source.unwrap() >= FIRST_ALIAS);
        let person = reference(nodes, ROOT).unwrap().node;
        assert!(person.index() >= FIRST_ALIAS && !nodes.exists(person));
        // One that nobody has added
        let unknown = NodeId::new(FIRST_ALIAS + 99);
        let result = ann.transact(|tx| tx.set_attribute(ROOT, "who", Reference::here(unknown)));
        assert!(result.is_err());

        let stored = ann.to_document();
        assert_eq!(stored.nodes.find_source(PEOPLE), Some(1));
        let expected = Reference::to(1, NodeId::new(7), "Walter");
        assert_eq!(reference(&stored.nodes, NodeId::new(1)), Some(expected));
        let expected = Reference::here(NodeId::new(2));
        assert_eq!(reference(&stored.nodes, ROOT), Some(expected));
    }

    /// The server confirms the ids in a reference, or rejects what they stand for, after it was made
    #[test]
    fn after_the_server_has_answered() {
        let start = || {
            Replica::resume(
                Uuid::from_u128(1),
                Document::default(),
                Unconfirmed::default(),
            )
        };
        let make = |tx: &mut Transaction| {
            let source = tx.add_source(PEOPLE, "People", "people.binc")?;
            tx.set_attribute(ROOT, "who", Reference::to(source, NodeId::new(7), ""))?;
            let person = tx.add_node("", ROOT)?;
            let task = tx.add_node("task", ROOT)?;
            tx.set_attribute(task, "who", Reference::here(person))
        };
        let mut replica = start();
        replica.transact(make).unwrap();
        // Undo removes what `make` has added, and these references as well
        let change = |tx: &mut Transaction| {
            let source = tx.nodes().find_source(PEOPLE).unwrap();
            let task = tx.nodes().find_roots()[1];
            tx.set_attribute(task, "who", Reference::to(source, NodeId::new(8), ""))
        };
        replica.transact(change).unwrap();
        let mut bytes = vec![];
        let journal = replica.to_document().journal;
        journal
            .write_operations(0..journal.len(), &mut bytes)
            .unwrap();
        replica.receive(&bytes).unwrap();
        replica.update_view();
        assert_eq!(replica.drafts().len(), 0);
        let task = NodeId::new(2);
        let now = reference(replica.nodes(), task).unwrap();
        assert_eq!(now, Reference::to(1, NodeId::new(8), ""));
        replica.undo();
        let now = reference(replica.nodes(), task).unwrap();
        assert_eq!(now, Reference::here(NodeId::new(1)));
        replica.undo();
        assert_eq!(reference(replica.nodes(), ROOT), None);

        // The first draft adds the source, but is rejected
        let mut replica = start();
        replica.transact(make).unwrap();
        replica
            .transact(|tx| {
                let source = tx.nodes().find_source(PEOPLE).unwrap();
                tx.set_attribute(ROOT, "other", Reference::to(source, NodeId::new(9), ""))
            })
            .unwrap();
        replica.reject_first();
        replica.update_view();
        assert!(replica.nodes().find_source(PEOPLE).is_some());
        assert_eq!(replica.nodes().root().attributes.len(), 1);
        assert_eq!(reference(replica.nodes(), ROOT), None);
    }

    #[test]
    fn undo_and_compaction() {
        let mut doc = Document::default();
        doc.transact(|tx| tx.add_node("", ROOT)).unwrap();
        doc.mark_synced();
        let node = NodeId::new(1);
        doc.transact(|tx| {
            let source = tx.add_source(PEOPLE, "People", "people.binc")?;
            tx.set_attribute(node, "who", Reference::to(source, NodeId::new(7), ""))
        })
        .unwrap();
        doc.transact(|tx| tx.set_source(1, "People", "all.binc"))
            .unwrap();
        doc.undo();
        assert_eq!(doc.nodes.source(1).unwrap().address, "people.binc");
        doc.undo();
        // Others may use the source already
        assert_eq!(reference(&doc.nodes, node), None);
        assert!(doc.nodes.source(1).is_some());
        doc.redo();
        assert!(reference(&doc.nodes, node).is_some());

        let new = doc.compact(doc.revision()).unwrap().unwrap();
        assert_eq!(reference(&new.nodes, node), reference(&doc.nodes, node));
        assert_eq!(new.nodes.source(1), doc.nodes.source(1));
    }
}
