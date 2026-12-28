use crate::error::{Error, InvalidOperation, Problem};
use crate::hash::{RunningHash, is_checkpoint};
use crate::operation::Operation;
use crate::parallel::in_parallel;
use crate::readwrite::{ReadExt, WriteExt};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::io::{self, Read, Write};
use std::ops::Range;

pub type Hash = [u8; 32];

/// A list of operations, grouped into complete transactions.
///
/// Revision N is the state after the first N operations. The journal doesn't know whether the operations
/// are valid; that takes a `Document`.
#[derive(Default, Clone)]
pub struct Journal {
    operations: Vec<Operation>,
    /// The original bytes of operations that would be written differently: with fields from a later
    /// version, or a longer encoding of a number. The hash depends on them.
    raw: BTreeMap<usize, Vec<u8>>,
    /// The index of the first operation of each transaction
    starts: Vec<usize>,
    /// The indexes of all checkpoints
    checkpoints: Vec<usize>,
    /// The indexes of all snapshots
    snapshots: Vec<usize>,
    /// The indexes of all operations that this version doesn't know
    unknown: Vec<usize>,
}

/// What could be read from a sequence of operations
pub(crate) struct Parsed {
    pub journal: Journal,
    /// The number of bytes used by the journal
    length: usize,
    pub problem: Option<Problem>,
    /// The operations of the last transaction, if it is not complete. They are not in the journal.
    pub incomplete: Vec<Operation>,
}

/// An operation, and whether it would be written in the same way
type Decoded = Result<(Operation, bool), InvalidOperation>;

fn decode(frame: &[u8], buffer: &mut Vec<u8>) -> Decoded {
    let content = Operation::split_frame(&mut &frame[..]);
    let operation = content.and_then(|(id, content)| Operation::read_content(id, content));
    let operation = operation.map_err(|e| match e.kind() {
        io::ErrorKind::FileTooLarge => InvalidOperation::TooLarge,
        _ => InvalidOperation::Malformed(e.to_string()),
    })?;
    buffer.clear();
    operation.encode_to(buffer);
    Ok((operation, buffer == frame))
}

/// Operations in parts of about this many bytes are decoded in parallel
const PART: usize = 1 << 18;

fn parse(bytes: &[u8]) -> Parsed {
    let mut journal = Journal::new();
    let mut problem = None;

    // Where each operation ends is the only thing that has to be found out in order
    let mut frames: Vec<&[u8]> = vec![];
    let mut parts = vec![0];
    let mut part_length = 0;
    let mut rest = bytes;
    while !rest.is_empty() {
        let mut r = rest;
        if Operation::split_frame(&mut r).is_err() {
            problem = Some(Problem::Torn);
            break;
        }
        let frame = &rest[..rest.len() - r.len()];
        part_length += frame.len();
        frames.push(frame);
        if part_length >= PART {
            parts.push(frames.len());
            part_length = 0;
        }
        rest = r;
    }
    parts.push(frames.len());
    let decoded = in_parallel(parts.len() - 1, |i| {
        let mut buffer = vec![];
        let frames = frames[parts[i]..parts[i + 1]].iter();
        frames.map(|f| decode(f, &mut buffer)).collect::<Vec<_>>()
    });

    let mut position = 0;
    // The position of the last transaction, and how many of its operations are missing
    let mut transaction = 0;
    let mut missing = 0;
    journal.operations.reserve(frames.len());
    for (decoded, frame) in decoded.into_iter().flatten().zip(frames) {
        let decoded = match decoded {
            Ok((Operation::Transaction { .. }, _)) if missing > 0 => {
                Err(InvalidOperation::NestedTransaction)
            }
            Ok((Operation::Checkpoint { .. }, _)) if missing > 0 => {
                Err(InvalidOperation::CheckpointInTransaction)
            }
            Ok((Operation::Snapshot { .. }, _)) if missing > 0 => {
                Err(InvalidOperation::SnapshotInTransaction)
            }
            decoded => decoded,
        };
        let (operation, is_same) = match decoded {
            Ok(decoded) => decoded,
            Err(reason) => {
                let revision = journal.len() + 1;
                problem = Some(Problem::Invalid { revision, reason });
                break;
            }
        };

        if missing > 0 {
            missing -= 1;
        } else {
            transaction = position;
            journal.starts.push(journal.len());
            if let Operation::Transaction { count, .. } = operation {
                missing = count;
            }
        }
        match operation {
            Operation::Checkpoint { .. } => journal.checkpoints.push(journal.len()),
            Operation::Snapshot { .. } => journal.snapshots.push(journal.len()),
            Operation::UnknownOperation { .. } => journal.unknown.push(journal.len()),
            _ => {}
        }
        if !is_same {
            journal.raw.insert(journal.len(), frame.to_vec());
        }
        journal.operations.push(operation);
        position += frame.len();
    }

    let mut incomplete = vec![];
    if missing > 0 {
        let start = journal.previous_boundary(journal.len());
        incomplete = journal.operations[start..].to_vec();
        journal.truncate(start);
        position = transaction;
        problem.get_or_insert(Problem::Torn);
    }
    Parsed {
        journal,
        length: position,
        problem,
        incomplete,
    }
}

