//! Id aliases (SP5): high numbers that a client uses for new things until the server has given them an id.

use crate::document::Document;
use crate::error::{Error, InvalidOperation};
use crate::journal::Journal;
use crate::moved::Moved;
use crate::name_dictionary::NameDictionary;
use crate::node_id::NodeId;
use crate::node_store::{Backup, FIRST_ALIAS, NodeStore};
use crate::operation::Operation;
use crate::place::{Place, has_place, set_index};
use std::collections::BTreeMap;
use std::ops::Range;

/// Each kind of id is counted on its own
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IdKind {
    Node,
    Type,
    Attribute,
    Tag,
    /// SP14
    Comment,
}

impl IdKind {
    pub(crate) const COUNT: usize = 5;

    /// The first id for something new. Node 0 is the root, type 0 is the undefined type, and comment 0 is none.
    fn first(self) -> usize {
        match self {
            IdKind::Node | IdKind::Type | IdKind::Comment => 1,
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
        let ids = |operation: &Operation| {
            let mut ids = vec![];
            operation.clone().for_each_id(|k, _, id| ids.push((k, *id)));
            ids
        };
        for (ours, stored) in ours.iter().zip(stored) {
            for ((kind, alias), (_, id)) in ids(ours).into_iter().zip(ids(stored)) {
                if alias >= FIRST_ALIAS {
                    self.insert(kind, alias, id);
                }
            }
        }
    }

    /// Replace the aliases in an operation. One that is defined by the operation gets an id: the one that
    /// already has that name, or the next free one.
    fn assign(
        &mut self,
        operation: &mut Operation,
        nodes: &NodeStore,
    ) -> Result<(), InvalidOperation> {
        let name = defined_name(operation).map(|(_, _, name)| name.to_string());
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
                let existing = name.as_ref().and_then(|n| nodes.names(kind)?.get_index(n));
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

/// The kind, id and name, if the operation defines a name
pub(crate) fn defined_name(operation: &Operation) -> Option<(IdKind, usize, &str)> {
    match operation {
        Operation::DefineTypeName { id, name } => Some((IdKind::Type, *id, name)),
        Operation::DefineAttributeName { id, name } => Some((IdKind::Attribute, *id, name)),
        Operation::DefineTagName { id, name } => Some((IdKind::Tag, *id, name)),
        _ => None,
    }
}

impl NodeStore {
    pub(crate) fn names(&self, kind: IdKind) -> Option<&NameDictionary> {
        match kind {
            IdKind::Node | IdKind::Comment => None,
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
            if *id >= FIRST_ALIAS && !is_new && is_name && !self.has_name(kind, *id) {
                result = Err(InvalidOperation::IdOutOfRange(*id));
            }
        });
        result
    }

    pub(crate) fn has_name(&self, kind: IdKind, id: usize) -> bool {
        self.names(kind)
            .is_some_and(|names| names.get(id).is_some())
    }

    /// The id for something new, which is an alias in a `Replica`
    pub(crate) fn next_id(&self, kind: IdKind) -> usize {
        match (&self.aliases, self.names(kind)) {
            (Some(aliases), _) => aliases.next[kind as usize],
            (None, Some(names)) => names.next_id(kind.first()),
            (None, None) if kind == IdKind::Comment => self.comments.next_id,
            (None, None) => self.next_node_id,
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
            let place = place.map(|p| new_aliases.resolve_place(p));
            set_index(&mut operation, place, &self.nodes);
            if !moved.check(&operation, 0) {
                return Err(InvalidOperation::OldPosition);
            }
            // Keep the original bytes if possible
            let encoded = journal.encoded(index);
            if operation.encode() == original.encode() {
                bytes.extend(encoded);
            } else {
                let encoded = operation.encode_like(&encoded);
                let malformed = |e: std::io::Error| InvalidOperation::Malformed(e.to_string());
                bytes.extend(encoded.map_err(malformed)?);
            }
            // The last operation changes nothing if it fails
            if index + 1 < transaction.end {
                self.nodes.back_up(&operation, &mut backup);
            }
            operation.apply(&mut self.nodes)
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
}

impl Default for Aliases {
    fn default() -> Self {
        Aliases {
            map: AliasMap::default(),
            next: [FIRST_ALIAS; IdKind::COUNT],
        }
    }
}

impl NodeStore {
    /// The id that an alias stands for, or the id itself. The same node can have both, so use this before
    /// comparing ids.
    pub fn resolve(&self, id: NodeId) -> NodeId {
        NodeId::new(self.resolve_id(IdKind::Node, id.index()))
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
