//! Id aliases (SP5): high numbers that a client uses for new things until the server has given them an id.

use crate::attributes::AttributeValue;
use crate::document::Document;
use crate::error::{Error, InvalidOperation};
use crate::journal::Journal;
use crate::moved::Moved;
use crate::name_dictionary::NameDictionary;
use crate::node_id::NodeId;
use crate::node_store::{Backup, FIRST_ALIAS, NodeStore};
use crate::operation::{Operation, TransactionInfo};
use crate::place::{Place, has_place, set_index};
use crate::source::Reference;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use uuid::Uuid;

/// Each kind of id is counted on its own
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IdKind {
    Node,
    Type,
    Attribute,
    Tag,
    /// SP14
    Comment,
    /// SP17
    Source,
}

impl IdKind {
    pub(crate) const COUNT: usize = 6;

    /// The first id for something new. Node 0 is the root, type 0 is the undefined type, comment 0 is none, and
    /// source 0 is the document itself.
    fn first(self) -> usize {
        match self {
            IdKind::Node | IdKind::Type | IdKind::Comment | IdKind::Source => 1,
            IdKind::Attribute | IdKind::Tag => 0,
        }
    }
}

/// The real ids of aliases
#[derive(Debug, Clone, Default)]
pub struct AliasMap {
    ids: [BTreeMap<usize, usize>; IdKind::COUNT],
}

impl AliasMap {
    /// The real id of an alias, or the id itself if there is none
    pub fn resolve(&self, kind: IdKind, id: usize) -> usize {
        self.ids[kind as usize].get(&id).copied().unwrap_or(id)
    }

    pub(crate) fn insert(&mut self, kind: IdKind, alias: usize, id: usize) {
        self.ids[kind as usize].insert(alias, id);
    }

    pub(crate) fn remove(&mut self, kind: IdKind, alias: usize) {
        self.ids[kind as usize].remove(&alias);
    }

    pub(crate) fn resolve_place(&self, place: Place) -> Place {
        match place {
            Place::After(id) => Place::After(NodeId::new(self.resolve(IdKind::Node, id.index()))),
            place => place,
        }
    }

    pub(crate) fn resolve_all(&self, operation: &mut Operation) {
        operation.for_each_id(|kind, _, id| *id = self.resolve(kind, *id));
    }

    /// Learn the real ids, by comparing operations with aliases to what the server made of them
    pub(crate) fn learn(&mut self, ours: &[Operation], stored: &[Operation]) {
        // The server may have made several operations of one that changes a text, so only compare what is new
        let ids = |operation: &Operation| {
            let mut ids = vec![];
            operation.clone().for_each_id(|kind, is_new, id| {
                if is_new {
                    ids.push((kind, *id));
                }
            });
            ids
        };
        let (ours, stored) = (ours.iter().flat_map(ids), stored.iter().flat_map(ids));
        for ((kind, alias), (_, id)) in ours.zip(stored) {
            if alias >= FIRST_ALIAS {
                self.insert(kind, alias, id);
            }
        }
    }

    /// Replace the aliases in an operation. One that is defined by the operation gets an id: the one that
    /// already has that name or document, or the next free one.
    fn assign(
        &mut self,
        operation: &mut Operation,
        nodes: &NodeStore,
    ) -> Result<(), InvalidOperation> {
        let existing = defined(operation).and_then(|(kind, _, key)| nodes.find_id(kind, key));
        let mut result = Ok(());
        operation.for_each_id(|kind, is_new, id| {
            let resolved = self.resolve(kind, *id);
            if resolved < FIRST_ALIAS {
                let is_counted = matches!(kind, IdKind::Node | IdKind::Comment);
                if is_counted && is_new && resolved >= nodes.next_id(kind) {
                    // It would leave a gap
                    result = Err(InvalidOperation::IdOutOfRange(resolved));
                }
                *id = resolved;
            } else if is_new {
                let new = existing.unwrap_or(nodes.next_id(kind));
                self.insert(kind, *id, new);
                *id = new;
            } else {
                result = Err(InvalidOperation::IdOutOfRange(*id));
            }
        });
        result
    }
}

/// What tells that two people have defined the same thing, which then gets one id
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key<'a> {
    Name(&'a str),
    Document(Uuid),
}

/// The kind, id and key, if the operation defines something that only exists once: a name or a source
pub(crate) fn defined(operation: &Operation) -> Option<(IdKind, usize, Key<'_>)> {
    match operation {
        Operation::SetSource { id, source } => {
            Some((IdKind::Source, *id, Key::Document(source.document)))
        }
        _ => defined_name(operation).map(|(kind, id, name)| (kind, id, Key::Name(name))),
    }
}