impl Journal {
    pub const CONTAINER_ID: u32 = u32::from_be_bytes(*b"binc");
    pub const CONTAINER_VERSION: u32 = 1;
    pub const HEADER_LENGTH: usize = 8;
    /// Those who write files add a checkpoint after this many bytes
    pub const CHECKPOINT_DISTANCE: usize = 1 << 20;

    pub fn new() -> Journal {
        Journal::default()
    }

    /// Fails if a transaction is not complete, or contains another one
    pub fn from_operations(operations: Vec<Operation>) -> Result<Journal, Error> {
        let bytes: Vec<u8> = operations.iter().flat_map(Operation::encode).collect();
        Self::parse_operations(&bytes)
    }

    /// Read operations without a file header. Fails if there is any problem.
    pub fn parse_operations(bytes: &[u8]) -> Result<Journal, Error> {
        let parsed = parse(bytes);
        match parsed.problem {
            None => Ok(parsed.journal),
            Some(problem) => Err(problem.into()),
        }
    }

    /// Read as many complete transactions as possible. Only fails if the file can't be read at all, or
    /// isn't a binc file. The operations are not validated; see `Document::load` for that.
    pub fn load<T: Read>(r: &mut T) -> Result<(Journal, Option<Problem>), Error> {
        let parsed = Self::parse_file(r)?;
        Ok((parsed.journal, parsed.problem))
    }

