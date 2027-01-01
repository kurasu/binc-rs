use crate::alias::AliasMap;
use crate::error::{Error, InvalidOperation, Problem};
use crate::journal::{Hash, Journal};
use crate::moved::Moved;
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::operation::{Operation, TransactionInfo};
use crate::reverse::{Difference, Step, forget_positions, merge, shift_steps};
use crate::shift::{Shift, Shifts, after_own, inverse_shifts};
use crate::text::Selection;
use crate::transaction::Transaction;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::ops::Range;
use uuid::Uuid;

/// A journal together with the tree of nodes that it builds.
///
/// The journal of a document only has valid operations. All edits go through `transact`.
#[derive(Default, Clone)]
pub struct Document {
    /// All operations, without those that have been undone
    pub journal: Journal,
    /// The nodes after all operations
    pub nodes: NodeStore,
    /// What can be redone, with the next one at the end. A shared document has its own list.
    undone: Vec<Undone>,
    /// Revisions where the document is the same as at an earlier one, because everything since then was undone by
    /// new edits. The next undo goes on from there.
    same: BTreeMap<usize, usize>,
    /// Set if the document is shared, see `mark_synced`
    shared: Option<Shared>,
    selection: Option<Selection>,
}

#[derive(Default, Clone)]
struct Shared {
    /// The operations up to this revision may be known elsewhere, so they are never replaced
    fixed: usize,
    /// How to undo each transaction that was made here, or `None` if it can't be undone
    undo: Vec<Option<Vec<Step>>>,
    redo: Vec<Vec<Step>>,
}

/// A transaction that was undone
#[derive(Clone)]
struct Undone {
    operations: Journal,
    /// The revision where the edits start that have undone it. `None` if it was removed from the journal instead.
    reversed_at: Option<usize>,
}

/// The result of reading a file that may have problems
pub struct Loaded {
    /// The document, or as much of it as could be used
    pub document: Document,
    pub problem: Option<Problem>,
}

/// The nodes at a revision. The operations must already have been validated.
fn compute_nodes(journal: &Journal, revision: usize) -> NodeStore {
    let mut nodes = NodeStore::new();
    Operation::apply_all(&journal.operations()[..revision], &mut nodes)
        .expect("the journal of a document is valid");
    nodes
}

/// For doing a transaction again after new edits have reversed it: the comments that it added still exist, and are only
/// marked as removed
fn restore_comments(journal: Journal) -> Journal {
    let is_new = |o: &Operation| matches!(o, Operation::AddComment { .. });
    if !journal.operations().iter().any(is_new) {
        return journal;
    }
    let restore = |operation: &Operation| match operation {
        Operation::AddComment { id, .. } => Operation::RemoveComment {
            id: *id,
            is_removed: false,
        },
        operation => operation.clone(),
    };
    let operations = journal.operations().iter().map(restore).collect();
    Journal::from_operations(operations).expect("the transactions are the same")
}

impl Document {
    /// The root attribute with the identity of the document (SP4)
    pub const ID_ATTRIBUTE: &str = "binc.id";
    /// The root attribute that tells what kind of document it is, with a URI (SP7)
    pub const TYPE_ATTRIBUTE: &str = "binc.type";

    /// Create a document from a journal, which must be valid
    pub fn new(journal: Journal) -> Result<Document, Error> {
        let loaded = Self::validate(journal, vec![], None, NodeStore::new())?;
        match loaded.problem {
            None => Ok(loaded.document),
            Some(problem) => Err(problem.into()),
        }
    }

    /// Read a file, and fail if there is any problem with it
    pub fn read<T: Read>(r: &mut T) -> Result<Document, Error> {
        let loaded = Self::load(r)?;
        match loaded.problem {
            None => Ok(loaded.document),
            Some(problem) => Err(problem.into()),
        }
    }

    /// Read a file, and leave out what can't be used. Only fails if the file can't be read at all, or
    /// isn't a binc file.
    ///
    /// Before anything is appended to the file, it has to be cut to `journal.file_length()`.
    pub fn load<T: Read>(r: &mut T) -> Result<Loaded, Error> {
        Self::load_into(r, NodeStore::new())
    }

