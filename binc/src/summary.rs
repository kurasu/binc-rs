//! What a document is, without building it. For lists of many documents (SP15).

use crate::document::Document;
use crate::journal::Journal;
use crate::operation::{Operation, OperationIds, TransactionInfo};
use crate::parallel::in_parallel;
use crate::readwrite::ReadExt;
use crate::text::Field;
use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{self, BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;
use uuid::Uuid;

/// Operations with more bytes than this are skipped, except for the ids at their start
const LARGEST: u64 = 2000;

/// The attributes that tell what a document is, as they are now
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// `binc.id` (SP4)
    pub id: Option<Uuid>,
    /// `binc.type` (SP7), unless it has more than about 2000 bytes
    pub document_type: Option<String>,
    pub last_change: LastChange,
}

/// The last transaction of a document (SP26). Checkpoints and snapshots don't count, but are part of the revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct LastChange {
    /// The number of operations in the document
    pub revision: u64,
    /// Empty if it isn't known
    pub author: String,
    /// In milliseconds since 1970, or 0 if it isn't known
    pub time: u64,
}

impl LastChange {
    /// The same as in the summary of the file
    pub fn of(journal: &Journal) -> LastChange {
        let mut end = journal.len();
        let mut change = LastChange {
            revision: end as u64,
            ..LastChange::default()
        };
        while end > 0 {
            let start = journal.previous_boundary(end);
            match &journal.operations()[start] {
                Operation::Checkpoint { .. } | Operation::Snapshot { .. } => end = start,
                Operation::Transaction { info, .. } => {
                    change.set_info(info.author.clone(), info.time);
                    break;
                }
                _ => break,
            }
        }
        change
    }

    fn set_info(&mut self, author: String, time: u64) {
        // Too long for a list
        self.author = Some(author)
            .filter(|a| a.len() as u64 <= LARGEST / 2)
            .unwrap_or_default();
        self.time = time;
    }
}

/// Knows its position without asking the system for it. `BufReader` asks for it each time, which is for every operation.
struct Counted<R> {
    inner: R,
    position: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl<R: Seek> Seek for Counted<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        if to != SeekFrom::Current(0) {
            self.position = self.inner.seek(to)?;
        }
        Ok(self.position)
    }
}

/// Something in an operation that matters here
enum Change {
    Name(usize, Option<String>),
    /// An attribute of the root. `None` if it is something else, or too long.
    Value(usize, Option<Value>),
    /// The start, how many bytes to remove, and what to insert there
    Splice(usize, usize, usize, String),
}

enum Value {
    Text(String),
    Id(Uuid),
}

impl Summary {
    /// Find these attributes by going from operation to operation. Returns `None` if this is not a binc file. If the
    /// file is damaged, this can be something else than what `Document::load` finds.
    pub fn read<R: Read + Seek>(mut r: R) -> io::Result<Option<Summary>> {
        let end = r.seek(SeekFrom::End(0))?;
        r.rewind()?;
        let mut r = BufReader::new(Counted {
            inner: r,
            position: 0,
        });
        let mut header = [0; 4];
        match r.read_exact(&mut header) {
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(None),
            result => result?,
        }
        if u32::from_be_bytes(header) != Journal::CONTAINER_ID {
            return Ok(None);
        }
        let mut finder = Finder::default();
        if r.read_u32().ok() == Some(Journal::CONTAINER_VERSION) {
            match finder.read(&mut r, end) {
                // The end is missing, or doesn't make sense
                Err(e) if matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::InvalidData) => {
                }
                result => result?,
            }
        }
        Ok(Some(finder.finish()))
    }
}

#[derive(Default)]
struct Finder {
    id_key: Option<usize>,
    type_key: Option<usize>,
    /// Those of the root, because their names can come later
    values: HashMap<usize, Value>,
    last_change: LastChange,
}

impl Finder {
    fn read<R: Read + Seek>(&mut self, r: &mut BufReader<R>, end: u64) -> io::Result<()> {
        // A transaction counts only if it is complete
        let mut left = 0;
        let mut changes = vec![];
        let mut count = 0;
        let mut info = None;
        while r.stream_position()? < end {
            let operation = r.read_varint_flipped()?;
            let size = r.read_varint()?;
            let next = r.stream_position()?.checked_add(size);
            if next.is_none_or(|next| next > end) {
                return Ok(());
            }
            count += 1;
            if left == 0 {
                let is_change =
                    !matches!(operation, OperationIds::CHECKPOINT | OperationIds::SNAPSHOT);
                info = is_change.then(TransactionInfo::default);
            }
            if operation == OperationIds::TRANSACTION {
                let mut start = r.take(size);
                left = start.read_varint()?;
                info = Some(TransactionInfo::read_without_message(&mut start)?);
                changes.clear();
            } else {
                changes.extend(read_change(r, operation, size)?);
                left = left.saturating_sub(1);
            }
            let position = r.stream_position()?;
            let skipped = next.unwrap_or(end) - position;
            r.seek_relative(i64::try_from(skipped).map_err(io::Error::other)?)?;
            if left == 0 {
                changes.drain(..).for_each(|change| self.apply(change));
                self.last_change.revision = count;
                if let Some(info) = info.take() {
                    self.last_change.set_info(info.author, info.time);
                }
            }
        }
        Ok(())
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::Name(key, name) => {
                let attributes = [
                    (&mut self.id_key, Document::ID_ATTRIBUTE),
                    (&mut self.type_key, Document::TYPE_ATTRIBUTE),
                ];
                for (place, attribute) in attributes {
                    if name.as_deref() == Some(attribute) {
                        *place = Some(key);
                    } else if *place == Some(key) {
                        *place = None;
                    }
                }
            }
            Change::Value(key, Some(value)) => _ = self.values.insert(key, value),
            Change::Value(key, None) => _ = self.values.remove(&key),
            Change::Splice(key, start, remove, insert) => {
                if let Some(Value::Text(value)) = self.values.get_mut(&key)
                    && value.get(start..start.saturating_add(remove)).is_some()
                {
                    value.replace_range(start..start + remove, &insert);
                }
            }
        }
    }

    fn finish(mut self) -> Summary {
        let mut value = |key: Option<usize>| key.and_then(|key| self.values.remove(&key));
        Summary {
            id: match value(self.id_key) {
                Some(Value::Id(id)) => Some(id),
                _ => None,
            },
            document_type: match value(self.type_key) {
                Some(Value::Text(text)) => Some(text),
                _ => None,
            },
            last_change: self.last_change,
        }
    }
}

