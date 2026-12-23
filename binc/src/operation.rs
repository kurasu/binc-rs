use crate::alias::IdKind;
use crate::array::{Array, Data, ElementType, MAX_ARRAY_SIZE, MAX_DIMENSIONS, Splice, byte_length};
use crate::attributes::{AttributeValue, Image, attribute_type};
use crate::comments::{Comment, CommentId};
use crate::error::InvalidOperation;
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::packed::Compression;
use crate::parallel::in_parallel;
use crate::readwrite::{ReadExt, WriteExt};
use crate::source::{Reference, Source};
use crate::time::{Time, TimeKind};
use std::fmt::{Debug, Display, Formatter};
use std::io;
use std::io::{Read, Write};
use uuid::Uuid;

pub(crate) struct OperationIds;

#[allow(dead_code)]
impl OperationIds {
    // v1
    pub const ADD_NODE: u64 = 0x01;
    pub const REMOVE_NODE: u64 = 0x02;
    pub const MOVE_NODE: u64 = 0x03;
    pub const SET_TYPE: u64 = 0x04;
    pub const DEFINE_TYPE_NAME: u64 = 0x05;
    pub const SET_NAME: u64 = 0x06;
    pub const DEFINE_ATTRIBUTE_NAME: u64 = 0x07;
    pub const SET_BOOL: u64 = 0x08;
    pub const SET_STRING: u64 = 0x09;
    /// SP2
    pub const REMOVE_ATTRIBUTE: u64 = 0x0A;

    // work in progress
    pub const DEFINE_TAG_NAME: u64 = 0x14;

    pub const ADD_TAG: u64 = 0x18;
    pub const REMOVE_TAG: u64 = 0x19;

    /// SP17
    pub const SET_SOURCE: u64 = 0x21;

    pub const SET_UUID: u64 = 0x42;
    pub const SET_UINT8: u64 = 0x43;
    pub const SET_UINT16: u64 = 0x44;
    pub const SET_UINT24: u64 = 0x45;
    pub const SET_UINT32: u64 = 0x46;
    pub const SET_UINT64: u64 = 0x47;
    pub const SET_INT8: u64 = 0x48;
    pub const SET_INT16: u64 = 0x49;
    pub const SET_INT24: u64 = 0x4A;
    pub const SET_INT32: u64 = 0x4B;
    pub const SET_INT64: u64 = 0x4C;
    pub const SET_FLOAT16: u64 = 0x4D;
    pub const SET_FLOAT32: u64 = 0x4E;
    pub const SET_FLOAT64: u64 = 0x4F;

    // SP10
    pub const SET_BINARY: u64 = 80;
    pub const SET_IMAGE: u64 = 81;
    pub const SET_ARRAY: u64 = 82;
    pub const UPDATE_ARRAY: u64 = 83;
    pub const SPLICE_ARRAY: u64 = 84;

    // SP16
    pub const SET_TIME: u64 = 85;

    // SP17
    pub const SET_REFERENCE: u64 = 86;

    pub const SET_BOOL_ARRAY: u64 = 0x60;
    pub const SET_STRING_ARRAY: u64 = 0x61;
    pub const SET_UUID_ARRAY: u64 = 0x62;
    pub const SET_UINT8_ARRAY: u64 = 0x63;
    pub const SET_UINT16_ARRAY: u64 = 0x64;
    pub const SET_UINT24_ARRAY: u64 = 0x65;
    pub const SET_UINT32_ARRAY: u64 = 0x66;
    pub const SET_UINT64_ARRAY: u64 = 0x67;
    pub const SET_INT8_ARRAY: u64 = 0x68;
    pub const SET_INT16_ARRAY: u64 = 0x69;
    pub const SET_INT24_ARRAY: u64 = 0x6A;
    pub const SET_INT32_ARRAY: u64 = 0x6B;
    pub const SET_INT64_ARRAY: u64 = 0x6C;
    pub const SET_FLOAT16_ARRAY: u64 = 0x6D;
    pub const SET_FLOAT32_ARRAY: u64 = 0x6E;
    pub const SET_FLOAT64_ARRAY: u64 = 0x6F;

    // Informational (SP8)
    pub const TRANSACTION: u64 = 160;
    pub const CHECKPOINT: u64 = 161;
    pub const SNAPSHOT: u64 = 162;
    // SP14
    pub const ADD_COMMENT: u64 = 163;
    pub const SET_COMMENT_TEXT: u64 = 164;
    pub const RESOLVE_COMMENT: u64 = 165;
    pub const REMOVE_COMMENT: u64 = 166;
}

/// A reader may ignore an unknown operation with one of these ids: it doesn't change the document (SP8)
pub(crate) fn is_informational(operation_id: u64) -> bool {
    (160..=191).contains(&operation_id)
}

/// The largest number that has one byte as a varint
const ONE_BYTE: u8 = 204;

/// Who made a change, when, and why (SP1)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransactionInfo {
    /// Lets a client recognise its own change after a lost connection
    pub id: Option<Uuid>,
    /// Milliseconds since 1970-01-01 UTC, or 0 if unknown
    pub time: u64,
    pub author: String,
    pub message: String,
}

impl TransactionInfo {
    fn read<R: Read>(r: &mut R) -> io::Result<TransactionInfo> {
        let id = match r.read_bytes()?.as_slice() {
            [] => None,
            bytes => Some(Uuid::from_slice(bytes).map_err(|_| {
                let message = format!("Expected 0 or 16 bytes, got {}", bytes.len());
                io::Error::new(io::ErrorKind::InvalidData, message)
            })?),
        };
        Ok(TransactionInfo {
            id,
            time: r.read_varint()?,
            author: r.read_string()?,
            message: r.read_string()?,
        })
    }

    fn write<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_bytes(self.id.as_ref().map_or(&[], |id| id.as_bytes()))?;
        w.write_varint(self.time)?;
        w.write_string(&self.author)?;
        w.write_string(&self.message)
    }
}

