//! Saving variables of a program to a file, to look at them later, with [`save!`](crate::save!):
//!
//! ```
//! # let folder = std::env::temp_dir().join(format!("binc-save-{}", std::process::id()));
//! # std::fs::create_dir_all(&folder)?;
//! # let path = folder.join("debug.binc");
//! # let (step, weights) = (1, vec![0.5f32, 0.25]);
//! binc::save!(&path, step, weights)?;
//! binc::save!(&path, "after the first step"; step, rate = 0.1)?;
//! # std::fs::remove_dir_all(&folder)?;
//! # Ok::<(), binc::error::Error>(())
//! ```
//!
//! `docs/saving-variables.md` says what is in the file, and how this behaves. It is the same in all languages.
//!
//! What can be saved has the trait [`Save`]. For types of an application, [`impl_save!`](crate::impl_save!) implements it, and
//! [`AsDebug`] is for everything else. It isn't available for web pages, which have no files.

use crate::array::{Array, Data, ElementType, byte_length};
use crate::attributes::{AttributeValue, Image};
use crate::document::Document;
use crate::error::{Error, InvalidOperation, Problem};
use crate::journal::Journal;
use crate::name_dictionary::NameDictionary;
use crate::node_id::{NodeId, ROOT};
use crate::node_store::FIRST_ALIAS;
use crate::operation::{Operation, TransactionInfo};
use crate::packed::Compression;
use crate::source::Reference;
use crate::text::Text;
use crate::time::Time;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::{self, Debug, Display, Write as _};
use std::fs::{self, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The `binc.type` of a file with saved variables
pub const DOCUMENT_TYPE: &str = "urn:uuid:5b0e7c52-7d1c-4b53-9d5e-3f7a1f0c8a46";

/// After so many nodes in one call, the rest is left out
pub const MOST_NODES: usize = 10_000;

const DEEPEST: usize = 20;

/// A map with more keys than this has a node for each. Names of attributes stay in a document for ever.
const MOST_NAMES: usize = 100;

/// The longest text that is made with `Debug`, in bytes
const LONGEST_TEXT: usize = 10_000;

/// How long to wait for another program that has the file open
const WAIT: Duration = Duration::from_secs(2);

/// Arrays with fewer bytes are not worth compressing
const SMALL: usize = 32;

/// Add variables to a file, to look at them later. They are saved with their names, the time, and the line of the program:
///
/// ```no_run
/// # fn main() -> Result<(), binc::error::Error> {
/// # let (step, loss, weights) = (1, 0.5, vec![1.0f32]);
/// binc::save!("debug.binc", step, loss, weights)?;
/// // With a label, which is followed by a semicolon, and another name
/// binc::save!("debug.binc", "after the first step"; step, rate = 0.1, weights.len())?;
/// # Ok(())
/// # }
/// ```
///
/// Each use adds a node. The file is complete after it, and others can add to it at the same time. An error is always one of the
/// file, and never because of a value. What can be saved has the trait [`Save`](crate::save::Save), and
/// [`impl_save!`](crate::impl_save!) is for structs and enums.
#[macro_export]
macro_rules! save {
    (@ $path:expr, $label:expr, [$($done:tt)*]) => {
        $crate::save::add($path, $label, file!(), line!(), &[$($done)*])
    };
    (@ $path:expr, $label:expr, [$($done:tt)*] $name:ident = $value:expr $(, $($rest:tt)*)?) => {
        $crate::save!(@ $path, $label,
            [$($done)* ($crate::save::name_of(stringify!($name)), &$value as &dyn $crate::save::Save),] $($($rest)*)?)
    };
    (@ $path:expr, $label:expr, [$($done:tt)*] $value:literal $(, $($rest:tt)*)?) => {
        compile_error!("a value needs a name, such as `rate = 0.1`, and a label is followed by a semicolon")
    };
    (@ $path:expr, $label:expr, [$($done:tt)*] $value:expr $(, $($rest:tt)*)?) => {
        $crate::save!(@ $path, $label,
            [$($done)* ($crate::save::name_of(stringify!($value)), &$value as &dyn $crate::save::Save),] $($($rest)*)?)
    };
    ($path:expr $(,)?) => {
        $crate::save!(@ $path, None, [])
    };
    ($path:expr, $label:expr; $($variables:tt)*) => {
        $crate::save!(@ $path, Some(&$label as &dyn ::std::fmt::Display), [] $($variables)*)
    };
    ($path:expr, $($variables:tt)*) => {
        $crate::save!(@ $path, None, [] $($variables)*)
    };
}

/// Implement [`Save`](crate::save::Save) for types of an application, so that [`save!`](crate::save!) can save them.
///
/// A struct is saved with the fields that are listed, whose types have to implement it as well. Types without a list, such as
/// enums, are saved as the text that `Debug` makes.
///
/// ```
/// #[derive(Debug)]
/// enum State { Waiting, Running(u32) }
/// struct Job { id: u64, state: State, sizes: Vec<f32> }
/// struct Meters(f64);
///
/// binc::impl_save!(State);
/// binc::impl_save!(Job { id, state, sizes });
/// binc::impl_save!(Meters { 0 });
/// ```
///
/// A type with parameters needs an implementation by hand, see [`Save`](crate::save::Save).
#[macro_export]
macro_rules! impl_save {
    ($type:ty { $($field:tt),* $(,)? }) => {
        impl $crate::save::Save for $type {
            fn save(&self, to: $crate::save::Slot<'_>) {
                to.parts($crate::save::type_name_of(stringify!($type)), |_parts| {
                    $(_parts.add($crate::save::name_of(stringify!($field)), &self.$field);)*
                });
            }
        }
    };
    ($($type:ty),+ $(,)?) => {
        $(impl $crate::save::Save for $type {
            fn save(&self, to: $crate::save::Slot<'_>) {
                $crate::save::Save::save(&$crate::save::AsDebug(self), to);
            }
        })+
    };
}

/// What [`save!`](crate::save!) can save.
///
/// Usually, [`impl_save!`](crate::impl_save!) implements it. By hand, it looks like this:
///
/// ```
/// use binc::save::{AsDebug, Save, Slot};
///
/// struct Pair<T> { first: T, second: T, started: std::time::Instant }
///
/// impl<T: Save> Save for Pair<T> {
///     fn save(&self, to: Slot<'_>) {
///         to.parts("Pair", |parts| {
///             parts.add("first", &self.first);
///             parts.add("second", &self.second);
///             parts.add("started", &AsDebug(&self.started));
///         });
///     }
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be saved",
    note = "for a type of your own, use `binc::impl_save!({Self} {{ field, field }})`, or `binc::impl_save!({Self})` to save what `Debug` makes of it",
    note = "for others, save `binc::save::AsDebug(&value)`"
)]
pub trait Save {
    /// Write this to its place in the file, with one of the methods of [`Slot`]
    fn save(&self, to: Slot<'_>);

    /// The text, if this is nothing else. Maps with such keys have names for their values.
    #[doc(hidden)]
    fn as_text(&self) -> Option<&str> {
        None
    }

    /// Add all of these to an array. Returns false if they can't be in one.
    #[doc(hidden)]
    fn to_elements(_items: &[Self], _to: &mut Elements) -> bool
    where
        Self: Sized,
    {
        false
    }
}

/// Saves something as the text that `Debug` makes of it, for types that don't have [`Save`]
pub struct AsDebug<T>(pub T);

impl<T: Debug> Save for AsDebug<T> {
    fn save(&self, to: Slot<'_>) {
        to.value(debug_text(&self.0));
    }
}

/// Where a value is saved: a variable, a field, or something in a list. One of the methods has to be called, or there is nothing.
pub struct Slot<'a> {
    entry: &'a mut Entry,
    parent: NodeId,
    /// The index of the next node in the parent
    index: &'a mut usize,
    name: &'a str,
    /// Everything in a list has a node, and a simple value is an attribute of that
    is_item: bool,
    depth: usize,
    /// The address of something that several others can share
    address: Option<*const ()>,
}

