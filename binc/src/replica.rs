//! A copy of a document that is on a server, together with the changes that the server doesn't have yet.

use crate::alias::{AliasMap, Aliases, IdKind, Origin, defined, defined_name};
use crate::document::Document;
use crate::error::Error;
use crate::hash::{RunningHash, is_checkpoint};
use crate::journal::{Hash, Journal};
use crate::moved::Moved;
use crate::node_id::NodeId;
use crate::node_store::{Backup, FIRST_ALIAS, NodeStore};
use crate::operation::{Operation, OperationIds, TransactionInfo};
use crate::place::{Place, has_place, set_index};
use crate::reverse::{
    Difference, Step, StepList, forget_positions, instead_of, merge, shift_steps,
};
use crate::shift::{
    Movable, OLD_TEXT, Shift, Shifts, after_own, cross, cross_transaction, inverse_shifts,
};
use crate::text::{Selection, TextId};
use crate::transaction::Transaction;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use uuid::Uuid;

/// A transaction or a snapshot that the server has not confirmed yet
#[derive(Debug, Clone)]
pub struct Draft {
    /// Always has an id, by which the client recognises the transaction when it comes back
    pub info: TransactionInfo,
    /// The edits, with aliases for new things
    pub operations: Vec<Operation>,
    /// Where the nodes go that are added or moved, in order
    pub places: Vec<Place>,
    /// The revision up to which it is certain that the positions in arrays are right. `None` if the transaction
    /// was given up, because they are not. It is not shown any more, and is rejected when it is its turn.
    pub known: Option<usize>,
    /// Whether this is a snapshot (SP13), which has no operations
    pub is_snapshot: bool,
}

impl Draft {
    /// Whether this relies on positions that others may have changed
    fn has_positions(&self) -> bool {
        has_positions(&self.operations)
    }

    /// Whether elements of an array or characters of a text have other positions afterwards
    fn moves_elements(&self) -> bool {
        let mut moved = Moved::default();
        self.operations.iter().for_each(|o| moved.note_all(o, 0));
        !moved.is_empty()
    }

    /// The arrays in which elements would have moved, if this is not going to happen. With `texts`, also the texts, whose
    /// positions can be corrected otherwise. Later drafts may have the id
    /// of an attribute with the same name instead of the alias, which only the view knows if an earlier draft
    /// has defined it.
    fn note(&self, moved: &mut Moved, nodes: &NodeStore, aliases: &AliasMap, view: &NodeStore) {
        self.note_with(moved, nodes, aliases, view, Moved::note);
    }

    fn note_with(
        &self,
        moved: &mut Moved,
        nodes: &NodeStore,
        aliases: &AliasMap,
        view: &NodeStore,
        note: impl Fn(&mut Moved, &Operation, usize),
    ) {
        let mut names = AliasMap::default();
        for operation in &self.operations {
            let mut operation = operation.clone();
            aliases.resolve_all(&mut operation);
            note(moved, &operation, usize::MAX);
            for aliases in [view, nodes].iter().filter_map(|n| n.aliases.as_ref()) {
                let mut operation = operation.clone();
                aliases.map.resolve_all(&mut operation);
                note(moved, &operation, usize::MAX);
            }
            if let Some((kind, id, name)) = defined_name(&operation)
                && let Some(existing) = nodes.names(kind).and_then(|n| n.get_index(name))
            {
                names.insert(kind, id, existing);
            }
            names.resolve_all(&mut operation);
            note(moved, &operation, usize::MAX);
        }
    }

    /// Check the positions after others have changed arrays. If one is wrong now, the whole transaction is given
    /// up, and those after it can't rely on what it would have done.
    fn update_known(
        &mut self,
        moved: &mut Moved,
        revision: usize,
        nodes: &NodeStore,
        aliases: &AliasMap,
        view: &NodeStore,
    ) {
        if self.known.is_none() {
            // Those after it have been checked already, or were made without it
            return;
        }
        if moved.is_empty() {
            self.known = self.known.map(|known| known.max(revision));
            return;
        }
        let mut now = moved.clone();
        let is_right = self.known.is_some_and(|known| {
            self.operations.iter().all(|operation| {
                let mut operation = operation.clone();
                aliases.resolve_all(&mut operation);
                now.check(&operation, known)
            })
        });
        if is_right {
            *moved = now;
            self.known = self.known.map(|known| known.max(revision));
        } else {
            self.known = None;
            self.note(moved, nodes, aliases, view);
        }
    }

    fn is(&self, id: Option<Uuid>) -> bool {
        id.is_some() && self.info.id == id
    }

    /// Whether the server is too old for this: an operation that it doesn't know has an alias, which it would not
    /// replace, or this is a snapshot and it doesn't know those
    pub fn is_too_new(&self, is_known: impl Fn(u64) -> bool) -> bool {
        if self.is_snapshot {
            return !is_known(OperationIds::SNAPSHOT);
        }
        let has_alias = |operation: &Operation| {
            let mut found = false;
            let mut operation = operation.clone();
            operation.for_each_id(|_, _, id| found |= *id >= FIRST_ALIAS);
            found
        };
        let mut operations = self.operations.iter();
        operations.any(|o| !is_known(o.operation_id()) && has_alias(o))
    }

    /// The opposite of `encode`. The transaction must have an id.
    pub fn decode(
        transaction: &[u8],
        places: Vec<Place>,
        known: Option<usize>,
    ) -> Result<Draft, Error> {
        let journal = Journal::parse_operations(transaction)?;
        let is_one = journal.transactions().count() == 1;
        match journal.operations().split_first() {
            Some((
                first @ (Operation::Transaction { info, .. } | Operation::Snapshot { info }),
                operations,
            )) if is_one && info.id.is_some() => Ok(Draft {
                info: info.clone(),
                operations: operations.to_vec(),
                places,
                known,
                is_snapshot: matches!(first, Operation::Snapshot { .. }),
            }),
            _ => Err(std::io::Error::other("not a transaction with an id").into()),
        }
    }

    /// As it is sent to the server, together with the places
    pub fn encode(&self) -> Vec<u8> {
        let info = self.info.clone();
        let count = self.operations.len();
        let header = match self.is_snapshot {
            true => Operation::Snapshot { info },
            false => Operation::Transaction { count, info },
        };
        let operations = std::iter::once(&header).chain(&self.operations);
        operations.flat_map(Operation::encode).collect()
    }
}

/// The last thing that a client knew of a document. With this it finds out what is new after it had to receive the
/// document again from the start, even if the server has removed old history (SP11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPoint {
    pub revision: usize,
    pub hash: Hash,
    /// The transaction or snapshot at the end, if it has an id
    pub last: Option<Uuid>,
    /// The id of the document
    pub document: Option<Uuid>,
}

impl KnownPoint {
    /// The revision of this in a journal, which may start at another point
    fn find(&self, journal: &Journal) -> Option<usize> {
        let is_same = self.revision <= journal.len()
            && journal.is_boundary(self.revision)
            && journal.hash_at(self.revision) == self.hash;
        if is_same {
            return Some(self.revision);
        }
        let last = self.last?;
        let has_id = |range: &Range<usize>| transaction_id(journal, range.start) == Some(last);
        journal.transactions().find(has_id).map(|range| range.end)
    }
}

fn transaction_id(journal: &Journal, start: usize) -> Option<Uuid> {
    match &journal.operations()[start] {
        Operation::Transaction { info, .. } | Operation::Snapshot { info } => info.id,
        _ => None,
    }
}

/// What the server has not confirmed. Store this next to the confirmed document, to continue later.
#[derive(Debug, Clone, Default)]
pub struct Unconfirmed {
    pub drafts: Vec<Draft>,
    /// How many of them, from the first, may have been sent
    pub sent: usize,
    /// See `Replica::unclear`
    pub unclear: usize,
    /// `None` if it was not stored
    pub known: Option<KnownPoint>,
}

impl From<Vec<Draft>> for Unconfirmed {
    /// If nothing else is known about them
    fn from(drafts: Vec<Draft>) -> Unconfirmed {
        Unconfirmed {
            sent: drafts.len(),
            unclear: 0,
            known: None,
            drafts,
        }
    }
}

/// How to undo or redo a transaction
struct Reversal {
    /// The transactions that this reverses. There are several if a word was typed while it was being sent.
    drafts: Vec<Uuid>,
    /// `None` if that isn't possible
    steps: Option<Vec<Step>>,
}

impl StepList for Reversal {
    fn steps(&mut self) -> Option<&mut Vec<Step>> {
        self.steps.as_mut()
    }
}

/// A change of positions in texts that the view doesn't have yet
struct Pending {
    shifts: Shifts,
    /// The draft that was given up, if that is the reason
    given_up: Option<Uuid>,
}