/// The author and the message, as far as there are any
impl Display for TransactionInfo {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match (self.author.as_str(), self.message.as_str()) {
            ("", "") => Ok(()),
            ("", message) => write!(f, "'{message}'"),
            (author, "") => write!(f, "by '{author}'"),
            (author, message) => write!(f, "by '{author}': '{message}'"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Operation {
    /// Add a new node to the document tree with a given parent and index
    AddNode {
        id: NodeId,
        node_type: usize,
        parent: NodeId,
        index_in_parent: usize,
    },

    /// Move a node to a new parent. The index is the position of the node after the move, so it is
    /// counted without the node itself when the parent stays the same.
    MoveNode {
        id: NodeId,
        new_parent: NodeId,
        index_in_new_parent: usize,
    },

    /// Remove a node from the document tree
    RemoveNode { id: NodeId },

    /// Set the type-id for a node
    SetType { node: NodeId, type_id: usize },

    /// Defines a user-readable name for a type
    DefineTypeName { id: usize, name: String },

    /// Set the name of a node
    SetName { node: NodeId, name: String },

    /// Defines a user-readable name for an attribute id
    DefineAttributeName { id: usize, name: String },

    /// Set an attribute on a node
    SetAttribute {
        node: NodeId,
        attribute: usize,
        value: AttributeValue,
    },

    /// Defines a user-readable name for a tag id
    DefineTagName { id: usize, name: String },

    /// Add another document that this one uses, or change its name and address (SP17)
    SetSource { id: usize, source: Source },

    /// Remove an attribute from a node, if it has it (SP2)
    RemoveAttribute { node: NodeId, attribute: usize },

    /// Set a tag on a node, unless it has it already
    SetTag { node: NodeId, tag: usize },

    /// Remove a tag from a node
    RemoveTag { node: NodeId, tag: usize },

    /// The start of a transaction, which consists of the next `count` operations (SP1).
    Transaction { count: usize, info: TransactionInfo },

    /// The hash of the operations since the last checkpoint, which includes that one (SP12). It is only allowed
    /// between transactions.
    Checkpoint { hash: [u8; 32] },

    /// A version of the document that somebody may want to come back to, such as when it was saved (SP13). It is
    /// only allowed between transactions.
    Snapshot { info: TransactionInfo },

    /// Add a comment to a node (SP14). A program that doesn't know the operations for comments may ignore them,
    /// because the nodes stay the same.
    AddComment {
        id: CommentId,
        node: NodeId,
        /// The comment that this one answers
        parent: Option<CommentId>,
        /// Milliseconds since 1970-01-01 UTC, or 0 if unknown
        time: u64,
        author: String,
        text: String,
    },

    /// Change the text of a comment (SP14)
    SetCommentText {
        id: CommentId,
        time: u64,
        text: String,
    },

    /// Mark a comment as settled, or open it again (SP14)
    ResolveComment { id: CommentId, is_resolved: bool },

    /// Mark a comment as removed, or restore it (SP14)
    RemoveComment { id: CommentId, is_removed: bool },

    /// Set an attribute to an array (SP10). `Transaction` makes this from `SetAttribute`.
    SetArray {
        node: NodeId,
        attribute: usize,
        element: ElementType,
        size: Vec<usize>,
        data: Data,
    },

    /// Replace the elements in a range of an array (SP10)
    UpdateArray {
        node: NodeId,
        attribute: usize,
        element: ElementType,
        start: Vec<usize>,
        size: Vec<usize>,
        data: Data,
    },

    /// Remove and insert elements along one dimension of an array (SP10)
    SpliceArray {
        node: NodeId,
        attribute: usize,
        element: ElementType,
        splice: Splice,
    },

    /// Unknown change type. Since the size is known, the data can be read and written without knowing the type
    UnknownOperation { operation: u64, data: Vec<u8> },
}

/// Old files have unsigned 24-bit values, with a length in front, unlike the other fixed-width values
fn read_3_bytes<T: Read>(r: &mut T) -> io::Result<[u8; 3]> {
    r.read_bytes()?.try_into().map_err(|data: Vec<u8>| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected 3 bytes, got {}", data.len()),
        )
    })
}

fn invalid_data(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

fn read_element_type(r: &mut &[u8]) -> io::Result<ElementType> {
    let element = ElementType::from_number(r.read_varint()?);
    element.ok_or_else(|| invalid_data("unknown type of elements"))
}

fn read_dimensions(r: &mut &[u8]) -> io::Result<usize> {
    let count = r.read_length()?;
    match count {
        1..=MAX_DIMENSIONS => Ok(count),
        _ => Err(invalid_data("an array has 1 to 8 dimensions")),
    }
}

fn read_data(r: &mut &[u8]) -> io::Result<Data> {
    let compression = Compression::from_number(r.read_varint()?);
    let compression = compression.ok_or_else(|| invalid_data("unknown compression"))?;
    let bytes = r.read_bytes()?.into();
    Ok(Data { compression, bytes })
}

/// A size or a position in an array. Those that are valid, but don't fit into the memory of a small computer, are
/// not an error in the file.
fn read_size(r: &mut &[u8]) -> io::Result<usize> {
    let size = r.read_varint()?;
    if size > MAX_ARRAY_SIZE {
        return Err(invalid_data("an array can't have 2^63 elements or more"));
    }
    usize::try_from(size).map_err(|_| io::ErrorKind::FileTooLarge.into())
}

fn read_comment_id(r: &mut &[u8]) -> io::Result<CommentId> {
    r.read_length().map(CommentId::new)
}

/// Unlike the value of an attribute, this can only be 0 or 1
fn read_flag(r: &mut &[u8]) -> io::Result<bool> {
    match r.read_u8()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid_data("expected 0 or 1")),
    }
}

fn write_data<T: Write>(w: &mut T, data: &Data) -> io::Result<()> {
    w.write_varint(data.compression.number())?;
    w.write_bytes(&data.bytes)
}

fn array_mut(
    nodes: &mut NodeStore,
    node: NodeId,
    attribute: usize,
) -> Result<&mut Array, InvalidOperation> {
    nodes.check_id(attribute)?;
    match nodes.node_mut(node)?.attributes.get_mut(attribute) {
        Some(AttributeValue::Array(array)) => Ok(array),
        _ => Err(InvalidOperation::NotAnArray),
    }
}

impl Operation {
    /// As it is in a file, where an array is in its own operation
    pub(crate) fn into_stored(self) -> Operation {
        match self {
            Operation::SetAttribute {
                node,
                attribute,
                value: AttributeValue::Array(array),
            } => Operation::SetArray {
                node,
                attribute,
                element: array.element(),
                size: array.size().to_vec(),
                data: Data::pack(&array),
            },
            other => other,
        }
    }

