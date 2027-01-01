use crate::comments::CommentId;
use crate::node_id::NodeId;
use std::fmt::{Display, Formatter};
use std::io;

/// The reason why an operation can't be applied to a document. See SP6 in `docs/spec-proposals`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvalidOperation {
    /// The operation refers to a node that doesn't exist
    NodeNotFound(NodeId),
    /// The node can't be added, because the id is in use
    NodeExists(NodeId),
    /// The root can't be added, moved or removed
    RootNode,
    /// A node can't be moved into itself or one of its descendants
    MoveIntoItself(NodeId),
    /// The index is larger than the number of children
    IndexOutOfRange {
        index: usize,
        count: usize,
    },
    /// Ids from 2^31 are aliases, which are not allowed in a document
    IdOutOfRange(usize),
    /// Type 0 is the undefined type and can't have a name
    UndefinedTypeName,
    /// Another id in the same dictionary has this name
    DuplicateName {
        name: String,
        id: usize,
    },
    /// The operation refers to a comment that was never added (SP14)
    CommentNotFound(CommentId),
    /// The comment can't be added, because the id is in use
    CommentExists(CommentId),
    /// The id 0 means that there is no comment
    CommentZero,
    /// A comment can only answer one that was added before it, and that is on the same node
    CommentParent(CommentId),
    /// The operation refers to a source that was never added (SP17)
    SourceNotFound(usize),
    /// The id 0 means this document
    SourceZero,
    /// The source with this id is another document, which can't be changed
    OtherDocument(usize),
    /// The source with this id is the same document
    DuplicateSource(usize),
    /// A transaction can't contain another transaction
    NestedTransaction,
    /// A checkpoint can only be between transactions (SP12)
    CheckpointInTransaction,
    /// A snapshot can only be between transactions (SP13)
    SnapshotInTransaction,
    /// This kind of operation can't be added by an application
    NotAnEdit,
    /// The attribute is not an array (SP10)
    NotAnArray,
    /// An edit needs an attribute that the node doesn't have. In a file, that isn't an error.
    AttributeNotFound(usize),
    NotAText,
    /// A range of a text is moved to the same text
    SameText,
    /// A position in a text that is not between two characters, or after the end (SP19)
    TextPosition {
        start: usize,
        length: usize,
    },
    /// Characters can't have this type of value as a format
    NotAFormat,
    /// The array may be valid, but this program, or the limit that it was given, can't handle it (SP10)
    TooLarge,
    /// An operation on an array doesn't fit (SP10)
    Array(&'static str),
    /// Somebody has inserted or removed elements of the array, or replaced it, since the edit was made (SP10)
    OldPosition,
    /// The content of the operation can't be decoded
    Malformed(String),
}

impl Display for InvalidOperation {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        use InvalidOperation::*;
        match self {
            NodeNotFound(id) => write!(f, "node {id} doesn't exist"),
            NodeExists(id) => write!(f, "node {id} already exists"),
            RootNode => write!(f, "the root can't be added, moved or removed"),
            MoveIntoItself(id) => write!(f, "node {id} can't be moved into itself"),
            IndexOutOfRange { index, count } => {
                write!(f, "index {index} is out of range, with {count} children")
            }
            IdOutOfRange(id) => write!(f, "id {id} is too large"),
            UndefinedTypeName => write!(f, "type 0 is undefined and can't have a name"),
            DuplicateName { name, id } => write!(f, "the name '{name}' is already used by id {id}"),
            CommentNotFound(id) => write!(f, "comment {id} doesn't exist"),
            CommentExists(id) => write!(f, "comment {id} already exists"),
            CommentZero => write!(f, "0 is not the id of a comment"),
            CommentParent(id) => {
                write!(f, "comment {id} is not an earlier comment on the same node")
            }
            SourceNotFound(id) => write!(f, "source {id} doesn't exist"),
            SourceZero => write!(f, "0 is not the id of a source"),
            OtherDocument(id) => write!(f, "source {id} is another document"),
            DuplicateSource(id) => write!(f, "source {id} is the same document"),
            NestedTransaction => write!(f, "a transaction can't contain another transaction"),
            CheckpointInTransaction => write!(f, "a transaction can't contain a checkpoint"),
            SnapshotInTransaction => write!(f, "a transaction can't contain a snapshot"),
            NotAnEdit => write!(f, "this operation can't be added as an edit"),
            NotAnArray => write!(f, "the attribute is not an array"),
            AttributeNotFound(id) => write!(f, "the node doesn't have attribute {id}"),
            NotAText => write!(f, "the attribute is not a text"),
            SameText => write!(f, "a part of a text can't be moved within it"),
            TextPosition { start, length } => {
                write!(
                    f,
                    "there are no {length} bytes with whole characters at {start}"
                )
            }
            NotAFormat => write!(f, "a format can't have this type of value"),
            TooLarge => write!(
                f,
                "the array or text is too large for this program or server"
            ),
            Array(reason) => write!(f, "{reason}"),
            OldPosition => write!(
                f,
                "somebody else has inserted or removed elements in the array, or replaced it or the text"
            ),
            Malformed(reason) => write!(f, "malformed data: {reason}"),
        }
    }
}

