use crate::error::{Error, InvalidOperation, Problem};
use crate::hash::is_checkpoint;
use crate::journal::{Hash, Journal};
use crate::moved::Moved;
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::operation::{Operation, TransactionInfo};
use crate::reverse::{Step, forget_positions, merge};
use crate::transaction::Transaction;
use std::io::{self, Read, Write};
use uuid::Uuid;

/// A journal together with the tree of nodes that it builds.
///
/// The journal of a document only has valid operations. All edits go through `transact`.
#[derive(Default, Clone)]
pub struct Document {
    /// All operations, including those that have been undone
    pub journal: Journal,
    /// The nodes at the current revision
    pub nodes: NodeStore,
    /// The current revision, if something has been undone
    undo_revision: Option<usize>,
    /// Set if the document is shared, see `mark_synced`
    shared: Option<Shared>,
}

#[derive(Default, Clone)]
struct Shared {
    /// The operations up to this revision may be known elsewhere, so they are never replaced
    fixed: usize,
    /// How to undo each transaction that was made here, or `None` if it can't be undone
    undo: Vec<Option<Vec<Step>>>,
    redo: Vec<Vec<Step>>,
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
            let problem = Problem::Invalid { revision, reason };
            invalid = Some((journal.previous_boundary(revision), problem));
        }

        if invalid.is_none() && !incomplete.is_empty() {
            let end = journal.len();
            if let Err((index, reason)) = Operation::apply_all(&incomplete, &mut nodes) {
                let revision = end + index + 1;
                invalid = Some((end, Problem::Invalid { revision, reason }));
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
                undo_revision: None,
                shared: None,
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

    /// Write the document at the current revision, without what has been undone
    pub fn write<T: Write>(&self, w: &mut T) -> io::Result<()> {
        self.journal.write_until(self.revision(), w)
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
        let mut transaction = Transaction::new(&mut self.nodes, self.shared.is_some());
        let result = edit(&mut transaction);
        let (operations, reverse) = transaction.into_parts();
        match &result {
            Ok(_) => {
                let length = self.journal.len();
                let is_empty = operations.is_empty();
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
        self.discard_undone();

        if operations.len() != 1 || has_info {
            let count = operations.len();
            operations.insert(0, Operation::Transaction { count, info });
        } else if self.journal.len() > self.shared.as_ref().map_or(0, |s| s.fixed)
            && let Some(last) = self.journal.last_single_operation()
            && operations[0].can_replace(last)
        {
            // Typing a name is one edit per key. Only keep the last one.
            self.journal.truncate(self.journal.len() - 1);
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

    /// Go to the end of the journal. A shared document is always there.
    fn redo_all(&mut self) {
        while self.undo_revision.is_some() {
            self.go_to(self.journal.next_boundary(self.revision()));
        }
    }

    /// Whether `mark_synced` has been called
    pub fn is_shared(&self) -> bool {
        self.shared.is_some()
    }

    fn discard_undone(&mut self) {
        if let Some(revision) = self.undo_revision.take() {
            self.journal.truncate(revision);
        }
    }

    /// Label the current state of the document
    pub fn add_label(&mut self, info: TransactionInfo) -> Result<(), Error> {
        self.transact_with(info, |_| Ok(()))
    }

    /// Add a checkpoint (SP12), so that damage to the file before it is found, and that the hash of what follows
    /// doesn't depend on the size of the document.
    pub fn add_checkpoint(&mut self) {
        self.discard_undone();
        self.add_checkpoint_with(self.hash());
    }

    /// Like `add_checkpoint`, if the hash is known already
    pub fn add_checkpoint_with(&mut self, hash: Hash) {
        debug_assert_eq!(hash, self.hash());
        let checkpoint = Journal::from_operations(vec![Operation::Checkpoint { hash }]);
        self.journal.append(checkpoint.expect("it is complete"));
    }

    /// Whether whoever writes the file should add a checkpoint now. Not if something was undone, because then it could
    /// not be redone any more.
    pub fn needs_checkpoint(&self) -> bool {
        let is_at_end = self.undo_revision.is_none();
        let length = || self.journal.running_hash(self.journal.len()).piece_length();
        is_at_end && length() >= Journal::CHECKPOINT_DISTANCE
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
            problem = Some(Problem::Invalid { revision, reason });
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

    /// The current revision, which is the number of operations that are not undone
    pub fn revision(&self) -> usize {
        self.undo_revision.unwrap_or(self.journal.len())
    }

    /// The hash of the document at the current revision (SP12)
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

    /// The number of operations, including those that have been undone
    pub fn num_operations(&self) -> usize {
        self.journal.len()
    }

    pub fn can_undo(&self) -> bool {
        match &self.shared {
            Some(shared) => self.is_complete() && shared.undo.iter().any(Option::is_some),
            None => self.revision() > 0,
        }
    }

    pub fn can_redo(&self) -> bool {
        match &self.shared {
            Some(shared) => self.is_complete() && !shared.redo.is_empty(),
            None => self.undo_revision.is_some(),
        }
    }

    /// Make the steps as a new transaction, and return how to reverse them. Returns `None` if there is
    /// nothing to do, or if it isn't possible any more because of what others did.
    fn apply_steps(&mut self, steps: Vec<Step>) -> Option<Vec<Step>> {
        let mut transaction = Transaction::new(&mut self.nodes, true);
        let mut steps = steps.into_iter();
        let result = steps.try_for_each(|step| transaction.apply_step(step));
        let (operations, reverse) = transaction.into_parts();
        if result.is_err() {
            self.nodes = compute_nodes(&self.journal, self.journal.len());
            return None;
        }
        let is_empty = operations.is_empty();
        // Neither replace the last edit, nor let the next edit replace this
        self.mark_synced();
        self.add_transaction(TransactionInfo::default(), operations)
            .expect("the operations are valid");
        self.mark_synced();
        if is_empty { None } else { reverse }
    }

    /// Undo the last transaction. In a shared document, that is the last one that was made here and can
    /// be undone.
    pub fn undo(&mut self) {
        if self.is_shared() {
            while self.can_undo()
                && let Some(entry) = self.shared.as_mut().and_then(|s| s.undo.pop())
            {
                if let Some(steps) = entry
                    && let Some(reverse) = self.apply_steps(steps)
                {
                    self.shared.as_mut().expect("shared").redo.push(reverse);
                    break;
                }
            }
        } else if self.can_undo() {
            let mut revision = self.journal.previous_boundary(self.revision());
            while revision > 0 && self.is_checkpoint(revision) {
                revision = self.journal.previous_boundary(revision);
            }
            self.go_to(revision);
        }
    }

    /// Redo the last transaction that was undone
    pub fn redo(&mut self) {
        if self.is_shared() {
            while self.can_redo()
                && let Some(steps) = self.shared.as_mut().and_then(|s| s.redo.pop())
            {
                if let Some(reverse) = self.apply_steps(steps) {
                    let shared = self.shared.as_mut().expect("shared");
                    shared.undo.push(Some(reverse));
                    break;
                }
            }
        } else if self.can_redo() {
            let mut revision = self.journal.next_boundary(self.revision());
            while self.is_checkpoint(revision) {
                revision += 1;
            }
            self.go_to(revision);
        }
    }

    /// Whether the operation after a revision is a checkpoint, which isn't a change that can be undone
    fn is_checkpoint(&self, revision: usize) -> bool {
        let next = self.journal.operations().get(revision);
        next.is_some_and(is_checkpoint)
    }

    fn go_to(&mut self, revision: usize) {
        self.undo_revision = (revision < self.journal.len()).then_some(revision);
        self.nodes = compute_nodes(&self.journal, revision);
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