impl<'a> Slot<'a> {
    /// Something simple, which is an attribute
    pub fn value(mut self, value: impl Into<AttributeValue>) {
        let (node, name) = self.attribute();
        let value = match value.into() {
            // What these mean is only in the document that they come from
            AttributeValue::Reference(reference) => reference.to_string().into(),
            AttributeValue::Text(text) => Text::from(&*text.to_string()).into(),
            value => value,
        };
        self.entry.set(node, name, value);
    }

    /// The node and the name of the attribute for something simple
    fn attribute(&mut self) -> (NodeId, &'a str) {
        match self.is_item {
            true => {
                self.entry.left -= 1;
                let (node, _) = self.add_node("item");
                (node, "value")
            }
            false => (self.parent, self.name),
        }
    }

    /// Something with parts that have names, such as a struct. `kind` is the name of its type.
    pub fn parts(self, kind: &str, add: impl FnOnce(&mut Parts<'_>)) {
        let depth = self.depth;
        if let Some((node, entry)) = self.open(kind) {
            add(&mut Parts {
                entry,
                node,
                index: 0,
                depth,
            });
        }
    }

    /// A list of other things, with a name for each, which can be empty
    pub fn items<N: AsRef<str>, V: Save>(
        self,
        kind: &str,
        items: impl IntoIterator<Item = (N, V)>,
    ) {
        let depth = self.depth + 1;
        let Some((parent, entry)) = self.open(kind) else {
            return;
        };
        let mut index = 0;
        for (name, value) in items {
            let is_full = entry.left == 0;
            let mut slot = Slot {
                entry,
                parent,
                index: &mut index,
                name: if is_full { "…" } else { name.as_ref() },
                is_item: true,
                depth,
                address: None,
            };
            if is_full {
                slot.add_node("more");
                return;
            }
            value.save(slot);
        }
    }

    /// Nothing, such as `None`
    pub fn nothing(self) {
        self.open("None");
    }

    /// Add a node for something with parts, unless there are too many
    fn open<'b>(mut self, kind: &str) -> Option<(NodeId, &'b mut Entry)>
    where
        Self: 'b,
    {
        if self.entry.left == 0 || self.depth > DEEPEST {
            self.add_node("more");
            return None;
        }
        self.entry.left -= 1;
        let added = self.add_node(kind);
        if let Some(address) = self.address {
            self.entry.seen.insert(address, added);
        }
        Some((added.0, self.entry))
    }