    /// Like `read`, but fails if there is ever an array with more bytes than this, which takes less memory than
    /// to find out later
    pub fn read_with_limit<T: Read>(r: &mut T, max_array_size: usize) -> Result<Document, Error> {
        let mut nodes = NodeStore::new();
        nodes.max_array_size = max_array_size;
        let loaded = Self::load_into(r, nodes)?;
        match loaded.problem {
            None => Ok(loaded.document),
            Some(problem) => Err(problem.into()),
        }
    }

    /// Refuse new operations that make an array larger than this number of bytes
    pub fn set_max_array_size(&mut self, size: usize) {
        self.nodes.max_array_size = size;
    }

    fn load_into<T: Read>(r: &mut T, nodes: NodeStore) -> Result<Loaded, Error> {
        let parsed = Journal::parse_file(r)?;
        Self::validate(parsed.journal, parsed.incomplete, parsed.problem, nodes)
    }

    /// The journal is followed by the operations of an incomplete transaction, and those by a problem.
    /// The first problem is the one that counts.
    fn validate(
        mut journal: Journal,
        incomplete: Vec<Operation>,
        problem: Option<Problem>,
        mut nodes: NodeStore,
    ) -> Result<Loaded, Error> {
        let mut invalid = None;
        if let Err((index, reason)) = Operation::apply_all(journal.operations(), &mut nodes) {
            let revision = index + 1;
            let problem = Problem::invalid(revision, reason, nodes.is_complete());
            invalid = Some((journal.previous_boundary(revision), problem));
        }

        if invalid.is_none() && !incomplete.is_empty() {
            let end = journal.len();
            if let Err((index, reason)) = Operation::apply_all(&incomplete, &mut nodes) {
                let revision = end + index + 1;
                let problem = Problem::invalid(revision, reason, nodes.is_complete());
                invalid = Some((end, problem));
            }
            nodes = compute_nodes(&journal, end);
        }

        let problem = match invalid {
            Some((start, problem)) => {
                journal.truncate(start);
                nodes = compute_nodes(&journal, start);
                Some(problem)
            }
            None => problem,
        };
        // Damage is the most likely cause of any other problem, so report that first
        let problem = match journal.find_wrong_checkpoint(0) {
            Some(revision) => Some(Problem::Checkpoint { revision }),
            None => problem,
        };
        // Nothing is wrong with the file, so don't leave out the rest
        if let Some(Problem::Invalid {
            reason: InvalidOperation::TooLarge,
            ..
        }) = problem
        {
            return Err(Error::TooLarge);
        }
        Ok(Loaded {
            document: Document {
                journal,
                nodes,
                undone: vec![],
                same: BTreeMap::new(),
                shared: None,
                selection: None,
            },
            problem,
        })
    }

    /// The nodes at an earlier revision. It is faster if the nodes at some revision before that are known, such as
    /// from the last time.
    pub fn nodes_at(&self, revision: usize, known: Option<(usize, &NodeStore)>) -> NodeStore {
        let (start, mut nodes) = match known {
            Some((start, nodes)) if start <= revision => (start, nodes.clone()),
            _ => (0, NodeStore::new()),
        };
        Operation::apply_all(&self.journal.operations()[start..revision], &mut nodes)
            .expect("the journal of a document is valid");
        nodes
    }

    /// Bring the nodes back in line with the journal, after a change that was given up. Only needed if the
    /// function passed to `transact` panicked.
    pub fn recompute(&mut self) {
        self.nodes = compute_nodes(&self.journal, self.revision());
    }

    /// Write the document, without what has been undone
    pub fn write<T: Write>(&self, w: &mut T) -> io::Result<()> {
        self.journal.write(w)
    }