/// The kind, id and name, if the operation defines a name
pub(crate) fn defined_name(operation: &Operation) -> Option<(IdKind, usize, &str)> {
    match operation {
        Operation::DefineTypeName { id, name } => Some((IdKind::Type, *id, name)),
        Operation::DefineAttributeName { id, name } => Some((IdKind::Attribute, *id, name)),
        Operation::DefineTagName { id, name } => Some((IdKind::Tag, *id, name)),
        _ => None,
    }
}

/// The references in a new value
fn for_each_reference(operation: &Operation, mut f: impl FnMut(&Reference)) {
    match operation {
        Operation::SetAttribute {
            value: AttributeValue::Reference(reference),
            ..
        }
        | Operation::FormatText {
            value: Some(AttributeValue::Reference(reference)),
            ..
        } => f(reference),
        Operation::SetAttribute {
            value: AttributeValue::Text(text),
            ..
        } => {
            for (_, formats) in text.chunks() {
                for (_, value) in formats.iter() {
                    if let AttributeValue::Reference(reference) = value {
                        f(reference);
                    }
                }
            }
        }
        _ => {}
    }
}

impl NodeStore {
    pub(crate) fn names(&self, kind: IdKind) -> Option<&NameDictionary> {
        match kind {
            IdKind::Node | IdKind::Comment | IdKind::Source => None,
            IdKind::Type => Some(&self.type_names),
            IdKind::Attribute => Some(&self.attribute_names),
            IdKind::Tag => Some(&self.tag_names),
        }
    }

    /// Whether every alias stands for something. The server rejects an operation with one that doesn't, which
    /// can happen when it has rejected the definition.
    pub(crate) fn check_aliases(&self, operation: &Operation) -> Result<(), InvalidOperation> {
        let mut result = Ok(());
        operation.clone().for_each_id(|kind, is_new, id| {
            // Whether a node or a comment exists is checked when the operation is applied
            let is_name = !matches!(kind, IdKind::Node | IdKind::Comment);
            if *id >= FIRST_ALIAS && !is_new && is_name && !self.is_defined(kind, *id) {
                result = Err(InvalidOperation::IdOutOfRange(*id));
            }
        });
        // A reference is also valid if the node is gone, but the server has to know which one it was
        let removed = self.aliases.as_ref().map(|aliases| &aliases.removed);
        for_each_reference(operation, |reference| {
            let node = reference.node;
            if reference.source.is_none()
                && node.index() >= FIRST_ALIAS
                && !self.exists(node)
                && removed.is_some_and(|removed| !removed.contains(&node))
            {
                result = Err(InvalidOperation::IdOutOfRange(node.index()));
            }
        });
        result
    }

    /// Whether there is a name or a source with this id
    pub(crate) fn is_defined(&self, kind: IdKind, id: usize) -> bool {
        match (kind, self.names(kind)) {
            (IdKind::Source, _) => self.sources.contains_key(&id),
            (_, Some(names)) => names.get(id).is_some(),
            (_, None) => false,
        }
    }

    /// The id of a name or a source
    pub(crate) fn find_id(&self, kind: IdKind, key: Key) -> Option<usize> {
        match key {
            Key::Name(name) => self.names(kind)?.get_index(name),
            Key::Document(document) => self.find_source(document),
        }
    }

    /// The id for something new, which is an alias in a `Replica`
    pub(crate) fn next_id(&self, kind: IdKind) -> usize {
        match (&self.aliases, self.names(kind)) {
            (Some(aliases), _) => aliases.next[kind as usize],
            (None, Some(names)) => names.next_id(kind.first()),
            (None, None) => match kind {
                IdKind::Comment => self.comments.next_id,
                IdKind::Source => self
                    .sources
                    .last_key_value()
                    .map_or(kind.first(), |(id, _)| id + 1),
                _ => self.next_node_id,
            },
        }
    }
}

/// What a server knows about the transactions that a client sends
#[derive(Debug, Clone, Copy, Default)]
pub struct Origin<'a> {
    /// Replaces the author of transactions, and of new comments
    pub author: Option<&'a str>,
    /// The time now, in milliseconds since 1970, for transactions that don't have one
    pub time: u64,
}

/// Encode an operation of a journal that may have been changed. Keeps the original bytes if possible.
fn encode_as(
    operation: &Operation,
    journal: &Journal,
    index: usize,
) -> Result<Vec<u8>, InvalidOperation> {
    let encoded = journal.encoded(index);
    if operation.encode() == journal.operations()[index].encode() {
        return Ok(encoded.to_vec());
    }
    let encoded = operation.encode_like(&encoded);
    encoded.map_err(|e| InvalidOperation::Malformed(e.to_string()))
}