    /// Returns the node and its type
    fn add_node(&mut self, kind: &str) -> (NodeId, usize) {
        let kind = match kind {
            "" => 0,
            kind => self.entry.types.id(kind) + 1,
        };
        let node = self
            .entry
            .add_node(self.parent, *self.index, kind, self.name);
        *self.index += 1;
        (node, kind)
    }

    /// Something that others may share. The second time, and if it contains itself, there is only a reference to the first one.
    fn shared<T: Save + ?Sized>(mut self, address: *const (), value: &T) {
        match self.entry.seen.get(&address) {
            Some((first, kind)) if self.entry.left > 0 => {
                let (first, kind) = (*first, *kind);
                self.entry.left -= 1;
                let node = self
                    .entry
                    .add_node(self.parent, *self.index, kind, self.name);
                *self.index += 1;
                self.entry.set(node, "same", Reference::here(first).into());
            }
            _ => {
                self.address = Some(address);
                value.save(self);
            }
        }
    }

    /// Numbers in several slices, which are one after the other, or else a list
    fn list<T: Save>(self, kind: &str, slices: &[&[T]]) {
        let length = slices.iter().map(|slice| slice.len()).sum();
        let mut elements = Elements::default();
        if slices
            .iter()
            .all(|slice| T::to_elements(slice, &mut elements))
            && let Some(element) = elements.element
        {
            let size = [&[length], &elements.size[..]].concat();
            if size.len() == 1 && element == ElementType::U8 {
                return self.value(elements.bytes);
            }
            if elements.bytes.len() < SMALL && byte_length(element, &size).is_ok() {
                return self.small_array(element, size, elements.bytes);
            }
            if let Ok(array) = Array::from_bytes(element, &size, &elements.bytes) {
                return self.value(array);
            }
        }
        // Without the memory for the numbers, while there is more to save
        drop(elements);
        self.items(
            kind,
            slices.iter().copied().flatten().map(|value| ("", value)),
        );
    }

    /// Without the work that is only worth it for larger ones
    fn small_array(mut self, element: ElementType, size: Vec<usize>, bytes: Vec<u8>) {
        let (node, name) = self.attribute();
        let attribute = self.entry.attributes.id(name);
        let data = Data {
            compression: Compression::None,
            bytes: bytes.into(),
        };
        self.entry.operations.push(Operation::SetArray {
            node,
            attribute,
            element,
            size,
            data,
        });
    }

    /// Something with a key for each value
    fn map<'k, K, V>(self, kind: &str, mut entries: Vec<(&'k K, &V)>, is_sorted: bool)
    where
        K: Save + Debug + 'k,
        V: Save,
    {
        let has_names = entries.len() <= MOST_NAMES;
        let has_names = has_names
            && (entries.iter()).all(|(key, _)| key.as_text().is_some_and(|key| !key.is_empty()));
        if has_names {
            if !is_sorted {
                entries.sort_by(|(a, _), (b, _)| a.as_text().cmp(&b.as_text()));
            }
            return self.parts(kind, |parts| {
                for (key, value) in entries {
                    parts.add(key.as_text().unwrap_or_default(), value);
                }
            });
        }
        let name = |key: &'k K| match key.as_text() {
            Some(key) => Cow::Borrowed(key),
            None => Cow::Owned(debug_text(key)),
        };
        if is_sorted || entries.len() > MOST_NODES {
            return self.items(kind, entries.into_iter().map(|(k, v)| (name(k), v)));
        }
        let mut entries: Vec<_> = entries.into_iter().map(|(k, v)| (name(k), v)).collect();
        // So that numbers are in their order
        entries.sort_by(|(a, _), (b, _)| (a.len(), a).cmp(&(b.len(), b)));
        self.items(kind, entries);
    }
}

/// The parts of something, see [`Slot::parts`]
pub struct Parts<'a> {
    entry: &'a mut Entry,
    node: NodeId,
    index: usize,
    depth: usize,
}

impl Parts<'_> {
    pub fn add(&mut self, name: &str, value: &(impl Save + ?Sized)) {
        value.save(Slot {
            entry: self.entry,
            parent: self.node,
            index: &mut self.index,
            name,
            is_item: false,
            depth: self.depth + 1,
            address: None,
        });
    }
}

/// Numbers that may become an array
#[doc(hidden)]
#[derive(Default)]
pub struct Elements {
    element: Option<ElementType>,
    /// Without the first dimension
    size: Vec<usize>,
    /// How many dimensions there are around the next numbers, apart from the first one
    level: usize,
    bytes: Vec<u8>,
}