    /// Apply the operation if it is valid, and otherwise leave the nodes as they were
    pub(crate) fn apply(&self, nodes: &mut NodeStore) -> Result<(), InvalidOperation> {
        match self {
            Operation::AddNode {
                id,
                node_type,
                parent,
                index_in_parent,
            } => nodes.add(*id, *node_type, *parent, *index_in_parent)?,
            Operation::RemoveNode { id } => nodes.remove(*id)?,
            Operation::MoveNode {
                id,
                new_parent,
                index_in_new_parent,
            } => nodes.move_node(*id, *new_parent, *index_in_new_parent)?,
            Operation::SetType { node, type_id } => {
                nodes.check_id(*type_id)?;
                nodes.node_mut(*node)?.set_type(*type_id);
            }
            Operation::SetName { node, name } => nodes.node_mut(*node)?.set_name(name),
            Operation::DefineTypeName { id, name } => nodes.define_name(IdKind::Type, *id, name)?,
            Operation::DefineAttributeName { id, name } => {
                nodes.define_name(IdKind::Attribute, *id, name)?;
            }
            Operation::DefineTagName { id, name } => nodes.define_name(IdKind::Tag, *id, name)?,
            Operation::SetSource { id, source } => nodes.set_source(*id, source)?,
            Operation::RemoveAttribute { node, attribute } => {
                nodes.check_id(*attribute)?;
                nodes.node_mut(*node)?.attributes.remove(*attribute);
            }
            Operation::SetTag { node, tag } => {
                nodes.check_id(*tag)?;
                nodes.node_mut(*node)?.set_tag(*tag);
            }
            Operation::RemoveTag { node, tag } => {
                nodes.check_id(*tag)?;
                nodes.node_mut(*node)?.clear_tag(*tag);
            }
            Operation::SetAttribute {
                node,
                attribute,
                value,
            } => {
                nodes.check_id(*attribute)?;
                if let AttributeValue::Reference(reference) = value {
                    nodes.check_reference(reference)?;
                }
                nodes
                    .node_mut(*node)?
                    .set_attribute(*attribute, value.clone());
            }
            Operation::SetArray {
                node,
                attribute,
                element,
                size,
                data,
            } => {
                nodes.check_id(*attribute)?;
                let limit = nodes.max_array_size;
                let node = nodes.node_mut(*node)?;
                if Array::zeros(*element, size)?.byte_length() > limit {
                    return Err(InvalidOperation::TooLarge);
                }
                let array = Array::from_data(*element, size, data)?;
                node.set_attribute(*attribute, AttributeValue::Array(array));
            }
            Operation::UpdateArray {
                node,
                attribute,
                element,
                start,
                size,
                data,
            } => array_mut(nodes, *node, *attribute)?.update(*element, start, size, data)?,
            Operation::SpliceArray {
                node,
                attribute,
                element,
                splice,
            } => {
                let limit = nodes.max_array_size;
                array_mut(nodes, *node, *attribute)?.splice(*element, splice, limit)?
            }
            Operation::AddComment {
                id,
                node,
                parent,
                time,
                author,
                text,
            } => nodes.add_comment(Comment {
                id: *id,
                node: *node,
                parent: *parent,
                time: *time,
                author: author.clone(),
                text: text.clone(),
                edited: 0,
                is_resolved: false,
                is_removed: false,
            })?,
            Operation::SetCommentText { id, time, text } => {
                let comment = nodes.comment_mut(*id)?;
                comment.text.clone_from(text);
                comment.edited = *time;
            }
            Operation::ResolveComment { id, is_resolved } => {
                nodes.comment_mut(*id)?.is_resolved = *is_resolved;
            }
            Operation::RemoveComment { id, is_removed } => {
                nodes.comment_mut(*id)?.is_removed = *is_removed;
            }
            Operation::Transaction { .. }
            | Operation::Checkpoint { .. }
            | Operation::Snapshot { .. } => {}
            Operation::UnknownOperation { operation, .. } => {
                if !is_informational(*operation) {
                    nodes.set_incomplete();
                }
            }
        }
        Ok(())
    }

    /// Call a function for every id, with its kind, and whether it is that of something new. An id that is
    /// new comes last.
    pub(crate) fn for_each_id(&mut self, mut f: impl FnMut(IdKind, bool, &mut usize)) {
        match self {
            Operation::AddNode {
                id,
                node_type,
                parent,
                ..
            } => {
                f(IdKind::Type, false, node_type);
                f(IdKind::Node, false, &mut parent.id);
                f(IdKind::Node, true, &mut id.id);
            }
            Operation::MoveNode { id, new_parent, .. } => {
                f(IdKind::Node, false, &mut id.id);
                f(IdKind::Node, false, &mut new_parent.id);
            }
            Operation::RemoveNode { id } => f(IdKind::Node, false, &mut id.id),
            Operation::SetType { node, type_id } => {
                f(IdKind::Node, false, &mut node.id);
                f(IdKind::Type, false, type_id);
            }
            Operation::SetName { node, .. } => f(IdKind::Node, false, &mut node.id),
            Operation::AddComment {
                id, node, parent, ..
            } => {
                f(IdKind::Node, false, &mut node.id);
                if let Some(parent) = parent {
                    f(IdKind::Comment, false, &mut parent.id);
                }
                f(IdKind::Comment, true, &mut id.id);
            }
            Operation::SetCommentText { id, .. }
            | Operation::ResolveComment { id, .. }
            | Operation::RemoveComment { id, .. } => f(IdKind::Comment, false, &mut id.id),
            Operation::SetAttribute {
                node,
                attribute,
                value: AttributeValue::Reference(reference),
            } => {
                f(IdKind::Node, false, &mut node.id);
                f(IdKind::Attribute, false, attribute);
                // A node of a source has an id from there
                match &mut reference.source {
                    Some(source) => f(IdKind::Source, false, source),
                    None => f(IdKind::Node, false, &mut reference.node.id),
                }
            }
            Operation::SetAttribute {
                node, attribute, ..
            }
            | Operation::SetArray {
                node, attribute, ..
            }
            | Operation::UpdateArray {
                node, attribute, ..
            }
            | Operation::SpliceArray {
                node, attribute, ..
            } => {
                f(IdKind::Node, false, &mut node.id);
                f(IdKind::Attribute, false, attribute);
            }
            Operation::RemoveAttribute { node, attribute } => {
                f(IdKind::Node, false, &mut node.id);
                f(IdKind::Attribute, false, attribute);
            }
            Operation::SetTag { node, tag } | Operation::RemoveTag { node, tag } => {
                f(IdKind::Node, false, &mut node.id);
                f(IdKind::Tag, false, tag);
            }
            Operation::DefineTypeName { id, .. } => f(IdKind::Type, true, id),
            Operation::DefineAttributeName { id, .. } => f(IdKind::Attribute, true, id),
            Operation::DefineTagName { id, .. } => f(IdKind::Tag, true, id),
            Operation::SetSource { id, .. } => f(IdKind::Source, true, id),
            Operation::Transaction { .. }
            | Operation::Checkpoint { .. }
            | Operation::Snapshot { .. }
            | Operation::UnknownOperation { .. } => {}
        }
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![];
        self.encode_to(&mut bytes);
        bytes
    }