/// An edit of a range. Text from another node isn't known here, and nobody makes the type of a document like that, so then there
/// is none.
fn read_text_change<R: Read>(r: &mut R, operation: u64, size: u64) -> io::Result<Option<Change>> {
    let mut start = r.take(size.min(LARGEST));
    let key = |r: &mut io::Take<&mut R>| -> io::Result<Option<usize>> {
        let is_root = r.read_id()?.is_root();
        Ok(match Field::from_number(r.read_varint()?) {
            Field::Attribute(id) if is_root => Some(id),
            _ => None,
        })
    };
    let first = key(&mut start)?;
    if operation == OperationIds::MOVE_TEXT {
        let (from, length) = (start.read_length()?, start.read_length()?);
        let to = key(&mut start)?;
        return Ok(match (first, to) {
            (_, Some(to)) => Some(Change::Value(to, None)),
            (Some(key), None) => Some(Change::Splice(key, from, length, String::new())),
            (None, None) => None,
        });
    }
    let Some(key) = first else {
        return Ok(None);
    };
    start.read_varint()?;
    let (from, remove) = (start.read_length()?, start.read_length()?);
    // One that is too long for a list is not known any more
    Ok(Some(match size <= LARGEST {
        true => Change::Splice(key, from, remove, start.read_string()?),
        false => Change::Value(key, None),
    }))
}

fn read_change<R: Read>(r: &mut R, operation: u64, size: u64) -> io::Result<Option<Change>> {
    if matches!(
        operation,
        OperationIds::SPLICE_TEXT | OperationIds::MOVE_TEXT
    ) {
        return read_text_change(r, operation, size);
    }
    let is_value = matches!(
        operation,
        OperationIds::SET_BOOL
            | OperationIds::SET_STRING
            | OperationIds::REMOVE_ATTRIBUTE
            | OperationIds::SET_UUID..=OperationIds::SET_FLOAT64
            | OperationIds::SET_BINARY..=OperationIds::SET_ARRAY
            | OperationIds::SET_TIME
            | OperationIds::SET_REFERENCE
            | OperationIds::SET_TEXT
    );
    let is_name = operation == OperationIds::DEFINE_ATTRIBUTE_NAME;
    if !is_value && !is_name {
        return Ok(None);
    }
    let mut start = r.take(size);
    if is_value && !start.read_id()?.is_root() {
        return Ok(None);
    }
    let key = start.read_length()?;
    let has_text = is_name || operation == OperationIds::SET_STRING;
    let text = match has_text && size <= LARGEST {
        true => Some(start.read_string()?),
        false => None,
    };
    Ok(Some(match is_name {
        true => Change::Name(key, text),
        false if operation == OperationIds::SET_UUID => {
            let mut id = [0; 16];
            start.read_exact(&mut id)?;
            Change::Value(key, Some(Value::Id(Uuid::from_bytes(id))))
        }
        false => Change::Value(key, text.map(Value::Text)),
    }))
}

/// Files are read only once for as long as they don't change. This can be used by several threads.
#[derive(Default)]
pub struct Summaries(Mutex<HashMap<PathBuf, Known>>);

struct Known {
    size: u64,
    time: Option<SystemTime>,
    summary: Option<Summary>,
}

/// Then everything is forgotten, because files that are gone would stay in the memory for ever
const MAX_KNOWN: usize = 100_000;

impl Summaries {
    /// The summaries of files, or `None` for those that are no documents. Fails for files that can't be read.
    pub fn get(&self, files: &[(PathBuf, Metadata)]) -> Vec<io::Result<Option<Summary>>> {
        let lock = || self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut results: Vec<Option<io::Result<Option<Summary>>>> = {
            let known = lock();
            let find = |(path, metadata): &(PathBuf, Metadata)| {
                let known = known.get(path)?;
                let is_same =
                    (known.size, known.time) == (metadata.len(), metadata.modified().ok());
                is_same.then(|| Ok(known.summary.clone()))
            };
            files.iter().map(find).collect()
        };
        let missing: Vec<usize> = (0..files.len()).filter(|i| results[*i].is_none()).collect();
        let found = in_parallel(missing.len(), |i| {
            Summary::read(File::open(&files[missing[i]].0)?)
        });
        let mut known = lock();
        if known.len() + missing.len() > MAX_KNOWN {
            known.clear();
        }
        for (index, result) in missing.into_iter().zip(found) {
            let (path, metadata) = &files[index];
            // Without a time, a change could be missed
            if let (Ok(summary), Ok(time)) = (&result, metadata.modified()) {
                // The metadata is older than what was read, so a change in between is found the next time
                let new = Known {
                    size: metadata.len(),
                    time: Some(time),
                    summary: summary.clone(),
                };
                known.insert(path.clone(), new);
            }
            results[index] = Some(result);
        }
        results.into_iter().map(|r| r.unwrap_or(Ok(None))).collect()
    }
}