    pub(crate) fn parse_file<T: Read>(r: &mut T) -> Result<Parsed, Error> {
        let mut bytes = vec![];
        r.read_to_end(&mut bytes)?;
        let mut header = bytes.as_slice();
        if header.read_u32().ok() != Some(Self::CONTAINER_ID) {
            return Err(Error::NotBinc);
        }
        let version = header.read_u32().map_err(|_| Error::NotBinc)?;
        if version != Self::CONTAINER_VERSION {
            return Err(Error::UnsupportedVersion(version));
        }

        let parsed = parse(&bytes[Self::HEADER_LENGTH..]);
        debug_assert_eq!(
            parsed.length + Self::HEADER_LENGTH,
            parsed.journal.file_length()
        );
        Ok(parsed)
    }

    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }

    pub fn len(&self) -> usize {
        self.operations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// The operations of each transaction, as ranges that include the transaction operation
    pub fn transactions(&self) -> impl DoubleEndedIterator<Item = Range<usize>> {
        self.transactions_from(0)
    }

    /// Like `transactions`, but starts at a revision
    pub fn transactions_from(
        &self,
        revision: usize,
    ) -> impl DoubleEndedIterator<Item = Range<usize>> {
        let first = self.starts.partition_point(|start| *start < revision);
        (first..self.starts.len()).map(|i| {
            let end = self.starts.get(i + 1).copied().unwrap_or(self.len());
            self.starts[i]..end
        })
    }

    /// Whether a revision is between two transactions
    pub fn is_boundary(&self, revision: usize) -> bool {
        revision == self.len() || self.starts.binary_search(&revision).is_ok()
    }

    /// The last boundary before a revision, or 0
    pub fn previous_boundary(&self, revision: usize) -> usize {
        let i = self.starts.partition_point(|start| *start < revision);
        if i == 0 { 0 } else { self.starts[i - 1] }
    }

    /// The first boundary after a revision, or the last revision
    pub fn next_boundary(&self, revision: usize) -> usize {
        let i = self.starts.partition_point(|start| *start <= revision);
        self.starts.get(i).copied().unwrap_or(self.len())
    }

    /// The operation exactly as it is stored
    pub(crate) fn encoded(&self, index: usize) -> Vec<u8> {
        match self.raw.get(&index) {
            Some(bytes) => bytes.clone(),
            None => self.operations[index].encode(),
        }
    }

    /// Call a function with operations exactly as they are stored
    pub(crate) fn for_each_encoded<E>(
        &self,
        range: Range<usize>,
        mut f: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut buffer = vec![];
        let mut raw = self.raw.range(range.clone()).peekable();
        for index in range {
            if let Some((_, bytes)) = raw.next_if(|(i, _)| **i == index) {
                f(bytes)?;
            } else {
                buffer.clear();
                self.operations[index].encode_to(&mut buffer);
                f(&buffer)?;
            }
        }
        Ok(())
    }

    /// Write some operations without a file header
    pub fn write_operations<T: Write>(&self, range: Range<usize>, w: &mut T) -> io::Result<()> {
        self.for_each_encoded(range, |bytes| w.write_all(bytes))
    }

    /// Write a file with the first operations
    pub fn write_until<T: Write>(&self, revision: usize, w: &mut T) -> io::Result<()> {
        w.write_u32(Self::CONTAINER_ID)?;
        w.write_u32(Self::CONTAINER_VERSION)?;
        self.write_operations(0..revision, w)
    }

    pub fn write<T: Write>(&self, w: &mut T) -> io::Result<()> {
        self.write_until(self.len(), w)
    }

    /// The size of the file in bytes
    pub fn file_length(&self) -> usize {
        let mut length = Self::HEADER_LENGTH;
        let Ok(()) = self.for_each_encoded(0..self.len(), |bytes| {
            length += bytes.len();
            Ok::<_, Infallible>(())
        });
        length
    }

    /// The index of the last checkpoint before a revision
    pub(crate) fn last_checkpoint(&self, revision: usize) -> Option<usize> {
        let count = self.checkpoints.partition_point(|index| *index < revision);
        self.checkpoints[..count].last().copied()
    }

    /// The indexes of all snapshots (SP13)
    pub fn snapshots(&self) -> &[usize] {
        &self.snapshots
    }

    /// The revision right after the last snapshot (SP13), or 0
    pub(crate) fn snapshot_end(&self) -> usize {
        self.snapshots.last().map_or(0, |index| index + 1)
    }

    /// Undo doesn't remove what is before this revision: snapshots, and operations that this version doesn't know,
    /// which may be something that a person wrote (SP14)
    pub(crate) fn fixed_end(&self) -> usize {
        let unknown = self.unknown.last().map_or(0, |index| index + 1);
        unknown.max(self.snapshot_end())
    }

    /// Whether there is any operation that this version doesn't know, or one with fields from a later version
    pub(crate) fn has_unknown(&self) -> bool {
        !self.unknown.is_empty()
            || self
                .raw
                .values()
                .any(|bytes| Operation::has_more_fields(bytes))
    }

    /// The hash at a revision, which stands for everything before it (SP12)
    pub fn hash_at(&self, revision: usize) -> Hash {
        self.running_hash(revision).value()
    }

    /// Like `hash_at`, and it can go on from there
    pub fn running_hash(&self, revision: usize) -> RunningHash {
        let mut hash = RunningHash::new();
        hash.add(self, 0..revision);
        hash
    }

    /// The revision of the first checkpoint that doesn't match, of those from an index on
    pub(crate) fn find_wrong_checkpoint(&self, from: usize) -> Option<usize> {
        let first = self.checkpoints.partition_point(|index| *index < from);
        let checkpoints = &self.checkpoints[first..];
        // The pieces don't depend on each other
        let is_wrong = in_parallel(checkpoints.len(), |i| {
            let index = checkpoints[i];
            let Operation::Checkpoint { hash } = &self.operations[index] else {
                return false;
            };
            *hash != self.hash_at(index)
        });
        let wrong = is_wrong.iter().position(|is_wrong| *is_wrong)?;
        Some(checkpoints[wrong] + 1)
    }

    /// The last operation, if it is a transaction of its own
    pub(crate) fn last_single_operation(&self) -> Option<&Operation> {
        let last = self.operations.last()?;
        (self.starts.last() == Some(&(self.len() - 1))).then_some(last)
    }

    /// Remove operations from the end. The revision must be a boundary.
    pub(crate) fn truncate(&mut self, revision: usize) {
        debug_assert!(self.is_boundary(revision));
        self.operations.truncate(revision);
        self.raw.split_off(&revision);
        let count = self.starts.partition_point(|start| *start < revision);
        self.starts.truncate(count);
        let count = self.checkpoints.partition_point(|index| *index < revision);
        self.checkpoints.truncate(count);
        let count = self.snapshots.partition_point(|index| *index < revision);
        self.snapshots.truncate(count);
        let count = self.unknown.partition_point(|index| *index < revision);
        self.unknown.truncate(count);
    }

    /// A copy of whole transactions
    pub(crate) fn part(&self, range: Range<usize>) -> Journal {
        debug_assert!(self.is_boundary(range.start) && self.is_boundary(range.end));
        let within = |indexes: &[usize]| {
            let first = indexes.partition_point(|index| *index < range.start);
            let last = indexes.partition_point(|index| *index < range.end);
            let indexes = indexes[first..last].iter();
            indexes.map(|index| index - range.start).collect()
        };
        let raw = self.raw.range(range.clone());
        Journal {
            operations: self.operations[range.clone()].to_vec(),
            raw: raw.map(|(i, b)| (i - range.start, b.clone())).collect(),
            starts: within(&self.starts),
            checkpoints: within(&self.checkpoints),
            snapshots: within(&self.snapshots),
            unknown: within(&self.unknown),
        }
    }

    /// Without the checkpoints, for putting the operations somewhere else
    pub(crate) fn without_checkpoints(self) -> Journal {
        if self.checkpoints.is_empty() {
            return self;
        }
        let mut result = Journal::new();
        for transaction in self.transactions() {
            if !is_checkpoint(&self.operations[transaction.start]) {
                result.append(self.part(transaction));
            }
        }
        result
    }

    pub(crate) fn append(&mut self, other: Journal) {
        let offset = self.len();
        self.operations.extend(other.operations);
        self.starts.extend(other.starts.iter().map(|i| i + offset));
        let checkpoints = other.checkpoints.iter();
        self.checkpoints.extend(checkpoints.map(|i| i + offset));
        let snapshots = other.snapshots.iter();
        self.snapshots.extend(snapshots.map(|i| i + offset));
        self.unknown
            .extend(other.unknown.iter().map(|i| i + offset));
        self.raw
            .extend(other.raw.into_iter().map(|(i, bytes)| (i + offset, bytes)));
    }

    /// Replace an operation with another edit, a transaction with one of the same length, or an operation between
    /// transactions with a snapshot
    pub(crate) fn replace(&mut self, index: usize, operation: Operation) {
        debug_assert_eq!(
            is_checkpoint(&self.operations[index]),
            is_checkpoint(&operation)
        );
        if matches!(operation, Operation::Snapshot { .. })
            && let Err(i) = self.snapshots.binary_search(&index)
        {
            self.snapshots.insert(i, index);
        }
        self.raw.remove(&index);
        self.operations[index] = operation;
    }
}