    /// Add the encoded operation to the end
    pub(crate) fn encode_to(&self, bytes: &mut Vec<u8>) {
        let result = bytes.write_varint_flipped(self.operation_id()); // Flipped for better resiliency
        let start = bytes.len();
        // Most operations are so short that their size has one byte
        bytes.push(0);
        let result = result.and_then(|()| self.write_content(bytes));
        result.expect("writing to memory can't fail");
        let mut size = vec![];
        let length = bytes.len() - start - 1;
        match u8::try_from(length) {
            Ok(length @ ..=ONE_BYTE) => bytes[start] = length,
            _ => {
                size.write_length(length)
                    .expect("writing to memory can't fail");
                bytes.splice(start..start + 1, size);
            }
        }
    }

    /// Unpack the elements of an update before it is applied, if that is useful. The result does the same.
    fn unpacked(&self) -> Option<Operation> {
        match self {
            Operation::UpdateArray {
                node,
                attribute,
                element,
                start,
                size,
                data,
            } => {
                let data = data.unpacked(*element, byte_length(*element, size).ok()?)?;
                Some(Operation::UpdateArray {
                    node: *node,
                    attribute: *attribute,
                    element: *element,
                    start: start.clone(),
                    size: size.clone(),
                    data,
                })
            }
            _ => None,
        }
    }

    /// Apply operations in order. If one is invalid, this returns its index and the reason, and those before it
    /// have been applied.
    ///
    /// Unpacking the elements of arrays takes most of the time, and doesn't depend on the nodes, so it is done
    /// before that, on several processor cores.
    pub(crate) fn apply_all(
        operations: &[Operation],
        nodes: &mut NodeStore,
    ) -> Result<(), (usize, InvalidOperation)> {
        /// How many updates are unpacked at the same time
        const BATCH: usize = 256;
        let is_update = |o: &Operation| matches!(o, Operation::UpdateArray { .. });
        let mut start = 0;
        while start < operations.len() {
            let mut updates = operations[start..].iter().enumerate();
            let updates = updates
                .by_ref()
                .filter(|(_, o)| is_update(o))
                .map(|(i, _)| start + i);
            let mut updates: Vec<_> = updates.take(BATCH + 1).collect();
            // Up to the first update that isn't in this batch
            let end = match updates.len() > BATCH {
                true => updates.pop().unwrap_or(start),
                false => operations.len(),
            };
            let unpacked = in_parallel(updates.len(), |i| operations[updates[i]].unpacked());
            let mut unpacked = updates.iter().zip(unpacked).peekable();
            let batch = operations[start..end].iter().enumerate();
            for (index, operation) in batch.map(|(i, o)| (start + i, o)) {
                let update = unpacked.next_if(|(i, _)| **i == index);
                let update = update.and_then(|(_, update)| update);
                let operation = update.as_ref().unwrap_or(operation);
                operation.apply(nodes).map_err(|reason| (index, reason))?;
            }
            start = end;
        }
        Ok(())
    }

    /// Whether this is an edit that an application can make
    pub(crate) fn is_edit(&self) -> bool {
        !matches!(
            self,
            Operation::Transaction { .. }
                | Operation::Checkpoint { .. }
                | Operation::Snapshot { .. }
                | Operation::UnknownOperation { .. }
        )
    }

    /// Whether this may change the document. That includes an operation that this version doesn't know.
    pub(crate) fn is_change(&self) -> bool {
        match self {
            Operation::UnknownOperation { operation, .. } => !is_informational(*operation),
            operation => operation.is_edit(),
        }
    }

    /// Whether this is an edit that is not frozen (SP9). It is read from old files, but applications can't make it.
    pub(crate) fn is_only_read(&self) -> bool {
        use AttributeValue::U24;
        matches!(self, Operation::SetAttribute { value: U24(_), .. })
    }

    pub fn read<T: Read>(r: &mut T) -> io::Result<Operation> {
        let (operation, content) = Self::read_frame(r)?;
        Self::read_content(operation, &content)
    }

    /// Read the id and the content of an operation, without parsing the content
    pub(crate) fn read_frame<T: Read>(r: &mut T) -> io::Result<(u64, Vec<u8>)> {
        let operation = r.read_varint_flipped()?;
        let size = r.read_length()?;
        Ok((operation, r.read_vec(size)?))
    }