impl Elements {
    /// Add numbers as they are in files
    fn add<const N: usize>(
        &mut self,
        element: ElementType,
        numbers: impl ExactSizeIterator<Item = [u8; N]>,
    ) -> bool {
        self.element = Some(element);
        let start = self.bytes.len();
        // Faster than adding one after the other
        self.bytes.resize(start + numbers.len() * N, 0);
        let (to, _) = self.bytes[start..].as_chunks_mut::<N>();
        for (to, number) in to.iter_mut().zip(numbers) {
            *to = number;
        }
        true
    }

    /// Add a dimension while the function adds what is in it
    fn nested(&mut self, f: impl FnOnce(&mut Elements) -> bool) -> bool {
        self.level += 1;
        let result = f(self);
        self.level -= 1;
        result
    }

    /// All rows need to have the same length
    fn has_length(&mut self, length: usize) -> bool {
        match self.size.get(self.level - 1) {
            Some(size) => *size == length,
            None => {
                self.size.push(length);
                true
            }
        }
    }
}

/// Names that are used in a call. Their ids are only known when the file is locked.
#[derive(Default)]
struct Names {
    ids: HashMap<String, usize>,
    names: Vec<String>,
}

impl Names {
    fn id(&mut self, name: &str) -> usize {
        if let Some(id) = self.ids.get(name) {
            return *id;
        }
        let id = self.names.len();
        self.ids.insert(name.to_string(), id);
        self.names.push(name.to_string());
        id
    }

    /// Their ids in the file. Those that are new are defined.
    fn ids_in(
        &self,
        known: &mut NameDictionary,
        first: usize,
        operations: &mut Vec<Operation>,
        define: impl Fn(usize, String) -> Operation,
    ) -> Vec<usize> {
        let id = |name: &String| {
            known.get_index(name).unwrap_or_else(|| {
                let id = known.next_id(first);
                known.insert(id, name);
                operations.push(define(id, name.clone()));
                id
            })
        };
        self.names.iter().map(id).collect()
    }
}

/// The variables of one call as operations. This is made before the file is locked, and can take long, so nodes, types and
/// attributes have ids that only count here.
struct Entry {
    operations: Vec<Operation>,
    types: Names,
    attributes: Names,
    nodes: usize,
    /// How many more nodes there can be
    left: usize,
    /// What was saved as a node, and others share: its address, its node and its type
    seen: HashMap<*const (), (NodeId, usize)>,
}

impl Entry {
    fn new(label: &str, place: String, time: u64, variables: &[(&str, &dyn Save)]) -> Entry {
        let mut entry = Entry {
            operations: vec![],
            types: Names::default(),
            attributes: Names::default(),
            nodes: 0,
            left: MOST_NODES,
            seen: HashMap::new(),
        };
        let kind = entry.types.id("saved") + 1;
        // The index is set later
        let node = entry.add_node(ROOT, 0, kind, label);
        if let Some(time) = Time::moment(time as i64) {
            entry.set(node, "saved.time", time.into());
        }
        entry.set(node, "saved.place", place.into());
        let mut parts = Parts {
            entry: &mut entry,
            node,
            index: 0,
            depth: 0,
        };
        for (name, value) in variables {
            parts.add(name, *value);
        }
        entry
    }

    fn add_node(&mut self, parent: NodeId, index: usize, kind: usize, name: &str) -> NodeId {
        self.nodes += 1;
        let id = NodeId::new(self.nodes);
        self.operations.push(Operation::AddNode {
            id,
            node_type: kind,
            parent,
            index_in_parent: index,
        });
        if !name.is_empty() {
            let name = name.to_string();
            self.operations.push(Operation::SetName { node: id, name });
        }
        id
    }

    fn set(&mut self, node: NodeId, name: &str, value: AttributeValue) {
        let attribute = self.attributes.id(name);
        let operation = Operation::SetAttribute {
            node,
            attribute,
            value,
        };
        // Arrays are compressed here, and not while the file is locked
        self.operations.push(operation.into_stored());
    }