    /// Make some edits as one transaction. If the function returns an error, nothing is changed.
    pub fn transact<R>(
        &mut self,
        edit: impl FnOnce(&mut Transaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.transact_with(TransactionInfo::default(), edit)
    }

    /// Like `transact`, and stores who made the change, when, and why
    pub fn transact_with<R>(
        &mut self,
        info: TransactionInfo,
        edit: impl FnOnce(&mut Transaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        if !self.nodes.is_complete() {
            return Err(Error::ReadOnly);
        }
        let transaction = Transaction::new(&mut self.nodes, self.shared.is_some());
        let mut transaction = transaction.with_selection(self.selection);
        let result = edit(&mut transaction);
        let (operations, reverse) = transaction.into_parts();
        match &result {
            Ok(_) => {
                let length = self.journal.len();
                let is_empty = operations.is_empty();
                let shifts = operations.iter().filter_map(Shift::of);
                self.selection = after_own(self.selection, shifts, false);
                self.add_transaction(info, operations)?;
                if let Some(shared) = &mut self.shared
                    && !is_empty
                {
                    shared.redo.clear();
                    // If the previous edit was replaced, then undo goes back to before that one
                    if self.journal.len() > length {
                        shared.undo.push(reverse);
                    } else if let Some(last) = shared.undo.last_mut() {
                        merge(last, reverse);
                    }
                }
            }
            Err(_) if operations.is_empty() => {}
            Err(_) => self.recompute(),
        }
        result
    }

    /// Make a single edit
    pub fn apply(&mut self, operation: Operation) -> Result<(), Error> {
        self.transact(|tx| tx.apply(operation))
    }

    /// Add operations that have already been applied to the nodes
    fn add_transaction(
        &mut self,
        info: TransactionInfo,
        mut operations: Vec<Operation>,
    ) -> Result<(), Error> {
        let has_info = info != TransactionInfo::default();
        if operations.is_empty() && !has_info {
            return Ok(());
        }
        self.undone.clear();

        let length = self.journal.len();
        if operations.len() != 1 || has_info {
            let count = operations.len();
            operations.insert(0, Operation::Transaction { count, info });
        } else if length > self.shared.as_ref().map_or(0, |s| s.fixed)
            // Edits that undo something are not replaced either
            && !self.same.contains_key(&length)
            && let Some(last) = self.journal.last_single_operation()
        {
            // Typing a name is one edit per key. Only keep the last one. In a text, a word becomes one edit.
            let joined = operations[0].joined(last);
            let replaces = joined.is_some() || operations[0].can_replace(last);
            let new = joined.as_ref().unwrap_or(&operations[0]);
            // Somebody who reads the file has to know all ids that were used
            if replaces && !last.is_last_use(new, &self.nodes) {
                self.journal.truncate(length - 1);
                if let Some(joined) = joined {
                    operations = vec![joined];
                }
            }
        }
        self.journal.append(Journal::from_operations(operations)?);
        Ok(())
    }

    /// Tell that all operations up to now are known elsewhere, or are about to be sent there. This makes
    /// the document shared, which means that the journal only grows:
    ///
    /// - These operations are not replaced by later ones.
    /// - Undo and redo add new operations. They only affect what was done here since the document became
    ///   shared, and not what others did.
    ///
    /// Call this after opening a document from a server, and before sending operations to it. It first
    /// redoes everything that was undone.
    pub fn mark_synced(&mut self) {
        self.redo_all();
        self.shared.get_or_insert_default().fixed = self.journal.len();
    }

    fn redo_all(&mut self) {
        while self.redo_local() {}
    }

    /// Whether `mark_synced` has been called
    pub fn is_shared(&self) -> bool {
        self.shared.is_some()
    }

    /// Mark the document as it is now as a version that somebody may want to come back to, such as when it is saved,
    /// or with a message for what is special about it (SP13).
    ///
    /// Undo never removes a snapshot, nor what is before it. It adds edits that reverse those instead. The same goes
    /// for operations that this version doesn't know.
    pub fn add_snapshot(&mut self, info: TransactionInfo) -> Result<(), Error> {
        if !self.nodes.is_complete() {
            return Err(Error::ReadOnly);
        }
        self.add_single(Operation::Snapshot { info });
        Ok(())
    }

    /// Whether something has changed since the last snapshot. If there is none, whether there is anything at all.
    pub fn has_changed_since_snapshot(&self) -> bool {
        let new = &self.journal.operations()[self.journal.snapshot_end()..];
        new.iter().any(Operation::is_change)
    }

    /// Add an operation that is not a change, so that everything that was undone can still be redone
    fn add_single(&mut self, operation: Operation) {
        for undone in &mut self.undone {
            // The hashes will be others
            undone.operations = std::mem::take(&mut undone.operations).without_checkpoints();
        }
        let journal = Journal::from_operations(vec![operation]);
        self.journal.append(journal.expect("it is complete"));
    }

    /// Add a checkpoint (SP12), so that damage to the file before it is found, and that the hash of what follows
    /// doesn't depend on the size of the document.
    pub fn add_checkpoint(&mut self) {
        self.add_checkpoint_with(self.hash());
    }

    /// Like `add_checkpoint`, if the hash is known already
    pub fn add_checkpoint_with(&mut self, hash: Hash) {
        debug_assert_eq!(hash, self.hash());
        self.add_single(Operation::Checkpoint { hash });
    }

    /// Whether whoever writes the file should add a checkpoint now
    pub fn needs_checkpoint(&self) -> bool {
        let hash = self.journal.running_hash(self.journal.len());
        hash.piece_length() >= Journal::CHECKPOINT_DISTANCE
    }

    /// Add operations that were made elsewhere, encoded as in a file. If the document is not
    /// shared, this first redoes everything that was undone. If there is any problem with the operations, none of them are added.
    pub fn append_operations(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let new = Journal::parse_operations(bytes)?;
        self.redo_all();

        let from = self.journal.len();
        self.journal.append(new);
        let mut problem = None;
        let operations = &self.journal.operations()[from..];
        if let Err((index, reason)) = Operation::apply_all(operations, &mut self.nodes) {
            let revision = from + index + 1;
            let is_complete = self.nodes.is_complete();
            problem = Some(Problem::invalid(revision, reason, is_complete));
        }
        if problem.is_none() {
            let wrong = self.journal.find_wrong_checkpoint(from);
            problem = wrong.map(|revision| Problem::Checkpoint { revision });
        }

        if let Some(problem) = problem {
            self.journal.truncate(from);
            self.nodes = compute_nodes(&self.journal, from);
            return Err(problem.into());
        }
        if let Some(shared) = &mut self.shared {
            let mut moved = Moved::default();
            for (index, operation) in self.journal.operations().iter().enumerate().skip(from) {
                moved.note(operation, index + 1);
            }
            let new = &self.journal.operations()[from..];
            let shifts: Shifts = new.iter().filter_map(Shift::of).collect();
            let aliases = AliasMap::default();
            shift_steps(shared.undo.iter_mut().rev(), &mut shifts.clone(), &aliases);
            shift_steps(shared.redo.iter_mut().rev(), &mut shifts.clone(), &aliases);
            let undo = shared.undo.iter_mut().flatten();
            let steps = undo.chain(&mut shared.redo).flatten();
            forget_positions(steps, &moved, |_, id| id);
            self.mark_synced();
        }
        Ok(())
    }

    /// The identity of the document, if it has one (SP4)
    pub fn id(&self) -> Option<Uuid> {
        let id = self.string_attribute(NodeId::ROOT_NODE, Self::ID_ATTRIBUTE)?;
        Uuid::parse_str(id).ok()
    }

    /// The identity of the document. It gets a new one if it has none.
    pub fn get_or_assign_id(&mut self) -> Result<Uuid, Error> {
        match self.id() {
            Some(id) => Ok(id),
            None => self.assign_new_id(),
        }
    }

    /// Give the document a new identity. Only for a copy that continues as a separate document.
    pub fn assign_new_id(&mut self) -> Result<Uuid, Error> {
        let id = Uuid::new_v4();
        self.transact(|tx| tx.set_string(NodeId::ROOT_NODE, Self::ID_ATTRIBUTE, &id.to_string()))?;
        Ok(id)
    }

    /// The current revision, which is the number of operations
    pub fn revision(&self) -> usize {
        self.journal.len()
    }

    /// The hash of the document (SP12)
    pub fn hash(&self) -> Hash {
        self.journal.hash_at(self.revision())
    }

    /// False if the document has operations that this version doesn't know. It can't be edited then.
    pub fn is_complete(&self) -> bool {
        self.nodes.is_complete()
    }

    /// The number of nodes, including the root
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn find_roots(&self) -> &Vec<NodeId> {
        self.nodes.find_roots()
    }

    /// The number of operations, without those that have been undone
    pub fn num_operations(&self) -> usize {
        self.journal.len()
    }

    pub fn can_undo(&self) -> bool {
        match &self.shared {
            Some(shared) => self.is_complete() && shared.undo.iter().any(Option::is_some),
            None => self
                .next_to_undo()
                .is_some_and(|range| range.start >= self.journal.fixed_end() || self.is_complete()),
        }
    }

    pub fn can_redo(&self) -> bool {
        match &self.shared {
            Some(shared) => self.is_complete() && !shared.redo.is_empty(),
            None => !self.undone.is_empty(),
        }
    }

    /// Make the steps as a new transaction, and return how to reverse them. Returns `None` if there is
    /// nothing to do, or if it isn't possible any more because of what others did. Also returns what was done
    /// differently.
    fn apply_steps(&mut self, steps: Vec<Step>) -> (Option<Vec<Step>>, Difference) {
        let mut difference = Difference::new(&steps, &AliasMap::default());
        let mut transaction = Transaction::new(&mut self.nodes, true);
        let result = transaction.apply_steps(steps);
        let (operations, reverse) = transaction.into_parts();
        if result.is_err() {
            self.nodes = compute_nodes(&self.journal, self.journal.len());
            return (None, difference);
        }
        difference.set_done(&operations, &AliasMap::default());
        let is_empty = operations.is_empty();
        self.select_undone(operations.iter().filter_map(Shift::of));
        // Neither replace the last edit, nor let the next edit replace this
        self.mark_synced();
        self.add_transaction(TransactionInfo::default(), operations)
            .expect("the operations are valid");
        self.mark_synced();
        (reverse.filter(|_| !is_empty), difference)
    }

    /// Undo the last transaction. If there is a snapshot after it, this adds edits that reverse it. In a shared
    /// document, it is the last one that was made here and can be undone.
    pub fn undo(&mut self) {
        if self.is_shared() {
            while self.can_undo()
                && let Some(entry) = self.shared.as_mut().and_then(|s| s.undo.pop())
            {
                let Some(steps) = entry else {
                    continue;
                };
                let (reverse, difference) = self.apply_steps(steps);
                let shared = self.shared.as_mut().expect("shared");
                difference.correct(&mut shared.undo, &AliasMap::default());
                if let Some(reverse) = reverse {
                    shared.redo.push(reverse);
                    break;
                }
            }
        } else {
            while self.can_undo()
                && let Some(range) = self.next_to_undo()
                && !self.undo_local(range)
            {}
        }
    }

    /// Redo the last transaction that was undone
    pub fn redo(&mut self) {
        if self.is_shared() {
            while self.can_redo()
                && let Some(steps) = self.shared.as_mut().and_then(|s| s.redo.pop())
            {
                let (reverse, difference) = self.apply_steps(steps);
                let shared = self.shared.as_mut().expect("shared");
                difference.correct(&mut shared.redo, &AliasMap::default());
                if let Some(reverse) = reverse {
                    shared.undo.push(Some(reverse));
                    break;
                }
            }
        } else {
            self.redo_local();
        }
    }

    /// The operations that were undone, beginning with those that `redo` does next. Empty in a shared document.
    pub fn undone(&self) -> impl Iterator<Item = &Operation> {
        let undone = self.undone.iter().rev();
        undone.flat_map(|undone| undone.operations.operations())
    }

    /// The last transaction that is not undone, if the document isn't shared. Checkpoints, snapshots and transactions
    /// without edits change nothing, so there is nothing to undo. If the earlier history was removed (SP11), that isn't
    /// undone either, because it would remove everything.
    fn next_to_undo(&self) -> Option<Range<usize>> {
        let mut end = self.journal.len();
        let beginning = self.journal.beginning();
        while end > beginning {
            if let Some(same) = self.same.get(&end) {
                end = *same;
                continue;
            }
            let start = self.journal.previous_boundary(end);
            let mut operations = self.journal.operations()[start..end].iter();
            if operations.any(Operation::is_change) {
                return Some(start..end);
            }
            end = start;
        }
        None
    }

    /// Undo a transaction: remove it from the journal, or reverse it if there is a snapshot after it, or
    /// something that this version doesn't know. Returns false if
    /// there was nothing to reverse, such as when it only defined a name. Names stay defined.
    fn undo_local(&mut self, range: Range<usize>) -> bool {
        let end = self.journal.len();
        if range.start >= self.journal.fixed_end() {
            let operations = self.journal.part(range.start..end);
            let shifts = inverse_shifts(operations.operations(), &AliasMap::default());
            self.select_undone(shifts.iter().copied());
            self.remove_from(range.start);
            self.undone.push(Undone {
                operations,
                reversed_at: None,
            });
            return true;
        }

        let mut nodes = self.nodes_at(range.start, None);
        let steps = Transaction::reverse(&mut nodes, &self.journal.operations()[range.clone()]);
        let mut transaction = Transaction::new(&mut self.nodes, false);
        let result = transaction.apply_steps(steps.into_iter().flatten());
        let (mut operations, _) = transaction.into_parts();
        if result.is_err() {
            self.recompute();
            return true;
        }
        let is_changed = !operations.is_empty();
        self.select_undone(operations.iter().filter_map(Shift::of));
        if is_changed {
            if operations.len() > 1 {
                let (count, info) = (operations.len(), TransactionInfo::default());
                operations.insert(0, Operation::Transaction { count, info });
            }
            let journal = Journal::from_operations(operations);
            self.journal.append(journal.expect("it is complete"));
            self.undone.push(Undone {
                operations: self.journal.part(range.clone()),
                reversed_at: Some(end),
            });
        }
        self.same.insert(self.journal.len(), range.start);
        is_changed
    }

    /// Returns whether there was something to redo
    fn redo_local(&mut self) -> bool {
        let Some(undone) = self.undone.pop() else {
            return false;
        };
        match undone.reversed_at {
            // Nothing else has happened since, so it is enough to remove the edits that have undone it
            Some(revision) if revision >= self.journal.fixed_end() => {
                let operations = &self.journal.operations()[revision..];
                let shifts = inverse_shifts(operations, &AliasMap::default());
                self.select_undone(shifts.iter().copied());
                self.remove_from(revision);
            }
            reversed_at => {
                let operations = match reversed_at {
                    Some(_) => restore_comments(undone.operations),
                    None => undone.operations,
                };
                self.select_undone(operations.operations().iter().filter_map(Shift::of));
                match Operation::apply_all(operations.operations(), &mut self.nodes) {
                    Ok(()) => self.journal.append(operations),
                    Err(_) => self.recompute(),
                }
            }
        }
        true
    }

    /// What the user has selected in a text, or where the cursor is. It moves with all edits.
    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    pub fn set_selection(&mut self, selection: Option<Selection>) {
        self.selection = selection;
    }

    /// The user should see what was undone
    fn select_undone(&mut self, shifts: impl IntoIterator<Item = Shift>) {
        self.selection = after_own(self.selection, shifts, true);
    }

    /// Remove operations from the end
    fn remove_from(&mut self, revision: usize) {
        self.journal.truncate(revision);
        self.same.split_off(&(revision + 1));
        self.recompute();
    }

    pub fn string_attribute(&self, node: NodeId, attribute: &str) -> Option<&str> {
        self.nodes.string_attribute(node, attribute)
    }

    pub fn type_name(&self, id: Option<usize>) -> String {
        self.nodes.type_name(id)
    }

    pub fn attribute_name(&self, id: usize) -> String {
        self.nodes.attribute_name(id)
    }

    pub fn tag_name(&self, id: usize) -> String {
        self.nodes.tag_name(id)
    }
}