    /// Like `read_frame`, without copying the content. Moves the start of the bytes to the next operation.
    pub(crate) fn split_frame<'a>(bytes: &mut &'a [u8]) -> io::Result<(u64, &'a [u8])> {
        let operation = bytes.read_varint_flipped()?;
        let size = bytes.read_length()?;
        let split = bytes.split_at_checked(size);
        let (content, rest) = split.ok_or(io::ErrorKind::UnexpectedEof)?;
        *bytes = rest;
        Ok((operation, content))
    }

    /// Parse the content of an operation. Fields can't extend past the declared size of the
    /// operation. Bytes after the known fields are ignored, so that a later version of the format
    /// can add fields to an existing operation.
    pub(crate) fn read_content(operation: u64, mut content: &[u8]) -> io::Result<Operation> {
        Self::read_fields(operation, &mut content)
    }

    /// The ids of all operations that this version knows
    pub fn known_ids() -> impl Iterator<Item = u64> {
        // Every known one has at least one field
        let is_known = |id: &u64| Self::read_content(*id, &[]).is_err();
        (0..256).filter(is_known)
    }

    /// Encode an operation that replaces another one of the same kind, and keep the fields that a later
    /// version may have added to the original
    pub(crate) fn encode_like(&self, mut original: &[u8]) -> io::Result<Vec<u8>> {
        let (id, content) = Self::read_frame(&mut original)?;
        let r = &mut content.as_slice();
        Self::read_fields(id, r)?;
        // An old one may get another id
        let id = self.operation_id();
        let mut new_content = vec![];
        self.write_content(&mut new_content)?;
        new_content.extend_from_slice(r);
        let mut bytes = vec![];
        bytes.write_varint_flipped(id)?;
        bytes.write_bytes(&new_content)?;
        Ok(bytes)
    }

    /// Whether an encoded operation has bytes after the known fields
    pub(crate) fn has_more_fields(mut bytes: &[u8]) -> bool {
        let Ok((id, mut content)) = Self::split_frame(&mut bytes) else {
            return false;
        };
        Self::read_fields(id, &mut content).is_ok() && !content.is_empty()
    }

    /// Leaves the bytes after the known fields
    fn read_fields(operation: u64, r: &mut &[u8]) -> io::Result<Operation> {
        match operation {
            OperationIds::ADD_NODE => {
                let id = r.read_id()?;
                let node_type = r.read_length()?;
                let parent = r.read_id()?;
                let index_in_parent = r.read_length()?;
                Ok(Operation::AddNode {
                    id,
                    node_type,
                    parent,
                    index_in_parent,
                })
            }
            OperationIds::REMOVE_NODE => {
                let node = r.read_id()?;
                Ok(Operation::RemoveNode { id: node })
            }
            OperationIds::MOVE_NODE => {
                let id = r.read_id()?;
                let new_parent = r.read_id()?;
                let index_in_new_parent = r.read_length()?;
                Ok(Operation::MoveNode {
                    id,
                    new_parent,
                    index_in_new_parent,
                })
            }
            OperationIds::SNAPSHOT => Ok(Operation::Snapshot {
                info: TransactionInfo::read(r)?,
            }),
            OperationIds::TRANSACTION => Ok(Operation::Transaction {
                count: r.read_length()?,
                info: TransactionInfo::read(r)?,
            }),
            OperationIds::CHECKPOINT => {
                let mut hash = [0; 32];
                r.read_exact(&mut hash)?;
                Ok(Operation::Checkpoint { hash })
            }
            OperationIds::SET_STRING => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_string()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::String(value),
                })
            }
            OperationIds::SET_BOOL => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_u8()? != 0;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::Bool(value),
                })
            }
            OperationIds::SET_UUID => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_uuid()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::Uuid(value),
                })
            }
            OperationIds::SET_UINT8 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_u8()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::U8(value),
                })
            }
            OperationIds::SET_UINT16 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_u16()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::U16(value),
                })
            }
            OperationIds::SET_UINT24 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = read_3_bytes(r)?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::U24(value),
                })
            }
            OperationIds::SET_UINT32 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_u32()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::U32(value),
                })
            }
            OperationIds::SET_UINT64 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_u64()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::U64(value),
                })
            }
            OperationIds::SET_INT8 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_i8()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::I8(value),
                })
            }
            OperationIds::SET_INT16 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_i16()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::I16(value),
                })
            }
            OperationIds::SET_INT24 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let mut value = [0; 3];
                r.read_exact(&mut value)?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::I24(value),
                })
            }
            OperationIds::SET_INT32 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_i32()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::I32(value),
                })
            }
            OperationIds::SET_INT64 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_i64()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::I64(value),
                })
            }
            OperationIds::SET_FLOAT32 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_f32()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::F32(value),
                })
            }
            OperationIds::SET_FLOAT64 => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = r.read_f64()?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::F64(value),
                })
            }
            OperationIds::SET_BINARY => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let value = AttributeValue::Binary(r.read_bytes()?.into());
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value,
                })
            }
            OperationIds::SET_IMAGE => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let format = r.read_varint()?;
                let data = r.read_bytes()?.into();
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::Image(Image { format, data }),
                })
            }
            OperationIds::SET_TIME => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let kind = TimeKind::from_number(r.read_varint()?);
                let value = r.read_i64()?;
                let time = Time::new(kind, value, &r.read_string()?);
                let time = time.ok_or_else(|| invalid_data("not a valid time"))?;
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::Time(time),
                })
            }
            OperationIds::SET_REFERENCE => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let source = r.read_length()?;
                let reference = Reference {
                    source: (source != 0).then_some(source),
                    node: r.read_id()?,
                    name: r.read_string()?,
                };
                Ok(Operation::SetAttribute {
                    node,
                    attribute,
                    value: AttributeValue::Reference(reference),
                })
            }
            OperationIds::SET_ARRAY => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let element = read_element_type(r)?;
                let count = read_dimensions(r)?;
                let size = (0..count).map(|_| read_size(r));
                let size = size.collect::<io::Result<_>>()?;
                let data = read_data(r)?;
                Ok(Operation::SetArray {
                    node,
                    attribute,
                    element,
                    size,
                    data,
                })
            }
            OperationIds::UPDATE_ARRAY => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let element = read_element_type(r)?;
                let (mut start, mut size) = (vec![], vec![]);
                for _ in 0..read_dimensions(r)? {
                    start.push(read_size(r)?);
                    size.push(read_size(r)?);
                }
                let data = read_data(r)?;
                Ok(Operation::UpdateArray {
                    node,
                    attribute,
                    element,
                    start,
                    size,
                    data,
                })
            }
            OperationIds::SPLICE_ARRAY => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                let element = read_element_type(r)?;
                let splice = Splice {
                    axis: r.read_length()?,
                    start: read_size(r)?,
                    remove: read_size(r)?,
                    insert: read_size(r)?,
                    data: read_data(r)?,
                };
                Ok(Operation::SpliceArray {
                    node,
                    attribute,
                    element,
                    splice,
                })
            }
            OperationIds::SET_NAME => {
                let node = r.read_id()?;
                let name = r.read_string()?;
                Ok(Operation::SetName { node, name })
            }
            OperationIds::SET_TYPE => {
                let node = r.read_id()?;
                let type_id = r.read_length()?;
                Ok(Operation::SetType { node, type_id })
            }
            OperationIds::DEFINE_TYPE_NAME => {
                let id = r.read_length()?;
                let name = r.read_string()?;
                Ok(Operation::DefineTypeName { id, name })
            }
            OperationIds::DEFINE_ATTRIBUTE_NAME => {
                let id = r.read_length()?;
                let name = r.read_string()?;
                Ok(Operation::DefineAttributeName { id, name })
            }
            OperationIds::DEFINE_TAG_NAME => {
                let id = r.read_length()?;
                let name = r.read_string()?;
                Ok(Operation::DefineTagName { id, name })
            }
            OperationIds::SET_SOURCE => Ok(Operation::SetSource {
                id: r.read_length()?,
                source: Source {
                    document: r.read_uuid()?,
                    name: r.read_string()?,
                    address: r.read_string()?,
                },
            }),
            OperationIds::ADD_COMMENT => {
                let id = read_comment_id(r)?;
                let node = r.read_id()?;
                let parent = read_comment_id(r)?;
                Ok(Operation::AddComment {
                    id,
                    node,
                    parent: (parent.index() != 0).then_some(parent),
                    time: r.read_varint()?,
                    author: r.read_string()?,
                    text: r.read_string()?,
                })
            }
            OperationIds::SET_COMMENT_TEXT => Ok(Operation::SetCommentText {
                id: read_comment_id(r)?,
                time: r.read_varint()?,
                text: r.read_string()?,
            }),
            OperationIds::RESOLVE_COMMENT => Ok(Operation::ResolveComment {
                id: read_comment_id(r)?,
                is_resolved: read_flag(r)?,
            }),
            OperationIds::REMOVE_COMMENT => Ok(Operation::RemoveComment {
                id: read_comment_id(r)?,
                is_removed: read_flag(r)?,
            }),
            OperationIds::ADD_TAG => {
                let node = r.read_id()?;
                let tag = r.read_length()?;
                Ok(Operation::SetTag { node, tag })
            }
            OperationIds::REMOVE_ATTRIBUTE => {
                let node = r.read_id()?;
                let attribute = r.read_length()?;
                Ok(Operation::RemoveAttribute { node, attribute })
            }
            OperationIds::REMOVE_TAG => {
                let node = r.read_id()?;
                let tag = r.read_length()?;
                Ok(Operation::RemoveTag { node, tag })
            }
            _ => Ok(Operation::UnknownOperation {
                operation,
                data: std::mem::take(r).to_vec(),
            }),
        }
    }

    pub fn write<T: Write>(&self, w: &mut T) -> io::Result<()> {
        w.write_all(&self.encode())
    }

    fn write_content<T: Write>(&self, w: &mut T) -> io::Result<()> {
        match self {
            Operation::SetAttribute {
                value: AttributeValue::Array(_),
                ..
            } => self.clone().into_stored().write_content(w),
            Operation::SetArray {
                node,
                attribute,
                element,
                size,
                data,
            } => {
                w.write_id(node)?;
                w.write_length(*attribute)?;
                w.write_varint(element.number())?;
                w.write_length(size.len())?;
                size.iter().try_for_each(|n| w.write_length(*n))?;
                write_data(w, data)
            }
            Operation::UpdateArray {
                node,
                attribute,
                element,
                start,
                size,
                data,
            } => {
                w.write_id(node)?;
                w.write_length(*attribute)?;
                w.write_varint(element.number())?;
                w.write_length(size.len())?;
                for (start, size) in start.iter().zip(size) {
                    w.write_length(*start)?;
                    w.write_length(*size)?;
                }
                write_data(w, data)
            }
            Operation::SpliceArray {
                node,
                attribute,
                element,
                splice,
            } => {
                w.write_id(node)?;
                w.write_length(*attribute)?;
                w.write_varint(element.number())?;
                w.write_length(splice.axis)?;
                w.write_length(splice.start)?;
                w.write_length(splice.remove)?;
                w.write_length(splice.insert)?;
                write_data(w, &splice.data)
            }
            Operation::AddNode {
                id,
                node_type,
                parent,
                index_in_parent,
            } => {
                w.write_id(id)?;
                w.write_length(*node_type)?;
                w.write_id(parent)?;
                w.write_length(*index_in_parent)
            }
            Operation::MoveNode {
                id,
                new_parent,
                index_in_new_parent,
            } => {
                w.write_id(id)?;
                w.write_id(new_parent)?;
                w.write_length(*index_in_new_parent)
            }
            Operation::RemoveNode { id } => w.write_id(id),
            Operation::Snapshot { info } => info.write(w),
            Operation::Transaction { count, info } => {
                w.write_length(*count)?;
                info.write(w)
            }
            Operation::Checkpoint { hash } => w.write_all(hash),
            Operation::SetName { node, name: label } => {
                w.write_id(node)?;
                w.write_string(label)
            }
            Operation::SetType { node, type_id } => {
                w.write_id(node)?;
                w.write_length(*type_id)
            }
            Operation::DefineTypeName { id, name } => {
                w.write_length(*id)?;
                w.write_string(name)
            }
            Operation::DefineAttributeName { id, name } => {
                w.write_length(*id)?;
                w.write_string(name)
            }
            Operation::DefineTagName { id, name } => {
                w.write_length(*id)?;
                w.write_string(name)
            }
            Operation::SetSource { id, source } => {
                w.write_length(*id)?;
                w.write_uuid(&source.document)?;
                w.write_string(&source.name)?;
                w.write_string(&source.address)
            }
            Operation::RemoveAttribute { node, attribute } => {
                w.write_id(node)?;
                w.write_length(*attribute)
            }
            Operation::SetTag { node, tag } => {
                w.write_id(node)?;
                w.write_length(*tag)
            }
            Operation::RemoveTag { node, tag } => {
                w.write_id(node)?;
                w.write_length(*tag)
            }
            Operation::SetAttribute {
                node,
                attribute,
                value,
            } => {
                w.write_id(node)?;
                w.write_length(*attribute)?;
                match value {
                    AttributeValue::String(s) => w.write_string(s),
                    AttributeValue::Bool(b) => w.write_u8(*b as u8),
                    AttributeValue::Uuid(u) => w.write_uuid(u),
                    AttributeValue::U8(u) => w.write_u8(*u),
                    AttributeValue::U16(u) => w.write_u16(*u),
                    AttributeValue::U24(u) => w.write_bytes(u),
                    AttributeValue::U32(u) => w.write_u32(*u),
                    AttributeValue::U64(u) => w.write_u64(*u),
                    AttributeValue::I8(u) => w.write_i8(*u),
                    AttributeValue::I16(u) => w.write_i16(*u),
                    AttributeValue::I24(u) => w.write_all(u),
                    AttributeValue::I32(u) => w.write_i32(*u),
                    AttributeValue::I64(u) => w.write_i64(*u),
                    AttributeValue::F32(u) => w.write_f32(*u),
                    AttributeValue::F64(u) => w.write_f64(*u),
                    AttributeValue::Binary(b) => w.write_bytes(b),
                    AttributeValue::Image(image) => {
                        w.write_varint(image.format)?;
                        w.write_bytes(&image.data)
                    }
                    AttributeValue::Array(_) => unreachable!("written as SetArray"),
                    AttributeValue::Time(time) => {
                        w.write_varint(time.kind().number())?;
                        w.write_i64(time.value())?;
                        w.write_string(time.zone())
                    }
                    AttributeValue::Reference(reference) => {
                        w.write_length(reference.source.unwrap_or(0))?;
                        w.write_id(&reference.node)?;
                        w.write_string(&reference.name)
                    }
                }
            }
            Operation::AddComment {
                id,
                node,
                parent,
                time,
                author,
                text,
            } => {
                w.write_length(id.index())?;
                w.write_id(node)?;
                w.write_length(parent.map_or(0, |p| p.index()))?;
                w.write_varint(*time)?;
                w.write_string(author)?;
                w.write_string(text)
            }
            Operation::SetCommentText { id, time, text } => {
                w.write_length(id.index())?;
                w.write_varint(*time)?;
                w.write_string(text)
            }
            Operation::ResolveComment {
                id,
                is_resolved: flag,
            }
            | Operation::RemoveComment {
                id,
                is_removed: flag,
            } => {
                w.write_length(id.index())?;
                w.write_u8(u8::from(*flag))
            }
            Operation::UnknownOperation { operation: _, data } => w.write_all(data),
        }
    }

    pub(crate) fn operation_id(&self) -> u64 {
        match self {
            Operation::AddNode {
                id: _,
                node_type: _,
                parent: _,
                index_in_parent: _,
            } => OperationIds::ADD_NODE,
            Operation::MoveNode {
                id: _,
                new_parent: _,
                index_in_new_parent: _,
            } => OperationIds::MOVE_NODE,
            Operation::RemoveNode { id: _ } => OperationIds::REMOVE_NODE,
            Operation::Snapshot { .. } => OperationIds::SNAPSHOT,
            Operation::Transaction { .. } => OperationIds::TRANSACTION,
            Operation::Checkpoint { .. } => OperationIds::CHECKPOINT,
            Operation::SetName { node: _, name: _ } => OperationIds::SET_NAME,
            Operation::SetType {
                node: _,
                type_id: _,
            } => OperationIds::SET_TYPE,
            Operation::DefineTypeName { id: _, name: _ } => OperationIds::DEFINE_TYPE_NAME,
            Operation::DefineAttributeName { id: _, name: _ } => {
                OperationIds::DEFINE_ATTRIBUTE_NAME
            }
            Operation::DefineTagName { id: _, name: _ } => OperationIds::DEFINE_TAG_NAME,
            Operation::SetSource { .. } => OperationIds::SET_SOURCE,
            Operation::RemoveAttribute { .. } => OperationIds::REMOVE_ATTRIBUTE,
            Operation::SetTag { node: _, tag: _ } => OperationIds::ADD_TAG,
            Operation::RemoveTag { node: _, tag: _ } => OperationIds::REMOVE_TAG,
            Operation::SetAttribute {
                node: _,
                attribute: _,
                value,
            } => match value {
                AttributeValue::String(_) => OperationIds::SET_STRING,
                AttributeValue::Bool(_) => OperationIds::SET_BOOL,
                AttributeValue::Uuid(_) => OperationIds::SET_UUID,
                AttributeValue::U8(_) => OperationIds::SET_UINT8,
                AttributeValue::U16(_) => OperationIds::SET_UINT16,
                AttributeValue::U24(_) => OperationIds::SET_UINT24,
                AttributeValue::U32(_) => OperationIds::SET_UINT32,
                AttributeValue::U64(_) => OperationIds::SET_UINT64,
                AttributeValue::I8(_) => OperationIds::SET_INT8,
                AttributeValue::I16(_) => OperationIds::SET_INT16,
                AttributeValue::I24(_) => OperationIds::SET_INT24,
                AttributeValue::I32(_) => OperationIds::SET_INT32,
                AttributeValue::I64(_) => OperationIds::SET_INT64,
                AttributeValue::F32(_) => OperationIds::SET_FLOAT32,
                AttributeValue::F64(_) => OperationIds::SET_FLOAT64,
                AttributeValue::Binary(_) => OperationIds::SET_BINARY,
                AttributeValue::Image(_) => OperationIds::SET_IMAGE,
                AttributeValue::Array(_) => OperationIds::SET_ARRAY,
                AttributeValue::Time(_) => OperationIds::SET_TIME,
                AttributeValue::Reference(_) => OperationIds::SET_REFERENCE,
            },
            Operation::SetArray { .. } => OperationIds::SET_ARRAY,
            Operation::UpdateArray { .. } => OperationIds::UPDATE_ARRAY,
            Operation::SpliceArray { .. } => OperationIds::SPLICE_ARRAY,
            Operation::AddComment { .. } => OperationIds::ADD_COMMENT,
            Operation::SetCommentText { .. } => OperationIds::SET_COMMENT_TEXT,
            Operation::ResolveComment { .. } => OperationIds::RESOLVE_COMMENT,
            Operation::RemoveComment { .. } => OperationIds::REMOVE_COMMENT,
            Operation::UnknownOperation { operation, data: _ } => *operation,
        }
    }

    /// Whether the previous operation has no effect once this one has been applied
    pub(crate) fn can_replace(&self, previous: &Operation) -> bool {
        match (self, previous) {
            (Operation::SetName { node: node1, .. }, Operation::SetName { node: node2, .. }) => {
                node1 == node2
            }

            // MoveNode: last move wins for the same node, since the index is the final position
            (Operation::MoveNode { id: id1, .. }, Operation::MoveNode { id: id2, .. }) => {
                id1 == id2
            }

            // SetType: last type wins for the same node
            (Operation::SetType { node: node1, .. }, Operation::SetType { node: node2, .. }) => {
                node1 == node2
            }

            // DefineTypeName: last name wins for the same type id
            (
                Operation::DefineTypeName { id: id1, .. },
                Operation::DefineTypeName { id: id2, .. },
            ) => id1 == id2,

            // DefineAttributeName: last name wins for the same attribute id
            (
                Operation::DefineAttributeName { id: id1, .. },
                Operation::DefineAttributeName { id: id2, .. },
            ) => id1 == id2,

            // SetAttribute: last value wins for the same node/attribute
            (
                Operation::SetAttribute {
                    node: node1,
                    attribute: attr1,
                    ..
                }
                | Operation::SetArray {
                    node: node1,
                    attribute: attr1,
                    ..
                },
                Operation::SetAttribute {
                    node: node2,
                    attribute: attr2,
                    ..
                }
                | Operation::SetArray {
                    node: node2,
                    attribute: attr2,
                    ..
                },
            ) => node1 == node2 && attr1 == attr2,

            // DefineTagName: last name wins for the same tag id
            (
                Operation::DefineTagName { id: id1, .. },
                Operation::DefineTagName { id: id2, .. },
            ) => id1 == id2,

            // SetSource: last name and address win for the same source
            (Operation::SetSource { id: id1, .. }, Operation::SetSource { id: id2, .. }) => {
                id1 == id2
            }

            // SetCommentText: last text wins for the same comment
            (
                Operation::SetCommentText { id: id1, .. },
                Operation::SetCommentText { id: id2, .. },
            ) => id1 == id2,
            _ => false,
        }
    }
}