    /// The bytes to add to a file
    fn encode(mut self, known: &mut Known, time: u64) -> Result<Vec<u8>, Error> {
        if known.last_node + self.nodes >= FIRST_ALIAS {
            let id = known.last_node + self.nodes;
            return Err(InvalidOperation::IdOutOfRange(id).into());
        }
        let mut bytes = vec![];
        let mut first = vec![];
        if known.end == 0 {
            bytes.extend(HEADER);
            let (id, name) = (0, Document::TYPE_ATTRIBUTE.to_string());
            known.attributes.insert(id, &name);
            first.push(Operation::DefineAttributeName { id, name });
            first.push(Operation::SetAttribute {
                node: ROOT,
                attribute: id,
                value: DOCUMENT_TYPE.into(),
            });
        }
        let types = self
            .types
            .ids_in(&mut known.types, 1, &mut first, |id, name| {
                Operation::DefineTypeName { id, name }
            });
        let attributes =
            (self.attributes).ids_in(&mut known.attributes, 0, &mut first, |id, name| {
                Operation::DefineAttributeName { id, name }
            });
        if let Some(Operation::AddNode {
            index_in_parent, ..
        }) = self.operations.first_mut()
        {
            *index_in_parent = known.entries;
        }

        let info = TransactionInfo::default().at(time);
        let count = first.len() + self.operations.len();
        Operation::Transaction { count, info }.encode_to(&mut bytes);
        first.iter().for_each(|o| o.encode_to(&mut bytes));
        for mut operation in self.operations {
            use crate::alias::IdKind::*;
            operation.for_each_id(|kind, _, id| match kind {
                Node if *id > 0 => *id += known.last_node,
                Type if *id > 0 => *id = types[*id - 1],
                Attribute => *id = attributes[*id],
                _ => {}
            });
            operation.encode_to(&mut bytes);
        }
        known.last_node += self.nodes;
        known.entries += 1;
        Ok(bytes)
    }
}

/// The start of every file
const HEADER: [u8; Journal::HEADER_LENGTH] = *b"binc\0\0\0\x01";

/// How much of the end is compared, to find out if something was only added
const TAIL: usize = 64;

/// What a file was like when it was last read or written
#[derive(Clone, PartialEq)]
struct Stamp {
    /// Of the file itself, because another one can have the same path later
    id: (u64, u64),
    length: u64,
    time: Option<SystemTime>,
}

impl Stamp {
    fn of(metadata: &Metadata) -> Stamp {
        Stamp {
            id: id_of(metadata),
            length: metadata.len(),
            time: metadata.modified().ok(),
        }
    }
}