impl Document {
    /// Add a transaction or a snapshot from a client, as a server does: replace the aliases, correct the indexes, and
    /// check the result. If it is invalid, nothing changes.
    ///
    /// `aliases` has those from earlier in the same submission, and `places` one place for each node that is
    /// added or moved, as far as they are known. `moved` has the arrays
    /// that others have changed since the client got its last revision.
    pub fn accept(
        &mut self,
        journal: &Journal,
        transaction: Range<usize>,
        origin: Origin,
        aliases: &mut AliasMap,
        places: &mut impl Iterator<Item = Place>,
        moved: &mut Moved,
    ) -> Result<(), Error> {
        let mut new_aliases = aliases.clone();
        let mut bytes = vec![];
        let mut backup = Backup::default();
        // Written last, because the number of operations can change
        let mut header = None;
        let mut count = 0;
        let result = transaction.clone().try_for_each(|index| {
            let original = &journal.operations()[index];
            if matches!(original, Operation::Checkpoint { .. }) {
                return Err(InvalidOperation::NotAnEdit);
            }
            let mut operation = original.clone();
            if let Operation::Transaction { info, .. } | Operation::Snapshot { info } =
                &mut operation
            {
                if let Some(author) = origin.author {
                    info.author = author.to_string();
                }
                if info.time == 0 {
                    info.time = origin.time;
                }
            }
            if let Operation::AddComment { author: writer, .. } = &mut operation
                && let Some(author) = origin.author
            {
                *writer = author.to_string();
            }
            new_aliases.assign(&mut operation, &self.nodes)?;
            let place = has_place(&operation).then(|| places.next()).flatten();
            let rest = &journal.operations()[index..transaction.end];
            let place = place.map(|p| moved.place(p, rest, &new_aliases));
            let place = place.map(|p| new_aliases.resolve_place(p));
            set_index(&mut operation, place, &self.nodes);
            if !moved.check(&operation, 0) {
                return Err(InvalidOperation::OldPosition);
            }
            if matches!(operation, Operation::Transaction { .. }) {
                header = Some((operation, index));
                return Ok(());
            }
            let operations = moved.correct(operation)?;
            let last = operations.len();
            for (i, operation) in operations.into_iter().enumerate() {
                bytes.extend(encode_as(&operation, journal, index)?);
                count += 1;
                // The last operation changes nothing if it fails
                if index + 1 < transaction.end || i + 1 < last {
                    self.nodes.back_up(&operation, &mut backup);
                }
                operation.apply(&mut self.nodes)?;
            }
            Ok(())
        });
        let result = result.and_then(|()| {
            if let Some((Operation::Transaction { info, .. }, index)) = header {
                let header = encode_as(&Operation::Transaction { count, info }, journal, index)?;
                bytes.splice(0..0, header);
            } else if count > 1 {
                let info = TransactionInfo::default();
                bytes.splice(0..0, Operation::Transaction { count, info }.encode());
            }
            Ok(())
        });
        if let Err(reason) = result {
            // The journal may be long, so don't replay it
            self.nodes.restore(backup);
            return Err(reason.into());
        }
        let accepted = Journal::parse_operations(&bytes).expect("the operations were just encoded");
        self.journal.append(accepted);
        *aliases = new_aliases;
        Ok(())
    }
}

/// The state of a `NodeStore` that uses aliases
#[derive(Debug, Clone)]
pub(crate) struct Aliases {
    pub map: AliasMap,
    /// The next alias of each kind
    pub next: [usize; IdKind::COUNT],
    /// The nodes with an alias that were removed again. The server still knows these aliases.
    pub removed: BTreeSet<NodeId>,
}

impl Default for Aliases {
    fn default() -> Self {
        Aliases {
            map: AliasMap::default(),
            next: [FIRST_ALIAS; IdKind::COUNT],
            removed: BTreeSet::new(),
        }
    }
}

impl NodeStore {
    /// The id that an alias stands for, or the id itself. The same node can have both, so use this before
    /// comparing ids.
    pub fn resolve(&self, id: NodeId) -> NodeId {
        NodeId::new(self.resolve_id(IdKind::Node, id.index()))
    }

    /// Like `resolve`, for the id of an attribute
    pub fn resolve_attribute(&self, id: usize) -> usize {
        self.resolve_id(IdKind::Attribute, id)
    }

    pub(crate) fn resolve_id(&self, kind: IdKind, id: usize) -> usize {
        match &self.aliases {
            Some(aliases) => aliases.map.resolve(kind, id),
            None => id,
        }
    }

    pub(crate) fn resolve_operation(&self, operation: &mut Operation) {
        if let Some(aliases) = &self.aliases {
            aliases.map.resolve_all(operation);
        }
    }
}