impl Display for Operation {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Operation::AddNode {
                id,
                node_type,
                parent,
                index_in_parent,
            } => write!(
                f,
                "AddNode({} type {} in {}[{}])",
                id, node_type, parent, index_in_parent
            ),
            Operation::MoveNode {
                id,
                new_parent,
                index_in_new_parent,
            } => write!(
                f,
                "MoveNode({} to {}[{}])",
                id, new_parent, index_in_new_parent
            ),
            Operation::RemoveNode { id } => write!(f, "RemoveNode({})", id),
            Operation::Snapshot { info } => write!(f, "Snapshot({info})"),
            Operation::Transaction { count, info } => {
                let space = match info.to_string().is_empty() {
                    true => "",
                    false => " ",
                };
                write!(f, "Transaction({count} operations{space}{info})")
            }
            Operation::Checkpoint { hash } => {
                write!(f, "Checkpoint({:02x}{:02x}…)", hash[0], hash[1])
            }
            Operation::SetType { node, type_id } => write!(f, "SetType({}, {})", node, type_id),
            Operation::SetName { node, name: label } => {
                write!(f, "SetLabel({}, '{}')", node, label)
            }
            Operation::DefineTypeName { id, name } => write!(f, "SetTypeName({}, '{}')", id, name),
            Operation::DefineAttributeName { id, name } => {
                write!(f, "SetAttributeName({}, {})", id, name)
            }
            Operation::DefineTagName { id, name } => write!(f, "SetTagName({}, '{}')", id, name),
            Operation::SetSource { id, source } => {
                write!(
                    f,
                    "SetSource({id}, '{}' at '{}')",
                    source.name, source.address
                )
            }
            Operation::RemoveAttribute { node, attribute } => {
                write!(f, "RemoveAttribute({}, {})", node, attribute)
            }
            Operation::SetTag { node, tag } => write!(f, "SetTag({}, {})", node, tag),
            Operation::RemoveTag { node, tag } => write!(f, "RemoveTag({}, {})", node, tag),
            Operation::SetAttribute {
                node,
                attribute,
                value,
            } => {
                if value.too_long_for_display() {
                    write!(
                        f,
                        "Set{}({}, {} = <...>)",
                        attribute_type(value),
                        node,
                        attribute
                    )
                } else {
                    write!(
                        f,
                        "Set{}({}, {} = {})",
                        attribute_type(value),
                        node,
                        attribute,
                        value
                    )
                }
            }
            Operation::SetArray {
                node,
                attribute,
                element,
                size,
                ..
            } => write!(
                f,
                "SetArray({node}, {attribute} = {} {size:?})",
                element.name()
            ),
            Operation::UpdateArray {
                node,
                attribute,
                start,
                size,
                ..
            } => write!(f, "UpdateArray({node}, {attribute}, {size:?} at {start:?})"),
            Operation::SpliceArray {
                node,
                attribute,
                splice,
                ..
            } => write!(
                f,
                "SpliceArray({node}, {attribute}, axis {}, remove {} and insert {} at {})",
                splice.axis, splice.remove, splice.insert, splice.start
            ),
            Operation::UnknownOperation {
                operation: change_type,
                data,
            } => {
                write!(f, "UnknownChange({}, {} bytes)", change_type, data.len())
            }
            Operation::AddComment {
                id,
                node,
                parent,
                author,
                text,
                ..
            } => {
                write!(f, "AddComment({id} on {node}, '{text}' by '{author}'")?;
                match parent {
                    Some(parent) => write!(f, " in response to {parent})"),
                    None => write!(f, ")"),
                }
            }
            Operation::SetCommentText { id, text, .. } => {
                write!(f, "SetCommentText({id}, '{text}')")
            }
            Operation::ResolveComment { id, is_resolved } => {
                write!(f, "ResolveComment({id}, {is_resolved})")
            }
            Operation::RemoveComment { id, is_removed } => {
                write!(f, "RemoveComment({id}, {is_removed})")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: u64, content: &[u8]) -> Vec<u8> {
        let mut w = vec![];
        w.write_varint_flipped(id).unwrap();
        w.write_bytes(content).unwrap();
        w
    }