/// Why the drafts after some point have other positions
#[derive(Debug, Clone, Copy)]
enum Cause {
    /// Somebody else has changed texts
    Others,
    /// A draft that was hidden, see `Replica::hidden`
    Joined(Uuid),
    /// A draft that is not going to happen
    GivenUp(Option<Uuid>),
    /// The server has accepted one that was given up here
    Accepted(Uuid),
}

/// `Draft::known` for something that the document doesn't have yet
const LATER: usize = usize::MAX - 1;

/// The confirmed document, a queue of drafts, and the result of both.
///
/// Edits are visible at once. The server decides the order of all changes, so the drafts are applied again
/// on top of whatever it sends. One that doesn't fit any more is left out of the view, but stays in the
/// queue: only the server decides whether it is rejected.
pub struct Replica {
    confirmed: Document,
    hash: RunningHash,
    /// The view: the confirmed nodes with the drafts applied
    nodes: Arc<NodeStore>,
    drafts: VecDeque<Draft>,
    /// Whether operations have been received that are not in the view yet
    is_stale: bool,
    /// The revision that is in the view
    view_revision: usize,
    /// The arrays that others have changed in operations that are not in the view yet
    moved: Moved,
    /// The number of drafts that may have been sent, so they can't be changed any more
    sent: usize,
    /// The number of those of which nobody can tell whether the server has them, see `unclear`
    unclear: usize,
    /// While the document is received again from the start: what was known before, or `None` if that was lost. Until
    /// everything is here, `Draft::known` is 0 for what was right then.
    again: Option<Option<KnownPoint>>,
    /// Whether the next edit may be merged into the last draft
    can_merge: bool,
    /// The real ids of confirmed aliases
    aliases: AliasMap,
    session: Uuid,
    counter: u64,
    undo: Vec<Reversal>,
    redo: Vec<Reversal>,
    /// What has moved positions in texts since the view was updated. These come after all drafts.
    pending: Vec<Pending>,
    /// What the user has selected in a text, as in the view
    selection: Option<Selection>,
    /// What was known when the drafts were stored that `resume` continues with, while the document is older than that. `None`
    /// if it doesn't matter, because none of them has positions.
    ahead: Option<Ahead>,
    /// The drafts that the view doesn't have yet, because the document is older than they are. What the user has done since
    /// `resume` was made without them, until everything is here that they know, see `join_hidden`.
    hidden: BTreeSet<Uuid>,
    /// Drafts that were hidden, each with one that was made without it, and that can't be taken apart again. For example, both
    /// have removed the same letters. If the first one is not going to happen, the other one can't either.
    entangled: BTreeSet<(Uuid, Uuid)>,
    /// Drafts that were given up, each with one that was sent together with it and inserts something right behind its text. If the
    /// server accepts the first one after all, it knows that order.
    behind: BTreeSet<(Uuid, Uuid)>,
    /// Texts that a draft in the view has replaced, as they were before that. Only while something is received, see
    /// `forget_old_texts`.
    old_texts: BTreeSet<TextId>,
    /// The last edit, if it was typing or removing letters, so that a word can be undone at once
    typing: Option<Operation>,
}

impl Replica {
    /// An empty copy. The session has to be unique, because the ids of transactions are made from it.
    pub fn new(session: Uuid) -> Replica {
        let confirmed = Document::default();
        let mut replica = Replica {
            hash: RunningHash::new(),
            nodes: Arc::default(),
            confirmed,
            drafts: VecDeque::new(),
            is_stale: false,
            view_revision: 0,
            moved: Moved::default(),
            sent: 0,
            unclear: 0,
            again: None,
            can_merge: false,
            aliases: AliasMap::default(),
            session,
            counter: 0,
            undo: vec![],
            redo: vec![],
            ahead: None,
            hidden: BTreeSet::new(),
            entangled: BTreeSet::new(),
            behind: BTreeSet::new(),
            old_texts: BTreeSet::new(),
            pending: vec![],
            selection: None,
            typing: None,
        };
        Arc::make_mut(&mut replica.nodes).aliases = Some(Aliases::default());
        replica
    }

    /// Continue with what was stored. The session has to be a new one, or transactions would get the same ids as earlier
    /// ones. The document can be older than the rest, or empty if it was lost.
    pub fn resume(session: Uuid, confirmed: Document, unconfirmed: Unconfirmed) -> Replica {
        let Unconfirmed {
            mut drafts,
            sent,
            unclear,
            known,
        } = unconfirmed;
        let mut replica = Replica::new(session);
        replica.hash = confirmed.journal.running_hash(confirmed.journal.len());
        replica.confirmed = confirmed;
        let mut aliases = Aliases::default();
        for operation in drafts.iter().flat_map(|d| &d.operations) {
            operation.clone().for_each_id(|kind, _, id| {
                if *id >= FIRST_ALIAS {
                    let next = &mut aliases.next[kind as usize];
                    *next = (*id + 1).max(*next);
                }
            });
        }
        Arc::make_mut(&mut replica.nodes).aliases = Some(aliases);
        replica.sent = sent.min(drafts.len());
        replica.unclear = unclear.min(replica.sent);
        let is_lost = replica.revision() == 0 && !drafts.is_empty();
        if is_lost {
            // There is nothing to show, and the drafts can't be compared before everything is here
            drafts.iter_mut().for_each(forget_revision);
            replica.again = Some(known);
            replica.is_stale = true;
        } else if let Some(known) = known {
            let journal = &replica.confirmed.journal;
            let is_other =
                known.revision <= journal.len() && known.find(journal) != Some(known.revision);
            let revision = match is_other {
                // The document is from before the history was changed, so the revisions can't be compared
                true => LATER,
                false => known.revision,
            };
            for draft in &mut drafts {
                draft.known = match draft.known {
                    // They were made after an earlier `resume` that was like this one, in an older document
                    Some(older @ 1..) if older < known.revision => match is_other {
                        true => (!draft.has_positions()).then_some(LATER),
                        false => Some(older),
                    },
                    // It is 0 if they were stored while the document was received again
                    draft_known => draft_known.map(|known| known.max(revision)),
                }
            }
            let is_relevant = |d: &Draft| d.known.is_some() && d.has_positions();
            if revision > journal.len() && drafts.iter().any(is_relevant) {
                replica.ahead = Some(Ahead { known, is_other });
            }
        }
        replica.drafts = drafts.into();
        if !is_lost {
            replica.update_view();
        }
        replica
    }

    /// What has to be stored next to the confirmed document
    pub fn unconfirmed(&self) -> Unconfirmed {
        Unconfirmed {
            drafts: self.drafts.iter().cloned().collect(),
            sent: self.sent,
            unclear: self.unclear,
            known: match &self.again {
                Some(known) => known.clone(),
                None => Some(self.known_point()),
            },
        }
    }

    /// Give up the drafts that are unclear
    pub fn discard_unclear(&mut self) {
        while self.unclear > 0 {
            self.reject_first();
        }
        // Otherwise the view would show a document that is only partly here
        if !self.is_stale {
            self.update_view();
        }
    }

    fn known_point(&self) -> KnownPoint {
        if let Some(ahead) = &self.ahead {
            return ahead.known.clone();
        }
        let journal = &self.confirmed.journal;
        let mut end = journal.len();
        while end > 0 && is_checkpoint(&journal.operations()[end - 1]) {
            end -= 1;
        }
        let last = (end > 0).then(|| journal.previous_boundary(end));
        KnownPoint {
            revision: self.revision(),
            hash: self.hash(),
            last: last.and_then(|start| transaction_id(journal, start)),
            document: self.confirmed.id(),
        }
    }

    /// Whether the document is received again from the start, so that there is only a part of it. The drafts must not be
    /// stored next to that, because it may already have some of them.
    pub fn is_received_again(&self) -> bool {
        self.again.is_some()
    }

    /// Whether anything of the document has ever been here. Every document on a server has at least an id. While it is
    /// received again, the user can go on with what was here before.
    pub fn is_received(&self) -> bool {
        match self.again {
            Some(_) => self.nodes.attribute_names.iter().next().is_some(),
            None => self.revision() > 0,
        }
    }

    /// The id of the document, also while it is received again
    pub fn document_id(&self) -> Option<Uuid> {
        match &self.again {
            Some(Some(known)) => known.document,
            _ => self.confirmed.id(),
        }
    }

    /// The number of drafts, from the first, that were sent without an answer, and of which nobody can tell whether the
    /// server has them. This happens if it has removed the history since then (SP11). The user has to decide whether
    /// they are sent again, see `send_again`, or not, see `discard_unclear`.
    pub fn unclear(&self) -> usize {
        self.unclear
    }