#[cfg(unix)]
fn id_of(metadata: &Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

#[cfg(not(unix))]
fn id_of(_metadata: &Metadata) -> (u64, u64) {
    (0, 0)
}

/// Everything about a file that is needed to add to it, which is not its contents
struct Known {
    types: NameDictionary,
    attributes: NameDictionary,
    last_node: usize,
    entries: usize,
    /// Where the next transaction goes. What comes after it was only written in part. 0 for a new file.
    end: u64,
    /// The last bytes before that
    tail: Vec<u8>,
    stamp: Stamp,
}

impl Known {
    fn read(file: &mut File, path: &Path, stamp: Stamp) -> Result<Known, Error> {
        let mut bytes = vec![];
        file.rewind()?;
        file.read_to_end(&mut bytes)?;
        let new = |stamp| Known {
            types: NameDictionary::default(),
            attributes: NameDictionary::default(),
            last_node: 0,
            entries: 0,
            end: 0,
            tail: vec![],
            stamp,
        };
        // Also if a program was interrupted while it made the file
        if bytes.len() < HEADER.len() && HEADER.starts_with(&bytes) {
            return Ok(new(stamp));
        }
        let loaded = Document::load(&mut &bytes[..])?;
        let document = loaded.document;
        let is_torn = match loaded.problem {
            None => false,
            Some(Problem::Torn) => true,
            Some(problem) => return Err(problem.into()),
        };
        let nodes = document.nodes;
        if nodes.string_attribute(ROOT, Document::TYPE_ATTRIBUTE) != Some(DOCUMENT_TYPE) {
            // The type is at the start of the first transaction
            let start = &bytes[..bytes.len().min(200)];
            let mut parts = start.windows(DOCUMENT_TYPE.len());
            if is_torn
                && document.journal.is_empty()
                && parts.any(|part| part == DOCUMENT_TYPE.as_bytes())
            {
                return Ok(new(stamp));
            }
            let text = format!(
                "{} is a document of another kind. Variables are only added to files that `save` has made.",
                path.display()
            );
            return Err(io::Error::new(io::ErrorKind::InvalidData, text).into());
        }
        if !nodes.is_complete() {
            return Err(Error::ReadOnly);
        }
        let end = match is_torn {
            true => document.journal.file_length(),
            false => bytes.len(),
        };
        Ok(Known {
            last_node: nodes.next_node_id().index() - 1,
            entries: nodes.find_roots().len(),
            types: nodes.type_names,
            attributes: nodes.attribute_names,
            end: end as u64,
            tail: tail_of(&bytes[..end]),
            stamp,
        })
    }

    /// Only read what was added, which other processes do all the time. `None` if the whole file has to be read.
    fn read_added(mut self, file: &mut File, stamp: Stamp) -> Option<Known> {
        if stamp.id != self.stamp.id || stamp.length <= self.end || self.end == 0 {
            return None;
        }
        let mut bytes = vec![];
        let start = self.end - self.tail.len() as u64;
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_to_end(&mut bytes).ok()?;
        let added = bytes.strip_prefix(&self.tail[..])?;
        let added = Journal::parse_operations(added).ok()?;
        for operation in added.operations() {
            match operation {
                Operation::Transaction { .. } | Operation::SetName { .. } => {}
                Operation::SetAttribute { node, .. } | Operation::SetArray { node, .. }
                    if !node.is_root() => {}
                Operation::DefineTypeName { id, name } => self.types.insert(*id, name),
                Operation::DefineAttributeName { id, name } => self.attributes.insert(*id, name),
                Operation::AddNode { id, parent, .. } => {
                    self.last_node = self.last_node.max(id.index());
                    self.entries += usize::from(parent.is_root());
                }
                _ => return None,
            }
        }
        self.end = start + bytes.len() as u64;
        self.tail = tail_of(&bytes);
        self.stamp = stamp;
        Some(self)
    }
}

fn tail_of(bytes: &[u8]) -> Vec<u8> {
    bytes[bytes.len().saturating_sub(TAIL)..].to_vec()
}

/// Adds to a file without keeping its contents in memory
struct Writer {
    path: PathBuf,
    /// The path that the program has asked for, and the number of the one that is used instead
    asked_for: PathBuf,
    number: usize,
    known: Option<Known>,
}

impl Writer {
    fn new(path: PathBuf) -> Writer {
        Writer {
            path: path.clone(),
            asked_for: path,
            number: 1,
            known: None,
        }
    }

    fn add(&mut self, entry: Entry, time: u64) -> Result<(), Error> {
        let mut file = self.open()?;
        let result = self.add_to(&mut file, entry, time);
        // Closing alone is not enough: a process that was just started may still have the file for a moment, and with it the lock
        let _ = file.unlock();
        result
    }

    fn add_to(&mut self, file: &mut File, entry: Entry, time: u64) -> Result<(), Error> {
        let stamp = Stamp::of(&file.metadata()?);
        // If anything fails, the file is read again the next time
        let known = match self.known.take() {
            Some(known) if known.stamp == stamp => Some(known),
            Some(known) => known.read_added(file, stamp.clone()),
            None => None,
        };
        let mut known = match known {
            Some(known) => known,
            None => Known::read(file, &self.path, stamp)?,
        };
        let bytes = entry.encode(&mut known, time)?;
        let end = known.end + bytes.len() as u64;
        let result = (file.seek(SeekFrom::Start(known.end)))
            .and_then(|_| file.write_all(&bytes))
            .and_then(|()| match known.stamp.length > end {
                true => file.set_len(end),
                false => Ok(()),
            });
        if let Err(e) = result {
            // The disk may be full. Leave the file as it was.
            let _ = file.set_len(known.end);
            return Err(e.into());
        }
        known.end = end;
        known.tail = tail_of(&bytes);
        known.stamp = Stamp::of(&file.metadata()?);
        self.known = Some(known);
        Ok(())
    }

    /// Open and lock the file, with the same lock as `binc-repo`. If another program keeps it open, such as an explorer, take
    /// another one: nothing should be lost only because somebody looks at it.
    fn open(&mut self) -> Result<File, Error> {
        let end = Instant::now() + WAIT;
        loop {
            let mut options = OpenOptions::new();
            let options = options.read(true).write(true).create(true).truncate(false);
            let file = options.open(&self.path)?;
            match file.try_lock() {
                Err(TryLockError::WouldBlock) => {}
                // Not every file system has locks
                Err(TryLockError::Error(_)) | Ok(()) => match is_current(&file, &self.path)? {
                    true => return Ok(file),
                    false => continue,
                },
            }
            drop(file);
            if Instant::now() < end {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            self.number += 1;
            let mut name = self.asked_for.file_stem().unwrap_or_default().to_owned();
            name.push(format!(" {}", self.number));
            if let Some(extension) = self.asked_for.extension() {
                name.push(".");
                name.push(extension);
            }
            let old = std::mem::replace(&mut self.path, self.asked_for.with_file_name(name));
            self.known = None;
            eprintln!(
                "{} is open in another program, so variables are saved in {}",
                old.display(),
                self.path.display()
            );
        }
    }
}

/// Whether the file is still the one at the path. Programs replace files when they save them, and what is added to the old one
/// would be lost.
fn is_current(file: &File, path: &Path) -> io::Result<bool> {
    if !cfg!(unix) {
        return Ok(true);
    }
    match fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        current => Ok(id_of(&current?) == id_of(&file.metadata()?)),
    }
}

/// One for each file, by the path without links
static WRITERS: Mutex<BTreeMap<PathBuf, Arc<Mutex<Writer>>>> = Mutex::new(BTreeMap::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The path without links and `..`, also if the file doesn't exist yet
fn canonical(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            let folder = match path.parent() {
                Some(folder) if !folder.as_os_str().is_empty() => folder,
                _ => Path::new("."),
            };
            Ok(fs::canonicalize(folder)?.join(name))
        }
        result => result,
    }
}