    #[test]
    fn trailing_bytes_in_known_operation_are_skipped() {
        let mut bytes = frame(OperationIds::REMOVE_NODE, &[7, 1, 2, 3]);
        bytes.extend(frame(OperationIds::REMOVE_NODE, &[8]));

        let mut r = bytes.as_slice();
        for expected in [7, 8] {
            match Operation::read(&mut r).unwrap() {
                Operation::RemoveNode { id } => assert_eq!(id, NodeId::new(expected)),
                other => panic!("Unexpected operation {}", other),
            }
        }
        assert!(r.is_empty());
    }

    #[test]
    fn fields_cannot_extend_past_the_operation() {
        // The name claims 5 bytes, but only 2 are left in the operation
        let mut bytes = frame(OperationIds::SET_NAME, &[1, 5, b'a', b'b']);
        bytes.extend(b"cde");
        assert!(Operation::read(&mut bytes.as_slice()).is_err());
    }

    #[test]
    fn huge_size_is_an_error() {
        for id in [OperationIds::SET_NAME, 0x1000] {
            let mut bytes = vec![];
            bytes.write_varint_flipped(id).unwrap();
            bytes.write_varint(u64::MAX).unwrap();
            bytes.extend([1, 2, 3]);
            assert!(Operation::read(&mut bytes.as_slice()).is_err());
        }
    }
}