    /// Send the drafts again that are unclear. If the server has them, they are in the document twice. They get new ids,
    /// because an id must tell which transaction it is, also to clients that look for the last one that they know.
    pub fn send_again(&mut self) {
        if self.unclear == 0 {
            // Others may have been sent since
            return;
        }
        for i in 0..self.unclear {
            let new = self.next_transaction_id();
            let old = self.drafts[i].info.id.replace(new);
            if old.is_some_and(|old| self.hidden.remove(&old)) {
                self.hidden.insert(new);
            }
            let entangled = std::mem::take(&mut self.entangled).into_iter();
            let renamed = |id: Uuid| if Some(id) == old { new } else { id };
            self.entangled = entangled.map(|(a, b)| (renamed(a), renamed(b))).collect();
            for id in self.undo.iter_mut().flat_map(|entry| &mut entry.drafts) {
                if Some(*id) == old {
                    *id = new;
                }
            }
        }
        self.unclear = 0;
        self.sent = 0;
        self.can_merge = false;
    }

    /// The confirmed document with all drafts that are possible, for storing it elsewhere. New things get
    /// their real ids, which may be others than on the server.
    pub fn to_document(&self) -> Document {
        let mut document = self.confirmed.clone();
        let mut aliases = AliasMap::default();
        for draft in self.drafts.iter().filter(|d| d.known.is_some()) {
            let journal = Journal::parse_operations(&draft.encode());
            let journal = journal.expect("a draft is a transaction");
            let mut places = draft.places.iter().copied();
            let range = 0..journal.len();
            // One that is not possible is not shown to the user either
            let _ = document.accept(
                &journal,
                range,
                Origin::default(),
                &mut aliases,
                &mut places,
                &mut Moved::default(),
            );
        }
        document
    }

    /// What the user sees. `NodeStore::get` also takes an alias, but use `NodeStore::resolve` before
    /// comparing ids.
    pub fn nodes(&self) -> &NodeStore {
        &self.nodes
    }

    /// What the user sees now, which doesn't change later. The next edit has to copy the nodes if this still
    /// exists.
    pub fn snapshot(&self) -> Arc<NodeStore> {
        self.nodes.clone()
    }

    /// The document as it is on the server, as far as this copy knows
    pub fn confirmed(&self) -> &Document {
        &self.confirmed
    }

    pub fn revision(&self) -> usize {
        self.confirmed.num_operations()
    }

    /// The hash of the confirmed document
    pub fn hash(&self) -> Hash {
        self.hash.value()
    }

    /// The transactions that the server has not confirmed, in order
    pub fn drafts(&self) -> impl ExactSizeIterator<Item = &Draft> {
        self.drafts.iter()
    }