/// What `save!` calls
#[doc(hidden)]
pub fn add(
    path: impl AsRef<Path>,
    label: Option<&dyn Display>,
    file: &str,
    line: u32,
    variables: &[(&str, &dyn Save)],
) -> Result<(), Error> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let time = now.unwrap_or_default().as_millis() as u64;
    let path = canonical(path.as_ref())?;
    let file = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let label = label.map_or_else(|| file.to_string(), |label| label.to_string());
    // Before anything is locked: this can take long, and the code of an application may call `save!` as well
    let entry = Entry::new(&label, format!("{file}:{line}"), time, variables);
    let writer = {
        let mut writers = lock(&WRITERS);
        let writer = writers.entry(path);
        let writer = writer.or_insert_with_key(|path| Arc::new(Writer::new(path.clone()).into()));
        writer.clone()
    };
    lock(&writer).add(entry, time)
}

/// The name of a variable or a field, from the code
#[doc(hidden)]
pub fn name_of(code: &str) -> &str {
    code.strip_prefix("r#").unwrap_or(code)
}

/// The name of a type, without its module and its parameters
#[doc(hidden)]
pub fn type_name_of(code: &str) -> &str {
    let name = code.split('<').next().unwrap_or(code);
    name_of(name.rsplit("::").next().unwrap_or(name).trim())
}

/// The text that `Debug` makes, up to some length. That never fails.
fn debug_text(value: &(impl Debug + ?Sized)) -> String {
    struct Limited(String, bool);

    impl fmt::Write for Limited {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            let left = LONGEST_TEXT - self.0.len();
            self.1 = text.len() > left;
            self.0.push_str(&text[..text.floor_char_boundary(left)]);
            // So that the rest isn't even made
            if self.1 { Err(fmt::Error) } else { Ok(()) }
        }
    }

    let mut text = Limited(String::new(), false);
    if write!(text, "{value:?}").is_err() {
        text.0.push_str(if text.1 { "…" } else { "<Debug failed>" });
    }
    text.0
}

// What can be saved

macro_rules! simple {
    ($($type:ty),*) => {
        $(impl Save for $type {
            fn save(&self, to: Slot<'_>) {
                to.value(self.clone());
            }
        })*
    };
}

simple!(
    AttributeValue,
    uuid::Uuid,
    Time,
    Image,
    Array,
    Reference,
    Text
);

macro_rules! numbers {
    ($($type:ty as $stored:ty => $element:ident),*) => {
        $(impl Save for $type {
            fn save(&self, to: Slot<'_>) {
                to.value(*self as $stored);
            }

            fn to_elements(items: &[Self], to: &mut Elements) -> bool {
                to.add(ElementType::$element, items.iter().map(|n| (*n as $stored).to_be_bytes()))
            }
        })*
    };
}

numbers!(u8 as u8 => U8, u16 as u16 => U16, u32 as u32 => U32, u64 as u64 => U64, usize as u64 => U64,
    i8 as i8 => I8, i16 as i16 => I16, i32 as i32 => I32, i64 as i64 => I64, isize as i64 => I64,
    f32 as f32 => F32, f64 as f64 => F64);

/// As a text if they don't fit into 64 bits
macro_rules! large_numbers {
    ($($type:ty),*) => {
        $(impl Save for $type {
            fn save(&self, to: Slot<'_>) {
                match (i64::try_from(*self), u64::try_from(*self)) {
                    (Ok(number), _) => to.value(number),
                    (_, Ok(number)) => to.value(number),
                    _ => to.value(self.to_string()),
                }
            }
        })*
    };
}

large_numbers!(u128, i128);

impl Save for bool {
    fn save(&self, to: Slot<'_>) {
        to.value(*self);
    }

    fn to_elements(items: &[Self], to: &mut Elements) -> bool {
        to.add(ElementType::Bool, items.iter().map(|b| [u8::from(*b)]))
    }
}

impl Save for str {
    fn save(&self, to: Slot<'_>) {
        to.value(self);
    }

    fn as_text(&self) -> Option<&str> {
        Some(self)
    }
}

impl Save for String {
    fn save(&self, to: Slot<'_>) {
        to.value(&**self);
    }

    fn as_text(&self) -> Option<&str> {
        Some(self)
    }
}

impl Save for char {
    fn save(&self, to: Slot<'_>) {
        to.value(self.to_string());
    }
}

impl Save for Path {
    fn save(&self, to: Slot<'_>) {
        to.value(self.to_string_lossy().into_owned());
    }
}

impl Save for PathBuf {
    fn save(&self, to: Slot<'_>) {
        self.as_path().save(to);
    }
}

/// The format has milliseconds, so it is a text if it is more precise
impl Save for Duration {
    fn save(&self, to: Slot<'_>) {
        match i64::try_from(self.as_millis()) {
            Ok(ms) if self.subsec_nanos().is_multiple_of(1_000_000) => to.value(Time::length(ms)),
            _ => to.value(format!("{self:?}")),
        }
    }
}

impl Save for SystemTime {
    fn save(&self, to: Slot<'_>) {
        let ms = match self.duration_since(UNIX_EPOCH) {
            Ok(after) => i64::try_from(after.as_millis()).ok(),
            Err(before) => i64::try_from(before.duration().as_millis())
                .ok()
                .map(|n| -n),
        };
        match ms.and_then(Time::moment) {
            Some(time) => to.value(time),
            None => to.value(debug_text(self)),
        }
    }
}