impl std::error::Error for InvalidOperation {}

/// Something that is wrong with a file. The document up to that point can still be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The file ends in the middle of an operation or a transaction, which was not completely
    /// written. It is safe to continue without it.
    Torn,
    /// The operation that would lead to `revision` is invalid. Everything from the start of its
    /// transaction has been left out.
    Invalid {
        revision: usize,
        reason: InvalidOperation,
    },
    /// The operation that would lead to `revision` is invalid, but there is one before it that this version doesn't
    /// know, and that may be the reason (SP8). So the file is not damaged, and needs a newer version.
    NeedsNewerVersion {
        revision: usize,
        reason: InvalidOperation,
    },
    /// The checkpoint at `revision` doesn't match the operations between the one before and this one (SP12), so there
    /// is damage. Nothing is left out.
    Checkpoint { revision: usize },
}

impl Problem {
    /// An operation is invalid for nodes that are `is_complete` or not
    pub(crate) fn invalid(revision: usize, reason: InvalidOperation, is_complete: bool) -> Problem {
        match is_complete || reason == InvalidOperation::TooLarge {
            true => Problem::Invalid { revision, reason },
            false => Problem::NeedsNewerVersion { revision, reason },
        }
    }
}

impl Display for Problem {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Torn => write!(f, "the last change was not completely written"),
            Problem::Invalid { revision, reason } => {
                write!(f, "operation {revision} is invalid: {reason}")
            }
            Problem::NeedsNewerVersion { revision, reason } => write!(
                f,
                "a newer version of the program is needed to read operation {revision} and what follows: {reason}"
            ),
            Problem::Checkpoint { revision } => write!(
                f,
                "the checkpoint at operation {revision} doesn't match, so the data before it is damaged"
            ),
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    NotBinc,
    UnsupportedVersion(u32),
    Damaged(Problem),
    Invalid(InvalidOperation),
    /// The document may be valid, but it has an array that is too large for this program (SP10)
    TooLarge,
    /// The document has operations that this version doesn't know, so it can't be edited safely
    ReadOnly,
    /// The history can't be removed, for this reason (SP11)
    CantCompact(&'static str),
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::NotBinc => write!(f, "not a binc file"),
            Error::UnsupportedVersion(v) => write!(f, "unsupported binc version {v}"),
            Error::Damaged(problem) => write!(f, "{problem}"),
            Error::Invalid(reason) => write!(f, "invalid operation: {reason}"),
            Error::TooLarge => write!(f, "{}", InvalidOperation::TooLarge),
            Error::ReadOnly => write!(
                f,
                "the document was edited with a newer version and is read-only here"
            ),
            Error::CantCompact(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<InvalidOperation> for Error {
    fn from(reason: InvalidOperation) -> Self {
        match reason {
            InvalidOperation::TooLarge => Error::TooLarge,
            reason => Error::Invalid(reason),
        }
    }
}

impl From<Problem> for Error {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::Invalid {
                reason: InvalidOperation::TooLarge,
                ..
            } => Error::TooLarge,
            problem => Error::Damaged(problem),
        }
    }
}

impl From<Error> for io::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => e,
            e => io::Error::new(io::ErrorKind::InvalidData, e),
        }
    }
}