    pub fn transact<R>(
        &mut self,
        edit: impl FnOnce(&mut Transaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.transact_with(TransactionInfo::default(), edit)
    }

    /// Make some edits as one transaction. If the function returns an error, nothing is changed. The id in
    /// `info` is replaced.
    pub fn transact_with<R>(
        &mut self,
        info: TransactionInfo,
        edit: impl FnOnce(&mut Transaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        if !self.nodes.is_complete() {
            return Err(Error::ReadOnly);
        }
        let backup = self.is_stale.then(|| self.nodes.clone());
        let transaction = Transaction::new(Arc::make_mut(&mut self.nodes), true);
        let mut transaction = transaction.with_selection(self.selection);
        let result = edit(&mut transaction);
        let places = transaction.take_places();
        let (operations, reverse) = transaction.into_parts();
        if result.is_err() {
            if !operations.is_empty() {
                self.restore(backup);
            }
            return result;
        }

        let (operations, places) = self.resolve_confirmed(operations, places);
        let is_plain = info == TransactionInfo::default();
        if operations.is_empty() && is_plain {
            return result;
        }
        self.redo.clear();
        self.move_selection(&operations, false);
        let is_mergeable = is_plain && operations.len() == 1;
        let typing = operations
            .first()
            .filter(|o| is_mergeable && matches!(o, Operation::SpliceText { .. }));
        let last = std::mem::replace(&mut self.typing, typing.cloned());
        if let (Some(last), [operation]) = (last, operations.as_slice())
            && is_mergeable
            && let Some(joined) = operation.joined(&last)
            && let Some(entry) = self.undo.last_mut()
        {
            merge(&mut entry.steps, reverse);
            self.typing = Some(joined.clone());
            if self.can_merge
                && self.pending.is_empty()
                && self.drafts.len() > self.sent
                && let Some(last) = self.drafts.back_mut()
                && let Some(first) = last.operations.first()
                && let Some(joined) = operation.joined(first)
            {
                last.operations = vec![joined];
                return result;
            }
            let entry = self.add_draft(info, operations, places, None);
            if let Some(last) = self.undo.last_mut() {
                last.drafts.extend(entry.drafts);
            }
            self.can_merge = true;
            return result;
        }
        if is_mergeable
            && self.can_merge
            && self.drafts.len() > self.sent
            && let Some(last) = self.drafts.back_mut()
            // Nothing may be left of it after changes by others
            && let Some(first) = last.operations.first()
            && operations[0].can_replace(first)
        {
            // Typing a name is one edit per key. Undo goes back to before the first one.
            last.operations = operations;
            last.places = places;
            last.known = Some(self.view_revision.max(last.known.unwrap_or(0)));
            if let Some(last) = self.undo.last_mut() {
                merge(&mut last.steps, reverse);
            }
        } else {
            let entry = self.add_draft(info, operations, places, reverse);
            self.undo.push(entry);
            self.can_merge = is_mergeable;
        }
        result
    }

    /// Mark the document as it is now as a version that somebody may want to come back to (SP13). The server decides
    /// the order of all changes, so others may have changed something before it. The id in `info` is replaced.
    pub fn add_snapshot(&mut self, info: TransactionInfo) -> Result<(), Error> {
        if !self.nodes.is_complete() {
            return Err(Error::ReadOnly);
        }
        self.add_draft(info, vec![], vec![], None);
        self.drafts.back_mut().expect("just added").is_snapshot = true;
        self.can_merge = false;
        Ok(())
    }

    /// Whether something has changed since the last snapshot. If there is none, whether there is anything at all.
    pub fn has_changed_since_snapshot(&self) -> bool {
        let mut drafts = self.drafts.iter().rev();
        match drafts.find(|d| d.is_snapshot || !d.operations.is_empty()) {
            Some(draft) => !draft.is_snapshot,
            None => self.confirmed.has_changed_since_snapshot(),
        }
    }

    /// While a lot is being received, the view doesn't know yet which aliases have been confirmed
    fn resolve_confirmed(
        &self,
        mut operations: Vec<Operation>,
        mut places: Vec<Place>,
    ) -> (Vec<Operation>, Vec<Place>) {
        for operation in &mut operations {
            self.aliases.resolve_all(operation);
        }
        for place in &mut places {
            *place = self.aliases.resolve_place(*place);
        }
        (operations, places)
    }

    /// Give up the edits that were just made. Usually that is computing the view again, but not when it would
    /// show a document that is only partly received.
    fn restore(&mut self, backup: Option<Arc<NodeStore>>) {
        match backup {
            Some(nodes) => self.nodes = nodes,
            None => self.update_view(),
        }
    }

    fn next_transaction_id(&mut self) -> Uuid {
        let hash = Sha256::new()
            .chain_update(self.session)
            .chain_update(self.counter.to_be_bytes())
            .finalize();
        self.counter += 1;
        Uuid::from_slice(&hash[..16]).expect("16 bytes")
    }

    /// Returns how to reverse it
    fn add_draft(
        &mut self,
        info: TransactionInfo,
        mut operations: Vec<Operation>,
        mut places: Vec<Place>,
        reverse: Option<Vec<Step>>,
    ) -> Reversal {
        let id = self.next_transaction_id();
        let info = TransactionInfo {
            id: Some(id),
            ..info
        };
        // While a lot is being received, the user makes edits without seeing it
        let mut moved = self.moved.clone();
        let is_right = operations
            .iter()
            .all(|operation| moved.check(operation, self.view_revision));
        // The view is older than what the others know, and it can't be told any more what was new since then
        let is_restarted = self.again.is_some();
        let is_too_old = self
            .ahead
            .as_ref()
            .is_some_and(|ahead| ahead.is_other || is_restarted);
        let mut is_right = is_right && !(is_too_old && has_positions(&operations));
        if is_right && !self.pending.is_empty() {
            // Others may have replaced a text
            let mut moved = (operations.clone(), places.clone());
            let mut later: Vec<_> = self.pending.iter().map(|p| p.shifts.clone()).collect();
            is_right = later.iter_mut().all(|shifts| {
                cross_transaction(&mut moved.0, &mut moved.1, shifts, &self.aliases).is_ok()
            });
            if is_right {
                (operations, places) = moved;
                for (pending, shifts) in self.pending.iter_mut().zip(later) {
                    pending.shifts = shifts;
                }
            }
        }
        if !is_right {
            // It is in the view until that is computed again
            self.is_stale = true;
            let shifts = inverse_shifts(&operations, &self.aliases);
            self.pending.insert(
                0,
                Pending {
                    shifts,
                    given_up: Some(id),
                },
            );
        }
        let draft = Draft {
            info,
            operations,
            places,
            known: is_right.then_some(match self.again {
                Some(_) => 0,
                None => self.view_revision.max(self.revision()),
            }),
            is_snapshot: false,
        };
        if !is_right {
            // It is given up already, but until the view is updated, the user makes edits that rely on it
            draft.note(
                &mut self.moved,
                &self.confirmed.nodes,
                &self.aliases,
                &self.nodes,
            );
        }
        self.drafts.push_back(draft);
        Reversal {
            drafts: vec![id],
            steps: reverse.filter(|_| is_right),
        }
    }

    /// What the user has selected in a text, or where the cursor is. It stays on the same characters while others
    /// change the text, and is in the view, which can be older than what was received.
    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    pub fn set_selection(&mut self, selection: Option<Selection>) {
        self.selection = selection;
    }

    /// The selection as it would be in the confirmed document. `None` if the server doesn't know the text yet.
    pub fn confirmed_selection(&self) -> Option<Selection> {
        let mut selection = self.selection?;
        selection.for_each_id(|kind, id| *id = self.nodes.resolve_id(kind, *id));
        if !self.pending.is_empty() {
            return None;
        }
        let drafts = self.drafts.iter().rev().filter(|d| d.known.is_some());
        for draft in drafts {
            for shift in inverse_shifts(&draft.operations, &self.aliases).iter() {
                let is_here = |text| selection.anchor.text == text || selection.head.text == text;
                if matches!(shift, Shift::Replace { text } if is_here(*text)) {
                    return None;
                }
                selection = shift.selection(selection, false);
            }
        }
        let mut is_new = false;
        selection.for_each_id(|_, id| is_new |= *id >= FIRST_ALIAS);
        selection.within(&self.confirmed.nodes).filter(|_| !is_new)
    }

    /// Where a selection in the confirmed document is in the view. `None` if the text is gone.
    pub fn selection_in_view(&self, mut selection: Selection) -> Option<Selection> {
        for draft in self.drafts.iter().filter(|d| d.known.is_some()) {
            for mut shift in draft.operations.iter().filter_map(Shift::of) {
                shift.resolve(&self.aliases);
                selection = shift.selection(selection, false);
            }
        }
        selection.within(&self.nodes)
    }

    /// After edits by the user, or `is_undo`
    fn move_selection(&mut self, operations: &[Operation], is_undo: bool) {
        let shifts = operations.iter().map(|operation| {
            let mut operation = operation.clone();
            self.nodes.resolve_operation(&mut operation);
            Shift::of(&operation)
        });
        let mut selection = self.selection;
        if let Some(selection) = &mut selection {
            selection.for_each_id(|kind, id| *id = self.nodes.resolve_id(kind, *id));
        }
        self.selection = after_own(selection, shifts.flatten(), is_undo);
    }

    /// Correct the positions in the drafts from an index on. A draft is given up if nobody knows its positions any more, and the
    /// indexes of those are returned. Only drafts change that know one of `revisions`. If that doesn't start at 0, the view
    /// is one of those that don't.
    fn shift_drafts(
        &mut self,
        mut shifts: Shifts,
        from: usize,
        cause: Cause,
        revisions: Range<usize>,
    ) -> Vec<usize> {
        let mut lost = vec![];
        for index in from..self.drafts.len() {
            let draft = &mut self.drafts[index];
            // After `resume`, there can be some that were made with a later document than the one that is here
            let is_concerned = draft.known.is_some_and(|known| revisions.contains(&known));
            let is_entangled = match cause {
                Cause::GivenUp(first) if !self.entangled.is_empty() => first
                    .zip(draft.info.id)
                    .is_some_and(|pair| self.entangled.contains(&pair)),
                _ => false,
            };
            if !is_concerned || shifts.is_empty() {
                // One that knows these changes already can still be in the view, if it has replaced whole texts. The later ones
                // were made with the new texts.
                let is_later = draft.known.is_some_and(|known| known >= revisions.end);
                let is_hidden = draft.info.id.is_some_and(|id| self.hidden.contains(&id));
                if is_later && !is_hidden && !shifts.is_empty() {
                    let (operations, old) = (&draft.operations, &mut self.old_texts);
                    shifts = shifts.before_replaced(operations, &self.aliases, old);
                }
                continue;
            }
            let mut moved = shifts.clone();
            moved.are_known = !self.behind.is_empty()
                && matches!(cause, Cause::Accepted(first)
                    if draft.info.id.is_some_and(|id| self.behind.contains(&(first, id))));
            let (mut operations, mut places) = (draft.operations.clone(), draft.places.clone());
            let result = cross_transaction(&mut operations, &mut places, &mut moved, &self.aliases);
            if result.is_ok() && !is_entangled {
                if let Cause::Joined(first) = cause
                    && let Some(id) = draft.info.id
                    && !is_reversible(
                        &draft.operations,
                        &operations,
                        &shifts,
                        false,
                        &self.aliases,
                    )
                {
                    self.entangled.insert((first, id));
                }
                if let Cause::GivenUp(Some(first)) = cause
                    && let Some(id) = draft.info.id
                    && index < self.sent
                    && !is_reversible(
                        &draft.operations,
                        &operations,
                        &shifts,
                        false,
                        &self.aliases,
                    )
                    && is_reversible(&draft.operations, &operations, &shifts, true, &self.aliases)
                {
                    self.behind.insert((first, id));
                }
                (draft.operations, draft.places) = (operations, places);
                shifts = moved;
            } else {
                // The later ones are made without it, and then past the same changes
                draft.known = None;
                let draft = draft.clone();
                lost.push(index);
                lost.extend(self.shift_after(&draft, index + 1));
            }
        }
        shifts.are_known = false;
        let given_up = match cause {
            Cause::GivenUp(id) => id,
            _ => None,
        };
        if revisions.start == 0 && (!shifts.is_empty() || given_up.is_some()) {
            self.pending.push(Pending { shifts, given_up });
        }
        lost
    }

    /// Bring what isn't in a draft in line with the view that was just computed
    fn apply_pending(&mut self) {
        for Pending { shifts, given_up } in std::mem::take(&mut self.pending) {
            if let Some(selection) = &mut self.selection {
                selection.for_each_id(|kind, id| *id = self.aliases.resolve(kind, *id));
                for shift in shifts.iter() {
                    *selection = shift.selection(*selection, false);
                }
            }
            if let Some(typing) = self.typing.take() {
                let mut moved = vec![typing];
                let result = cross(&mut moved, &mut shifts.clone(), &self.aliases);
                let typing = moved.pop().filter(|_| moved.is_empty());
                self.typing = typing.filter(|_| result.is_ok());
            }
            for list in [&mut self.undo, &mut self.redo] {
                let is_it = |r: &Reversal| given_up.is_some_and(|id| r.drafts == [id]);
                let first = list.iter().rposition(is_it);
                let later = list.iter_mut().skip(first.map_or(0, |i| i + 1));
                let mut shifts = shifts.clone();
                shift_steps(later.rev(), &mut shifts, &self.aliases);
                if let Some(first) = first
                    && let (earlier, [it, ..]) = list.split_at_mut(first)
                    && let Some(steps) = &it.steps
                {
                    // Giving it up did the same as reversing it, unless a part of it was gone already
                    let difference = Difference::instead_of(steps, &shifts, &self.aliases);
                    difference.correct(earlier, &self.aliases);
                }
                if let Some(id) = given_up {
                    list.iter_mut().for_each(|r| r.drafts.retain(|d| *d != id));
                    list.retain(|r| !r.drafts.is_empty());
                }
            }
        }
    }

    /// Tell that the first drafts are about to be sent
    pub fn mark_sent(&mut self, count: usize) {
        self.sent = self.sent.max(count).min(self.drafts.len());
    }

    /// Add operations from the server, which must be complete transactions. Returns how many of the drafts
    /// they confirm. Call `update_view` afterwards. While the document is received again, that has to be when
    /// everything is here, and it is always 0.
    pub fn receive(&mut self, operations: &[u8]) -> Result<usize, Error> {
        let start = self.revision();
        self.is_stale = true;
        self.confirmed.append_operations(operations)?;
        let journal = &self.confirmed.journal;
        self.hash.add(journal, start..journal.len());
        match self.again {
            Some(_) => Ok(0),
            None => {
                let revision = self.revision();
                self.ahead
                    .take_if(|ahead| !ahead.is_other && ahead.known.revision <= revision);
                Ok(self.confirm(Some(start)))
            }
        }
    }

    /// Everything has been received again. Find out what is new.
    fn finish_receiving(&mut self, known: Option<KnownPoint>) {
        let start = known.and_then(|known| known.find(&self.confirmed.journal));
        self.ahead = None;
        let count = self.confirm(start);
        // The server handles them in order. So if it has one, or what was there before, then those that it doesn't have
        // now were never stored. Otherwise they may be in the part of the history that is gone.
        self.unclear = match (start, count) {
            (_, 1..) => 0,
            (None, 0) => self.sent,
            // The user may still have to decide about some from before
            (Some(_), 0) => self.unclear,
        };
    }

    /// Compare the operations from a revision on with the drafts. Returns how many are confirmed. Without a revision, that
    /// is the whole document, and nobody knows what was in it when the drafts were made.
    fn confirm(&mut self, start: Option<usize>) -> usize {
        let is_known = start.is_some();
        let start = start.unwrap_or(0);
        // It is put back below, so that the drafts can be changed while it is read
        let journal = std::mem::take(&mut self.confirmed.journal);
        let mut count = 0;
        let mut moved = Moved::default();
        // Also those that a later transaction from here has set again
        let mut all_moved = Moved::default();
        // What others have done to texts since the last transaction from here, for the drafts
        let mut shifts = Shifts::default();
        let mut lost = vec![];
        // After `resume` with an older document, some drafts know a part of this already
        let is_ahead = |d: &Draft| d.known.is_some_and(|known| known > start);
        let is_ahead = self.drafts.iter().any(is_ahead);
        for range in journal.transactions_from(start) {
            let (first, end) = (range.start, range.end);
            let operations = &journal.operations()[range];
            let (mut is_expected, mut is_accepted) = (false, false);
            if let Some(Operation::Transaction { info, .. } | Operation::Snapshot { info }) =
                operations.first()
                && self.drafts.front().is_some_and(|d| d.is(info.id))
            {
                // It was made without what others did before it
                self.shift_by_others(std::mem::take(&mut shifts), LATER, &mut lost);
                let draft = self.drafts.pop_front().expect("it is there");
                lost.retain_mut(|index: &mut usize| {
                    let is_later = *index > 0;
                    *index = index.saturating_sub(1);
                    is_later
                });
                self.aliases.learn(&draft.operations, &operations[1..]);
                count += 1;
                self.sent = self.sent.saturating_sub(1);
                // It may have been given up here, and then the user went on without it
                is_expected = draft.known.is_some();
                is_accepted = !is_expected;
                if is_known && let Some(id) = info.id {
                    let done = operations.iter().filter_map(|o| o.shift(&self.aliases));
                    if is_accepted {
                        let (done, cause) = (done.collect(), Cause::Accepted(id));
                        lost.extend(self.shift_drafts(done, 0, cause, 0..end));
                    } else {
                        // It can do something else there if it was sent together with one that was given up here
                        let planned = draft.operations.iter();
                        let planned: Vec<_> =
                            planned.filter_map(|o| o.shift(&self.aliases)).collect();
                        let instead = instead_of(&planned, &done.collect::<Vec<_>>());
                        self.shift_by_others(instead, end, &mut lost);
                    }
                }
            }
            if is_expected {
                // The later drafts were made after this one, so they know what it did
                for operation in &operations[1..] {
                    moved.check(operation, 0);
                }
            } else {
                for (index, operation) in operations.iter().enumerate() {
                    let revision = first + index + 1;
                    moved.note(operation, revision);
                    self.moved.note(operation, revision);
                    all_moved.note(operation, revision);
                    if is_known
                        && !is_accepted
                        && let Some(shift) = Shift::of(operation)
                    {
                        shifts.push(shift);
                        if is_ahead {
                            let shifts = std::mem::take(&mut shifts);
                            self.shift_by_others(shifts, revision, &mut lost);
                        }
                    }
                }
            }
            if is_known && !self.hidden.is_empty() {
                self.join_hidden(end, &mut lost);
            }
        }
        self.shift_by_others(shifts, LATER, &mut lost);
        self.forget_old_texts(&mut lost);
        self.confirmed.journal = journal;
        if !is_known {
            // Nobody can tell where any position is now
            for (index, draft) in self.drafts.iter_mut().enumerate() {
                if draft.known.is_some() && draft.has_positions() {
                    draft.known = None;
                    lost.push(index);
                }
            }
            let reversals = self.undo.iter_mut().chain(&mut self.redo);
            for steps in reversals.filter_map(StepList::steps) {
                let old = std::mem::take(steps).into_iter();
                steps.extend(old.flat_map(Step::without_positions));
            }
            self.selection = None;
            self.typing = None;
            self.pending.clear();
            // What was given up can't be undone. There are no positions left that depend on it.
            for index in &lost {
                let given_up = self.drafts[*index].info.id;
                let shifts = Shifts::default();
                self.pending.push(Pending { shifts, given_up });
            }
        }
        if count > 0 {
            self.unclear = self.unclear.saturating_sub(count);
            for draft in &mut self.drafts {
                for operation in &mut draft.operations {
                    self.aliases.resolve_all(operation);
                }
                for place in &mut draft.places {
                    *place = self.aliases.resolve_place(*place);
                }
            }
            // They are only needed when the view is updated. Steps and selections have the real ids then, and would miss
            // those of a text that still had an alias when others changed it.
            for pending in &mut self.pending {
                pending.shifts.resolve(&self.aliases);
            }
        }
        if !all_moved.is_empty() {
            let reversals = self.undo.iter_mut().chain(&mut self.redo);
            let steps = reversals.filter_map(StepList::steps).flatten();
            forget_positions(steps, &all_moved, |kind, id| self.aliases.resolve(kind, id));
        }
        let revision = self.confirmed.num_operations();
        let nodes = &self.confirmed.nodes;
        let mut given_up = vec![];
        let mut lost_drafts = vec![];
        for (index, draft) in self.drafts.iter_mut().enumerate() {
            let was_known = draft.known.is_some();
            if lost.contains(&index) {
                draft.note(&mut moved, nodes, &self.aliases, &self.nodes);
                draft.note(&mut self.moved, nodes, &self.aliases, &self.nodes);
                lost_drafts.push(draft.clone());
            }
            draft.update_known(&mut moved, revision, nodes, &self.aliases, &self.nodes);
            if was_known && draft.known.is_none() {
                draft.note(&mut self.moved, nodes, &self.aliases, &self.nodes);
                given_up.push((index, draft.clone()));
            }
        }
        let lost = self.shift_after_all(&given_up);
        let mut given_up: Vec<_> = given_up.into_iter().map(|(_, draft)| draft).collect();
        given_up.extend(lost_drafts);
        for index in lost {
            let draft = self.drafts[index].clone();
            given_up.extend(self.give_up_after(&draft, index + 1, vec![], None));
            given_up.push(draft);
        }
        self.forget_steps(&given_up);
        count
    }

    fn shift_by_others(&mut self, shifts: Shifts, revision: usize, lost: &mut Vec<usize>) {
        if !shifts.is_empty() {
            lost.extend(self.shift_drafts(shifts, 0, Cause::Others, 0..revision));
        }
    }

    /// Everything up to a revision is here. The drafts that were hidden until now come before what the user has done since
    /// `resume`, but that was made without them.
    fn join_hidden(&mut self, revision: usize, lost: &mut Vec<usize>) {
        for index in 0..self.drafts.len() {
            let draft = &self.drafts[index];
            if let (Some(id), Some(known)) = (draft.info.id, draft.known)
                && known <= revision
                && self.hidden.remove(&id)
            {
                let shifts = draft.operations.iter();
                let shifts = shifts.filter_map(|o| o.shift(&self.aliases)).collect();
                let cause = Cause::Joined(id);
                lost.extend(self.shift_drafts(shifts, index + 1, cause, 0..known));
            }
        }
    }

    /// What has gone to a text that was replaced afterwards, and is still there, is not possible any more
    fn forget_old_texts(&mut self, lost: &mut Vec<usize>) {
        let old = std::mem::take(&mut self.old_texts);
        if old.is_empty() {
            return;
        }
        let shifts = old.iter().map(|text| Shift::Replace { text: *text });
        self.shift_by_others(shifts.collect(), LATER, lost);
        // New nodes can still have places after theirs, and what was given up has them as well
        let nodes: BTreeSet<_> = old.iter().map(|text| text.node.index()).collect();
        for draft in &mut self.drafts {
            for operation in &mut draft.operations {
                operation.for_each_id(|kind, _, id| {
                    if kind == IdKind::Node && nodes.contains(id) {
                        *id -= OLD_TEXT;
                    }
                });
            }
            for place in &mut draft.places {
                if let Place::After(node) = place
                    && nodes.contains(&node.index())
                {
                    *node = NodeId::new(node.index() - OLD_TEXT);
                }
            }
        }
    }

    /// Drop the first draft, because the server has rejected it. None of the drafts after it can have been
    /// accepted. Call `update_view` afterwards.
    pub fn reject_first(&mut self) -> Option<Draft> {
        let draft = self.drafts.pop_front()?;
        self.sent = self.sent.saturating_sub(1);
        self.unclear = self.unclear.saturating_sub(1);
        // The later ones have positions as if this one had been accepted, unless it was given up before
        if draft.known.is_some() {
            let lost = self.shift_after(&draft, 0);
            let mut given_up = self.give_up_after(&draft, 0, lost, None);
            given_up.push(draft.clone());
            for draft in &given_up {
                // Until the view is updated, it still has them
                draft.note(
                    &mut self.moved,
                    &self.confirmed.nodes,
                    &self.aliases,
                    &self.nodes,
                );
            }
            self.forget_steps(&given_up);
        }

        let names = shared_names(&draft.operations, self.drafts.iter());
        if let Some(next) = self.drafts.iter_mut().find(|d| !d.is_snapshot) {
            next.operations.splice(0..0, names);
        }
        // The first operation may be one of those now, so it can't be compared
        self.can_merge = false;
        Some(draft)
    }

    /// Give up the drafts from an index on that rely on positions in arrays after another one, because that is
    /// not possible. `nodes` are those without it. `lost` are the indexes of those that rely on its texts, which were given up
    /// already. Returns those that were given up.
    fn give_up_after(
        &mut self,
        draft: &Draft,
        from: usize,
        lost: Vec<usize>,
        nodes: Option<&NodeStore>,
    ) -> Vec<Draft> {
        let mut result = vec![];
        let mut next = Some((draft.clone(), from));
        let mut left = lost;
        while let Some((draft, from)) = next {
            let mut moved = Moved::default();
            let nodes = nodes.unwrap_or(&self.confirmed.nodes);
            draft.note(&mut moved, nodes, &self.aliases, &self.nodes);
            if !moved.is_empty() {
                let mut given_up = vec![];
                for (index, later) in self.drafts.iter_mut().enumerate().skip(from) {
                    let was_known = later.known.is_some();
                    later.update_known(&mut moved, 0, nodes, &self.aliases, &self.nodes);
                    if was_known && later.known.is_none() {
                        given_up.push((index, later.clone()));
                    }
                }
                left.extend(self.shift_after_all(&given_up));
                result.extend(given_up.into_iter().map(|(_, draft)| draft));
            }
            next = left
                .pop()
                .map(|index| (self.drafts[index].clone(), index + 1));
            result.extend(next.iter().map(|(draft, _)| draft.clone()));
        }
        result
    }

    /// What was given up can't be undone, and what was undone since can't be done again at the same positions. If it was
    /// an undo, then the edits before that can't be undone at the same positions either.
    fn forget_steps(&mut self, given_up: &[Draft]) {
        for draft in given_up {
            let mut moved = Moved::default();
            draft.note(
                &mut moved,
                &self.confirmed.nodes,
                &self.aliases,
                &self.nodes,
            );
            let mut undo = self.undo.iter();
            let has_undone = !undo.any(|r| r.drafts.iter().any(|id| draft.is(Some(*id))));
            let undo = self.undo.iter_mut().filter(|_| has_undone);
            let reversals = undo.chain(&mut self.redo);
            let steps = reversals.filter_map(StepList::steps).flatten();
            forget_positions(steps, &moved, |kind, id| self.aliases.resolve(kind, id));
        }
    }

    /// The drafts from an index on have positions in texts as if this one had been accepted. It can't be undone either, but
    /// `apply_pending` still needs how, for the positions of the others.
    fn shift_after(&mut self, draft: &Draft, from: usize) -> Vec<usize> {
        let shifts = inverse_shifts(&draft.operations, &self.aliases);
        // What was made while it was hidden doesn't rely on it
        let is_hidden = draft.info.id.is_some_and(|id| self.hidden.contains(&id));
        let first = draft.known.filter(|_| is_hidden).unwrap_or(0);
        let cause = Cause::GivenUp(draft.info.id);
        self.shift_drafts(shifts, from, cause, first..usize::MAX)
    }

    /// The same for several, with their indexes. The last one has to go first: the earlier ones have no positions
    /// that rely on it.
    fn shift_after_all(&mut self, given_up: &[(usize, Draft)]) -> Vec<usize> {
        let mut lost = vec![];
        for (index, draft) in given_up.iter().rev() {
            lost.extend(self.shift_after(draft, index + 1));
        }
        lost
    }

    /// Forget the confirmed document, to get it again from the start. The drafts are kept, and so is the
    /// view until it is updated, which must not be before everything is here.
    ///
    /// The history can be another one, because the server has removed old history (SP11), or because somebody has
    /// restored an older version. What was known before is searched in it, by its hash or the id of the last transaction.
    /// If it isn't there, nobody can tell whether positions in arrays are still right, so changes with those are
    /// rejected.
    pub fn restart(&mut self) {
        // If this happens twice, then it is about what was known before the first time
        if self.again.is_none() {
            self.again = Some(Some(self.known_point()));
        }
        if let Some(ahead) = &self.ahead {
            // Those that were made since then don't know what was new, and it can't be told any more what that was
            let is_older = |d: &Draft| d.known.is_some_and(|known| known < ahead.known.revision);
            let mut given_up = vec![];
            for (index, draft) in self.drafts.iter_mut().enumerate() {
                if is_older(draft) && draft.has_positions() {
                    given_up.push((index, draft.clone()));
                    draft.known = None;
                }
            }
            self.shift_after_all(&given_up);
        }
        self.view_revision = 0;
        self.drafts.iter_mut().for_each(forget_revision);
        self.confirmed = Document::default();
        self.hash = RunningHash::new();
        // `moved` stays, because the user goes on with the old view
        self.is_stale = true;
    }

    /// Tell how many operations the server has, when it goes on with the document that is here. If the drafts were made with
    /// a later revision than that, then its history is another one now, although the part that is here is the same.
    pub fn check_revision(&mut self, current: usize) {
        let is_later = |draft: &Draft| draft.known.is_some_and(|known| known > current);
        if self.again.is_none() && self.drafts.iter().any(is_later) {
            self.again = Some(None);
            self.view_revision = 0;
            self.drafts.iter_mut().for_each(forget_revision);
            self.is_stale = true;
        }
    }

    /// Compute what the user sees. The time this takes depends on the size of the document, so when a lot
    /// is received at once, it is enough to call this at the end.
    pub fn update_view(&mut self) {
        if let Some(known) = self.again.take() {
            self.finish_receiving(known);
        }
        self.is_stale = false;
        self.view_revision = self.revision();
        self.moved = Moved::default();
        let next = self.nodes.aliases.as_ref();
        let next = next.map_or_else(|| Aliases::default().next, |a| a.next);
        let mut nodes = self.confirmed.nodes.clone();
        nodes.aliases = Some(Aliases {
            map: self.aliases.clone(),
            next,
            removed: BTreeSet::new(),
        });
        let mut names = vec![];
        let mut unknown = Moved::nothing_known();
        let was_hidden = std::mem::take(&mut self.hidden);
        if !self.entangled.is_empty() {
            let left: BTreeSet<_> = self.drafts.iter().filter_map(|d| d.info.id).collect();
            self.entangled.retain(|(first, _)| left.contains(first));
        }
        if !self.behind.is_empty() {
            let left: BTreeSet<_> = self.drafts.iter().filter_map(|d| d.info.id).collect();
            self.behind.retain(|(first, _)| left.contains(first));
        }
        for i in 0..self.drafts.len() {
            let draft = &self.drafts[i];
            if draft.is_snapshot {
                continue;
            }
            let mut operations = std::mem::take(&mut names);
            operations.extend(draft.operations.iter().cloned());
            // Only after `resume` with an older document. Nobody knows where the elements of arrays were when it was
            // made, so it can't be shown yet, and other edits of these arrays can't rely on what is shown now.
            let is_ahead = draft
                .known
                .is_some_and(|known| known > self.confirmed.num_operations());
            // One that was hidden stays that until its time has come, because the user has gone on without it
            let was_hidden = draft.info.id.is_some_and(|id| was_hidden.contains(&id));
            let mut now = unknown.clone();
            let is_right = !is_ahead
                || !was_hidden
                    && operations.iter().all(|operation| {
                        let mut operation = operation.clone();
                        nodes.resolve_operation(&mut operation);
                        now.check(&operation, 0)
                    });
            if draft.known.is_some() {
                if is_right && apply_draft(&operations, &draft.places, &mut nodes) {
                    unknown = now;
                    if !self.moved.is_empty() {
                        // What it has replaced is in the view, also if a hidden one has changed that before
                        for operation in &mut operations {
                            nodes.resolve_operation(operation);
                            self.moved.check(operation, 0);
                        }
                    }
                    continue;
                }
                if is_ahead {
                    self.hidden.extend(draft.info.id);
                    // What the user does in its texts from now on is moved past it later, see `join_hidden`. In arrays, that
                    // isn't possible. The other drafts that are ahead may have been made with what it did.
                    draft.note(&mut self.moved, &nodes, &self.aliases, &nodes);
                    draft.note_with(&mut unknown, &nodes, &self.aliases, &nodes, Moved::note_all);
                } else if draft.moves_elements() {
                    // From now on, the user makes edits without it, so it must not become possible again
                    let draft = draft.clone();
                    self.drafts[i].known = None;
                    let lost = self.shift_after(&draft, i + 1);
                    let mut given_up = self.give_up_after(&draft, i + 1, lost, Some(&nodes));
                    given_up.push(draft);
                    self.forget_steps(&given_up);
                }
            }
            // It will be rejected, so do the same as `reject_first`. Those names from an earlier draft are only
            // renamed here. When this draft is rejected, they have an id, so they are not shared names any more.
            names = shared_names(&operations, self.drafts.iter().skip(i + 1));
            names.retain(|operation| {
                defined(operation).is_some_and(|(kind, alias, _)| {
                    !nodes.is_defined(kind, nodes.resolve_id(kind, alias))
                })
            });
        }
        self.nodes = Arc::new(nodes);
        self.apply_pending();
        // After changes that nobody can follow, it can be anywhere
        self.selection = self.selection.and_then(|s| s.within(&self.nodes));
        // Something is missing in the view, and it is known to exist
        self.is_stale = !self.moved.is_empty();
    }

    pub fn can_undo(&self) -> bool {
        self.nodes.is_complete() && self.undo.iter().any(|entry| entry.steps.is_some())
    }

    pub fn can_redo(&self) -> bool {
        self.nodes.is_complete() && !self.redo.is_empty()
    }

    /// Undo the last transaction that was made here and can be undone, by making a new one
    pub fn undo(&mut self) {
        while self.can_undo()
            && let Some(entry) = self.undo.pop()
        {
            let Some(steps) = entry.steps else {
                self.pass_given_up(&entry.drafts);
                continue;
            };
            let (reversal, difference) = self.apply_steps(steps);
            difference.correct(&mut self.undo, &self.aliases);
            if let Some(reversal) = reversal {
                if reversal.steps.is_some() {
                    self.redo.push(reversal);
                }
                break;
            }
        }
    }

    /// What was given up as it was made can't be undone, but it stays in the view until that is updated. The edits before it
    /// don't have their positions in that.
    fn pass_given_up(&mut self, ids: &[Uuid]) {
        let is_it = |draft: &&Draft| ids.iter().any(|id| draft.is(Some(*id)));
        let Some(draft) = self.drafts.iter().find(is_it) else {
            return;
        };
        let operations = draft.operations.iter();
        let mut shifts: Shifts = operations.filter_map(|o| o.shift(&self.aliases)).collect();
        shift_steps(self.undo.iter_mut().rev(), &mut shifts, &self.aliases);
        let mut moved = Moved::default();
        let confirmed = &self.confirmed.nodes;
        draft.note(&mut moved, confirmed, &self.aliases, &self.nodes);
        let steps = self.undo.iter_mut().filter_map(StepList::steps).flatten();
        forget_positions(steps, &moved, |kind, id| self.aliases.resolve(kind, id));
    }

    pub fn redo(&mut self) {
        while self.can_redo()
            && let Some(entry) = self.redo.pop()
        {
            let Some(steps) = entry.steps else {
                continue;
            };
            let (entry, difference) = self.apply_steps(steps);
            difference.correct(&mut self.redo, &self.aliases);
            if let Some(entry) = entry {
                self.undo.push(entry);
                break;
            }
        }
    }

    /// Returns the new transaction and how to reverse it, or `None` if there is nothing left to do, or if
    /// others made it impossible, and what was done differently
    fn apply_steps(&mut self, steps: Vec<Step>) -> (Option<Reversal>, Difference) {
        let mut difference = Difference::new(&steps, &self.aliases);
        let backup = self.is_stale.then(|| self.nodes.clone());
        let mut transaction = Transaction::new(Arc::make_mut(&mut self.nodes), true);
        let result = transaction.apply_steps(steps);
        let places = transaction.take_places();
        let (operations, reverse) = transaction.into_parts();
        if result.is_err() {
            self.restore(backup);
            return (None, difference);
        }
        if operations.is_empty() {
            return (None, difference);
        }
        self.can_merge = false;
        self.typing = None;
        let (operations, places) = self.resolve_confirmed(operations, places);
        difference.set_done(&operations, &self.aliases);
        self.move_selection(&operations, true);
        let info = TransactionInfo::default();
        let reversal = self.add_draft(info, operations, places, reverse);
        (Some(reversal), difference)
    }
}

/// What was known when drafts were stored, if the document is older
#[derive(Debug, Clone)]
struct Ahead {
    known: KnownPoint,
    /// The history was changed in between, so its revisions can't be compared with those of the document
    is_other: bool,
}

/// Whether some operations rely on positions that others may have changed
fn has_positions(operations: &[Operation]) -> bool {
    let mut now = Moved::nothing_known();
    !operations.iter().all(|operation| now.check(operation, 0))
}

/// Whether operations that were moved past `before` are the old ones again if that is reversed. `is_behind` tells if what they
/// insert goes behind what is at the same place again.
fn is_reversible(
    old: &[Operation],
    moved: &[Operation],
    before: &Shifts,
    is_behind: bool,
    aliases: &AliasMap,
) -> bool {
    let reversed = before.iter().rev().filter_map(|shift| shift.inverse());
    let mut again = moved.to_vec();
    let mut reversed: Shifts = reversed.collect();
    reversed.are_known = is_behind;
    if cross(&mut again, &mut reversed, aliases).is_err() {
        return false;
    }
    let encoded = |operation: &Operation| {
        let mut operation = operation.clone();
        aliases.resolve_all(&mut operation);
        operation.encode()
    };
    old.iter().map(encoded).eq(again.iter().map(encoded))
}

/// The revisions are those of another history now
fn forget_revision(draft: &mut Draft) {
    draft.known = draft.known.and(Some(0));
}

/// The names and sources that a draft defines and that later drafts use. Those should not be rejected only because this
/// one is, so the next one defines the names instead.
fn shared_names<'a>(draft: &[Operation], later: impl Iterator<Item = &'a Draft>) -> Vec<Operation> {
    let is_new = |o: &Operation| defined(o).is_some_and(|(_, id, _)| id >= FIRST_ALIAS);
    if !draft.iter().any(is_new) {
        // There can be many later ones
        return vec![];
    }
    let mut used = BTreeSet::new();
    for operation in later.flat_map(|d| &d.operations) {
        operation
            .clone()
            .for_each_id(|kind, _, id| _ = used.insert((kind, *id)));
    }
    // Only the first definition of each alias. Later ones rename it, and may be the reason for rejecting.
    let mut is_shared = |operation: &Operation| match defined(operation) {
        Some((kind, id, _)) => id >= FIRST_ALIAS && used.remove(&(kind, id)),
        None => false,
    };
    draft.iter().filter(|o| is_shared(o)).cloned().collect()
}

/// Apply a draft in the same way as the server will, except that new things keep their aliases. If it is not
/// possible, this returns false and changes nothing.
fn apply_draft(operations: &[Operation], places: &[Place], nodes: &mut NodeStore) -> bool {
    let mut backup = Backup::default();
    let mut renamed = vec![];
    let mut places = places.iter().copied();
    let is_valid = operations.iter().enumerate().all(|(i, operation)| {
        let mut operation = operation.clone();
        let place = has_place(&operation).then(|| places.next()).flatten();
        renamed.extend(prepare(&mut operation, place, nodes));
        if nodes.check_aliases(&operation).is_err() {
            return false;
        }
        // The last operation changes nothing if it fails
        if i + 1 < operations.len() {
            nodes.back_up(&operation, &mut backup);
        }
        operation.apply(nodes).is_ok()
    });
    if !is_valid {
        nodes.restore(backup);
        if let Some(aliases) = &mut nodes.aliases {
            for (kind, alias) in renamed {
                aliases.map.remove(kind, alias);
            }
        }
    }
    is_valid
}

/// Replace what the server will replace. Returns an alias if it now stands for a name or a source that someone
/// else has defined.
fn prepare(
    operation: &mut Operation,
    place: Option<Place>,
    nodes: &mut NodeStore,
) -> Option<(IdKind, usize)> {
    let mut renamed = None;
    nodes.resolve_operation(operation);
    if let Some((kind, alias, key)) = defined(operation)
        && alias >= FIRST_ALIAS
        && let Some(existing) = nodes.find_id(kind, key)
        && existing != alias
        && !nodes.is_defined(kind, alias)
        && let Some(aliases) = &mut nodes.aliases
    {
        // The server will use the id that exists
        aliases.map.insert(kind, alias, existing);
        renamed = Some((kind, alias));
        nodes.resolve_operation(operation);
    }
    let place = place.map(|p| match p {
        Place::After(id) => Place::After(nodes.resolve(id)),
        place => place,
    });
    set_index(operation, place, nodes);
    renamed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::array::Array;
    use std::time::Instant;

    /// Someone else has removed what most drafts change
    #[test]
    fn many_drafts_that_are_not_possible() {
        const COUNT: usize = 2000;
        let mut confirmed = Document::default();
        let transact = |document: &mut Document, i: usize| {
            document.transact(|tx| match i {
                0 => (0..COUNT).try_for_each(|_| tx.add_node("", NodeId::ROOT_NODE).map(|_| ())),
                i => tx.remove_node(NodeId::new(i)),
            })
        };
        transact(&mut confirmed, 0).unwrap();
        let mut replica = Replica::resume(
            Uuid::from_u128(1),
            confirmed.clone(),
            Unconfirmed::default(),
        );
        for i in 1..=COUNT {
            replica
                .transact(|tx| {
                    tx.set_name(NodeId::new(i), "a")?;
                    tx.set_string(NodeId::new(i), &format!("{}", i % 10), "b")
                })
                .unwrap();
        }
        let start = confirmed.num_operations();
        (1..COUNT).for_each(|i| transact(&mut confirmed, i).unwrap());
        let mut operations = vec![];
        let journal = &confirmed.journal;
        journal
            .write_operations(start..journal.len(), &mut operations)
            .unwrap();
        replica.receive(&operations).unwrap();

        let start = Instant::now();
        replica.update_view();
        // It takes 2 s in a debug build, more when the computer is busy, and much longer if it starts again for
        // each one
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
        assert_eq!(replica.nodes().len(), 2);
        let last = replica.nodes().get(NodeId::new(COUNT)).unwrap();
        assert_eq!(last.get_name(), Some("a"));
        assert_eq!(replica.drafts().len(), COUNT);
    }

    /// The connection breaks while a client catches up. Until it has everything, the user makes edits with what a
    /// draft did that is not possible any more. That one was the second. The first one still is, and sets the array.
    #[test]
    fn a_given_up_draft_before_a_restart() {
        let root = NodeId::ROOT_NODE;
        let rows = |n: usize| Array::new(&[n], &vec![0u32; n]).unwrap();
        let set = |tx: &mut Transaction| tx.set_attribute(root, "rows", rows(8));
        let bytes = |document: &Document, start: usize| {
            let journal = &document.journal;
            let mut bytes = vec![];
            let range = start..journal.len();
            journal.write_operations(range, &mut bytes).unwrap();
            bytes
        };
        for removes_history in [false, true] {
            let mut confirmed = Document::default();
            let mut replica = Replica::resume(
                Uuid::from_u128(1),
                confirmed.clone(),
                Unconfirmed::default(),
            );
            replica.transact(set).unwrap();
            confirmed.transact(set).unwrap();
            replica.receive(&bytes(&confirmed, 0)).unwrap();
            replica.update_view();
            let remove = |tx: &mut Transaction| tx.splice_array(root, "rows", 0, 1, 2, &rows(0));
            replica.transact(remove).unwrap();

            let start = confirmed.num_operations();
            confirmed.transact(remove).unwrap();
            replica.receive(&bytes(&confirmed, start)).unwrap();
            let known = |r: &Replica| r.drafts().map(|d| d.known.is_some()).collect::<Vec<_>>();
            assert_eq!(known(&replica), [true, false]);
            replica.restart();
            let update = |tx: &mut Transaction| tx.update_array(root, "rows", &[5], &rows(1));
            replica.transact(update).unwrap();

            // The server has accepted the first one
            let first = Journal::parse_operations(&replica.drafts[0].encode()).unwrap();
            let range = 0..first.len();
            let (mut aliases, mut moved) = (AliasMap::default(), Moved::default());
            let mut places = std::iter::empty();
            confirmed
                .accept(
                    &first,
                    range,
                    Origin::default(),
                    &mut aliases,
                    &mut places,
                    &mut moved,
                )
                .unwrap();
            if removes_history {
                confirmed = confirmed.compact(start).unwrap().unwrap();
            }
            replica.receive(&bytes(&confirmed, 0)).unwrap();
            replica.update_view();
            assert_eq!(known(&replica), [false, false]);

            // With a view that is right, it is possible again
            replica.transact(update).unwrap();
            assert_eq!(known(&replica), [false, false, true]);
        }
    }

    /// Two drafts change the same array, one with the alias of the attribute and one with the id that somebody else
    /// has given it since. The second relies on the first.
    #[test]
    fn a_given_up_draft_with_an_alias() {
        let root = NodeId::ROOT_NODE;
        let rows = |n: usize| Array::new(&[n], &vec![0u32; n]).unwrap();
        let mut confirmed = Document::default();
        let add = |tx: &mut Transaction| tx.add_node("", root).map(|_| ());
        confirmed.transact(add).unwrap();
        let mut replica = Replica::resume(
            Uuid::from_u128(1),
            confirmed.clone(),
            Unconfirmed::default(),
        );
        let mut others = |replica: &mut Replica, edit: &dyn Fn(&mut Transaction) -> _| {
            let start = confirmed.num_operations();
            confirmed.transact(edit).unwrap();
            let journal = &confirmed.journal;
            let mut bytes = vec![];
            let range = start..journal.len();
            journal.write_operations(range, &mut bytes).unwrap();
            replica.receive(&bytes).unwrap();
            replica.update_view();
        };

        let set = |tx: &mut Transaction| tx.set_attribute(root, "rows", rows(8));
        replica.transact(set).unwrap();
        let remove = |tx: &mut Transaction| {
            tx.splice_array(root, "rows", 0, 1, 2, &rows(0))?;
            tx.set_name(NodeId::new(1), "a")
        };
        replica.transact(remove).unwrap();
        others(&mut replica, &|tx| tx.set_attribute(root, "rows", rows(8)));
        let update = |tx: &mut Transaction| tx.update_array(root, "rows", &[5], &rows(1));
        replica.transact(update).unwrap();
        let known = |r: &Replica| r.drafts().map(|d| d.known.is_some()).collect::<Vec<_>>();
        assert_eq!(known(&replica), [true, true, true]);

        others(&mut replica, &|tx| tx.remove_node(NodeId::new(1)));
        assert_eq!(known(&replica), [true, false, false]);
    }

    /// The server has removed the history, so nobody can tell what has changed in an array since, and a change of it is given
    /// up. It can't be undone then. Somebody else has defined the same attribute, so it has an alias here and an id there.
    #[test]
    fn undo_of_a_given_up_change_of_an_array() {
        let root = NodeId::ROOT_NODE;
        let rows = |rows: &[u32]| Array::new(&[rows.len()], rows).unwrap();
        let set = |tx: &mut Transaction| tx.set_attribute(root, "rows", rows(&[1, 2, 3, 4]));
        let mut others = Document::default();
        others.transact(|tx| tx.set_name(root, "first")).unwrap();
        let session = Uuid::from_u128(1);
        let mut replica = Replica::resume(session, others.clone(), Unconfirmed::default());
        replica.transact(set).unwrap();
        // The size stays the same
        let edit = |tx: &mut Transaction| {
            tx.splice_array(root, "rows", 0, 0, 0, &rows(&[0]))?;
            tx.splice_array(root, "rows", 0, 4, 1, &rows(&[]))
        };
        replica.transact(edit).unwrap();

        others.transact(set).unwrap();
        let others = others.compact(others.num_operations()).unwrap().unwrap();
        let mut bytes = vec![];
        let range = 0..others.num_operations();
        others.journal.write_operations(range, &mut bytes).unwrap();
        replica.restart();
        replica.receive(&bytes).unwrap();
        replica.update_view();
        let known: Vec<_> = replica.drafts().map(|d| d.known.is_some()).collect();
        assert_eq!(known, [true, false]);
        let array = |replica: &Replica| match replica.nodes().node(root).unwrap().get("rows") {
            Some(array) => array,
            None => rows(&[]),
        };
        assert_eq!(array(&replica), rows(&[1, 2, 3, 4]));
        replica.undo();
        assert_eq!(array(&replica), rows(&[]));
    }
}