impl<T: Save> Save for [T] {
    fn save(&self, to: Slot<'_>) {
        to.list("slice", &[self]);
    }
}

impl<T: Save, const N: usize> Save for [T; N] {
    fn save(&self, to: Slot<'_>) {
        to.list("array", &[self]);
    }

    fn to_elements(items: &[Self], to: &mut Elements) -> bool {
        to.nested(|to| to.has_length(N) && T::to_elements(items.as_flattened(), to))
    }
}

impl<T: Save> Save for Vec<T> {
    fn save(&self, to: Slot<'_>) {
        to.list("Vec", &[self]);
    }

    fn to_elements(items: &[Self], to: &mut Elements) -> bool {
        let mut rows = items.iter();
        to.nested(|to| rows.all(|row| to.has_length(row.len()) && T::to_elements(row, to)))
    }
}

impl<T: Save> Save for VecDeque<T> {
    fn save(&self, to: Slot<'_>) {
        let (first, second) = self.as_slices();
        to.list("VecDeque", &[first, second]);
    }
}

impl<T: Save, S> Save for HashSet<T, S> {
    fn save(&self, to: Slot<'_>) {
        to.items("HashSet", self.iter().map(|value| ("", value)));
    }
}

impl<T: Save> Save for BTreeSet<T> {
    fn save(&self, to: Slot<'_>) {
        to.items("BTreeSet", self.iter().map(|value| ("", value)));
    }
}

impl<K: Save + Debug, V: Save, S> Save for HashMap<K, V, S> {
    fn save(&self, to: Slot<'_>) {
        to.map("HashMap", self.iter().collect(), false);
    }
}

impl<K: Save + Debug, V: Save> Save for BTreeMap<K, V> {
    fn save(&self, to: Slot<'_>) {
        to.map("BTreeMap", self.iter().collect(), true);
    }
}

impl<T: Save> Save for Option<T> {
    fn save(&self, to: Slot<'_>) {
        match self {
            Some(value) => value.save(to),
            None => to.nothing(),
        }
    }
}

macro_rules! tuples {
    ($($type:ident $index:tt),*) => {
        impl<$($type: Save),*> Save for ($($type,)*) {
            fn save(&self, to: Slot<'_>) {
                to.parts("tuple", |parts| {
                    $(parts.add(stringify!($index), &self.$index);)*
                });
            }
        }
    };
}

tuples!(A 0);
tuples!(A 0, B 1);
tuples!(A 0, B 1, C 2);
tuples!(A 0, B 1, C 2, D 3);
tuples!(A 0, B 1, C 2, D 3, E 4);
tuples!(A 0, B 1, C 2, D 3, E 4, F 5);
tuples!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuples!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

macro_rules! pointers {
    ($($type:ty),*) => {
        $(impl<T: Save + ?Sized> Save for $type {
            fn save(&self, to: Slot<'_>) {
                (**self).save(to);
            }

            fn as_text(&self) -> Option<&str> {
                (**self).as_text()
            }
        })*
    };
}

pointers!(&T, &mut T, Box<T>);

impl<T: Save + ToOwned + ?Sized> Save for Cow<'_, T> {
    fn save(&self, to: Slot<'_>) {
        (**self).save(to);
    }

    fn as_text(&self) -> Option<&str> {
        (**self).as_text()
    }
}

macro_rules! shared_pointers {
    ($($type:ident),*) => {
        $(impl<T: Save + ?Sized> Save for $type<T> {
            fn save(&self, to: Slot<'_>) {
                match $type::strong_count(self) {
                    1 => (**self).save(to),
                    _ => to.shared($type::as_ptr(self).cast(), &**self),
                }
            }

            fn as_text(&self) -> Option<&str> {
                (**self).as_text()
            }
        })*
    };
}

shared_pointers!(Rc, Arc);

impl<T: Save + Copy> Save for Cell<T> {
    fn save(&self, to: Slot<'_>) {
        self.get().save(to);
    }
}

/// What is being changed at the moment can't be read, and waiting for it could take forever
const LOCKED: &str = "<locked>";

impl<T: Save + ?Sized> Save for RefCell<T> {
    fn save(&self, to: Slot<'_>) {
        match self.try_borrow() {
            Ok(value) => value.save(to),
            Err(_) => to.value(LOCKED),
        }
    }
}

macro_rules! locks {
    ($($type:ident $lock:ident),*) => {
        $(impl<T: Save + ?Sized> Save for $type<T> {
            fn save(&self, to: Slot<'_>) {
                match self.$lock() {
                    Ok(value) => value.save(to),
                    Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner().save(to),
                    Err(std::sync::TryLockError::WouldBlock) => to.value(LOCKED),
                }
            }
        })*
    };
}

locks!(Mutex try_lock, RwLock try_read);
