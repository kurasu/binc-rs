//! The messages and their encoding

use crate::rights::Right;
use binc::journal::Hash;
use binc::node_id::NodeId;
use binc::place::Place;
use binc::readwrite::{ReadExt, WriteExt};
use binc::summary::LastChange;
use binc::text::{Field, Selection, TextId, TextPosition};
use std::fmt::{Display, Formatter};
use std::io;
use uuid::Uuid;

pub const PROTOCOL_VERSION: u64 = 2;

/// The server's error codes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// The problem was found by the client, so the server didn't send this
    Local,
    /// The server has none of the client's protocol versions, only these. The connection is closed.
    Version {
        lowest: u64,
        highest: u64,
    },
    /// The token is missing, wrong or expired. The connection is closed. See `RemoteError::login`.
    Token,
    /// The message can't be decoded, or is not allowed now. The connection is closed.
    Malformed,
    /// There is a newer connection with the same session. This one is closed.
    Replaced,
    /// The message type is unknown
    Unsupported,
    NotFound,
    AlreadyExists,
    InvalidPath,
    /// The file can't be read or written, or is not a valid document
    Storage,
    /// The contents for a new document are not valid
    InvalidDocument,
    /// The token is valid, but this person may not use the server. The connection is closed.
    NotAllowed,
    /// The server can't let anyone in at the moment, such as when it can't check tokens. The connection is closed.
    TryLater,
    /// This person may read it, but not do that with it (SP27). What they may not read is not found.
    NoRight,
    Other(u64),
}

const ERROR_CODES: [(ErrorCode, u64); 13] = [
    (ErrorCode::Local, 0),
    (ErrorCode::Token, 2),
    (ErrorCode::Malformed, 3),
    (ErrorCode::Replaced, 4),
    (ErrorCode::Unsupported, 5),
    (ErrorCode::NotFound, 6),
    (ErrorCode::AlreadyExists, 7),
    (ErrorCode::InvalidPath, 8),
    (ErrorCode::Storage, 9),
    (ErrorCode::InvalidDocument, 10),
    (ErrorCode::NotAllowed, 11),
    (ErrorCode::TryLater, 12),
    (ErrorCode::NoRight, 13),
];

const VERSION_ERROR: u64 = 1;

impl ErrorCode {
    fn number(self) -> u64 {
        match self {
            ErrorCode::Other(number) => number,
            ErrorCode::Version { .. } => VERSION_ERROR,
            code => ERROR_CODES
                .iter()
                .find(|(c, _)| *c == code)
                .map_or(0, |(_, number)| *number),
        }
    }

    fn from_number(number: u64) -> ErrorCode {
        let code = ERROR_CODES.iter().find(|(_, n)| *n == number);
        code.map_or(ErrorCode::Other(number), |(code, _)| *code)
    }
}

/// Where to get a token, with OpenID Connect
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginInfo {
    /// The address of the provider, where its other addresses are found
    pub issuer: String,
    /// What the applications are called at the provider
    pub client_id: String,
    /// Separated by spaces
    pub scopes: String,
    /// What the token has to be for
    pub audience: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteError {
    pub code: ErrorCode,
    pub text: String,
    /// Only with `ErrorCode::Token`, if the server has a login
    pub login: Option<Box<LoginInfo>>,
    /// Only with `ErrorCode::NotFound`: the path where it is now, if the server knows (SP18)
    pub moved: Option<String>,
}

impl RemoteError {
    pub fn new(code: ErrorCode, text: impl ToString) -> RemoteError {
        RemoteError {
            code,
            text: text.to_string(),
            login: None,
            moved: None,
        }
    }
}

impl Display for RemoteError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({:?})", self.text, self.code)
    }
}

impl std::error::Error for RemoteError {}

/// What a list tells about each entry besides its name (SP15)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Details(u64);

impl Details {
    pub const NONE: Details = Details(0);
    /// `Entry::file`
    pub const FILE: Details = Details(1);
    /// `Entry::kind`
    pub const KIND: Details = Details(2);
    /// `Entry::last_change` (SP26)
    pub const LAST_CHANGE: Details = Details(4);
    pub const ALL: Details = Details(7);

    pub fn contains(self, other: Details) -> bool {
        self.0 & other.0 == other.0
    }

    /// Those that both have
    pub fn and(self, other: Details) -> Details {
        Details(self.0 & other.0)
    }

    /// Those that one of them has
    pub fn or(self, other: Details) -> Details {
        Details(self.0 | other.0)
    }
}

/// Something in a directory
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub name: String,
    pub is_directory: bool,
    /// `None` if the server didn't tell
    pub file: Option<FileInfo>,
    pub kind: Option<Kind>,
    /// Empty for everything that is no document
    pub last_change: Option<LastChange>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileInfo {
    /// In bytes. 0 for directories.
    pub size: u64,
    /// The last change, in milliseconds since 1970, or 0 if that is not known. Only meant for people.
    pub time: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Not known, or a directory
    #[default]
    Unknown,
    /// It starts like a binc document, but can still be damaged
    Document {
        /// `binc.id` (SP4)
        id: Option<Uuid>,
        /// `binc.type` (SP7)
        document_type: Option<String>,
    },
    /// A file that is no document, so it can't be opened
    Other,
}

const UNKNOWN: u64 = 0;
const DOCUMENT: u64 = 1;
const OTHER: u64 = 2;

impl Kind {
    fn write(&self, w: &mut Vec<u8>) -> io::Result<()> {
        match self {
            Kind::Unknown => w.write_varint(UNKNOWN),
            Kind::Document { id, document_type } => {
                w.write_varint(DOCUMENT)?;
                write_optional(w, id.as_ref().map(|id| &id.as_bytes()[..]))?;
                w.write_str(document_type.as_deref().unwrap_or_default())
            }
            Kind::Other => w.write_varint(OTHER),
        }
    }

    fn read(r: &mut &[u8]) -> io::Result<Kind> {
        Ok(match r.read_varint()? {
            DOCUMENT => Kind::Document {
                id: read_optional(r)?.map(Uuid::from_bytes),
                document_type: Some(r.read_string()?).filter(|t| !t.is_empty()),
            },
            OTHER => Kind::Other,
            _ => Kind::Unknown,
        })
    }
}

/// A field at the end of a message, which older versions don't send
fn read_details(r: &mut &[u8]) -> io::Result<Details> {
    match r.is_empty() {
        true => Ok(Details::NONE),
        false => Ok(Details(r.read_varint()?)),
    }
}

fn write_details(w: &mut Vec<u8>, details: Details) -> io::Result<()> {
    match details {
        Details::NONE => Ok(()),
        Details(number) => w.write_varint(number),
    }
}

/// What entries have besides their names, one kind of detail after the other
fn write_entries<'a>(
    w: &mut Vec<u8>,
    entries: impl Iterator<Item = &'a Entry> + Clone,
    details: Details,
) -> io::Result<()> {
    let details = details.and(Details::ALL);
    write_details(w, details)?;
    if details.contains(Details::FILE) {
        for entry in entries.clone() {
            let info = entry.file.unwrap_or_default();
            w.write_varint(info.size)?;
            w.write_varint(info.time)?;
        }
    }
    if details.contains(Details::KIND) {
        for entry in entries.clone() {
            entry.kind.as_ref().unwrap_or(&Kind::Unknown).write(w)?;
        }
    }
    if details.contains(Details::LAST_CHANGE) {
        for entry in entries {
            let change = entry.last_change.as_ref().filter(|c| c.revision > 0);
            w.write_varint(change.map_or(0, |c| c.revision))?;
            if let Some(change) = change {
                w.write_str(&change.author)?;
                w.write_varint(change.time)?;
            }
        }
    }
    Ok(())
}

fn read_entries(r: &mut &[u8], entries: &mut [&mut Entry]) -> io::Result<Details> {
    // Those of later versions come after the known ones
    let details = read_details(r)?.and(Details::ALL);
    if details.contains(Details::FILE) {
        for entry in entries.iter_mut() {
            entry.file = Some(FileInfo {
                size: r.read_varint()?,
                time: r.read_varint()?,
            });
        }
    }
    if details.contains(Details::KIND) {
        for entry in entries.iter_mut() {
            entry.kind = Some(Kind::read(r)?);
        }
    }
    if details.contains(Details::LAST_CHANGE) {
        for entry in entries.iter_mut() {
            let revision = r.read_varint()?;
            entry.last_change = Some(match revision {
                0 => LastChange::default(),
                revision => LastChange {
                    revision,
                    author: r.read_string()?,
                    time: r.read_varint()?,
                },
            });
        }
    }
    Ok(details)
}

/// Something in a folder that somebody follows (SP26)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// It is there now, or has other details. Its name is the path from the folder on.
    Is(Entry),
    /// It isn't there any more, and neither is anything below it. An empty path is the folder itself.
    Gone { path: String, is_directory: bool },
}

/// What others see of someone who has a document open
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Presence {
    pub name: String,
    /// The nodes that are selected, with their real ids
    pub nodes: Vec<NodeId>,
    /// What is selected in a text, or where the cursor is (SP19)
    pub selection: Option<Selection>,
}

impl Presence {
    /// Limits, so that nobody can fill the memory of the others
    pub const MAX_NAME: usize = 256;
    pub const MAX_NODES: usize = 1000;

    fn write(&self, w: &mut Vec<u8>) -> io::Result<()> {
        w.write_str(&self.name)?;
        write_numbers(w, self.nodes.iter().map(|id| id.index() as u64))?;
        // Always the last part, which programs from before SP19 ignore
        let Some(selection) = self.selection else {
            return Ok(());
        };
        w.write_bool(true)?;
        for TextPosition { text, at } in [selection.anchor, selection.head] {
            w.write_varint(text.node.index() as u64)?;
            w.write_varint(text.field.number())?;
            w.write_varint(at as u64)?;
        }
        Ok(())
    }

    fn read(r: &mut &[u8]) -> io::Result<Presence> {
        let name = r.read_string()?;
        let nodes = read_numbers(r)?.into_iter();
        let nodes = nodes.map(|id| NodeId::new(usize::try_from(id).unwrap_or(usize::MAX)));
        let mut presence = Presence {
            name,
            nodes: nodes.collect(),
            selection: None,
        };
        if !r.is_empty() && r.read_bool()? {
            let mut position = || {
                let (node, field, at) = (r.read_varint()?, r.read_varint()?, r.read_varint()?);
                let number = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
                let text = TextId {
                    node: NodeId::new(number(node)),
                    field: Field::from_number(field),
                };
                let at = number(at);
                Ok::<_, io::Error>(TextPosition { text, at })
            };
            let (anchor, head) = (position()?, position()?);
            presence.selection = Some(Selection { anchor, head });
        }
        Ok(presence)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientMessage {
    /// Always the first message
    Connect {
        /// The lowest and highest protocol version that the client has
        versions: (u64, u64),
        /// For the server's log
        client: String,
        token: String,
        /// The same whenever a client connects again
        session: Uuid,
        /// Increases with every connection of the session. The server only keeps the newest.
        number: u64,
    },
    /// Ask for the contents of a directory. An empty path is the top.
    List {
        path: String,
        details: Details,
    },
    /// Make a new document from the operations of a file. It must have an id.
    Create {
        path: String,
        operations: Vec<u8>,
    },
    /// Follow a document. If the client already has a part of it, it sends the revision and the hash.
    Open {
        path: String,
        id: Option<Uuid>,
        revision: u64,
        hash: Option<Hash>,
    },
    /// Add transactions, encoded as in a file, with the places of the nodes that they add or move
    Submit {
        channel: u64,
        transactions: Vec<u8>,
        places: Vec<Place>,
        /// The last revision that the client has. The server needs it to reject old positions in arrays. Without
        /// it, all of them are rejected.
        revision: Option<u64>,
    },
    /// Stop following a document
    Close {
        channel: u64,
    },
    /// Tell others who follow the document about this client. From then on, it also hears about them.
    Present {
        channel: u64,
        presence: Presence,
        /// What the client has of the document, which the positions of its selection are for. Only sent with one.
        revision: u64,
    },
    /// Give a document or a directory another path (SP18). If there is an id, it has to be that of the document.
    Move {
        path: String,
        id: Option<Uuid>,
        new_path: String,
    },
    /// Move a document or a directory to the trash, or remove it for good if it is there already
    Delete {
        path: String,
        id: Option<Uuid>,
    },
    /// Hear about what changes in a directory (SP26). The answer is what there is now, and the request id is the name of it.
    Follow {
        path: String,
        /// Also everything in the directories there, and below them
        below: bool,
        details: Details,
    },
    Unfollow {
        follow: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMessage {
    Connected {
        /// The version to use
        version: u64,
        server: String,
        /// The size of the largest message that the server accepts
        max_size: u64,
        /// The ids of all operations that the server knows
        operations: Vec<u64>,
        /// The names that belong to the person who has logged in (SP27). Others see the first one now. Empty for everybody
        /// else, and from older servers.
        names: Vec<String>,
    },
    Listing {
        entries: Vec<Entry>,
        /// What it has about all entries
        details: Details,
    },
    Done,
    Opened {
        channel: u64,
        id: Option<Uuid>,
        /// Where the operations that follow start: at the client's revision, or 0
        start: u64,
        current: u64,
    },
    /// Whole transactions, and the revision and hash after them
    Appended {
        channel: u64,
        revision: u64,
        hash: Hash,
        operations: Vec<u8>,
    },
    /// The result of `Submit`. If a transaction was rejected, those after it have been ignored.
    Accepted {
        count: u64,
        rejected: Option<String>,
    },
    Error(RemoteError),
    /// Someone else who follows the document came, selected something else, or left
    Person {
        channel: u64,
        /// The same number as long as they are there
        person: u64,
        /// `None` when they left
        presence: Option<Presence>,
    },
    /// The document has another path now. The channel stays open.
    Moved {
        channel: u64,
        /// `None` if it was removed for good. Then the channel is closed.
        path: Option<String>,
    },
    /// What has changed in a directory, in this order
    Changed {
        /// The request id of `Follow`
        follow: u64,
        changes: Vec<Change>,
        details: Details,
    },
    /// What this person may do with a document (SP27), after `Opened` and whenever it changes
    May {
        channel: u64,
        /// With `Right::None`, the channel is closed
        right: Right,
    },
}

const CONNECT: u64 = 1;
const LIST: u64 = 2;
const CREATE: u64 = 3;
const OPEN: u64 = 4;
const SUBMIT: u64 = 5;
const CLOSE: u64 = 6;
const PRESENT: u64 = 7;
const MOVE: u64 = 8;
const DELETE: u64 = 9;
const FOLLOW: u64 = 10;
const UNFOLLOW: u64 = 11;

const CONNECTED: u64 = 65;
const LISTING: u64 = 66;
const DONE: u64 = 67;
const OPENED: u64 = 68;
const APPENDED: u64 = 69;
const ACCEPTED: u64 = 70;
const ERROR: u64 = 71;
const PERSON: u64 = 72;
const MOVED: u64 = 73;
const CHANGED: u64 = 74;
const MAY: u64 = 75;

fn read_optional<const N: usize>(r: &mut &[u8]) -> io::Result<Option<[u8; N]>> {
    let bytes = r.read_bytes()?;
    if bytes.is_empty() {
        return Ok(None);
    }
    match bytes.try_into() {
        Ok(bytes) => Ok(Some(bytes)),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected 0 or {N} bytes"),
        )),
    }
}

fn read_exactly<const N: usize>(r: &mut &[u8]) -> io::Result<[u8; N]> {
    let missing = || io::Error::new(io::ErrorKind::InvalidData, format!("expected {N} bytes"));
    read_optional(r)?.ok_or_else(missing)
}

fn write_optional(w: &mut Vec<u8>, bytes: Option<&[u8]>) -> io::Result<()> {
    w.write_bytes(bytes.unwrap_or_default())
}

fn write_numbers(w: &mut Vec<u8>, numbers: impl ExactSizeIterator<Item = u64>) -> io::Result<()> {
    w.write_length(numbers.len())?;
    numbers.into_iter().try_for_each(|n| w.write_varint(n))
}

fn read_numbers(r: &mut &[u8]) -> io::Result<Vec<u64>> {
    let count = r.read_length()?;
    // Not allocated at once, because the count may be wrong
    let mut numbers = vec![];
    for _ in 0..count {
        numbers.push(r.read_varint()?);
    }
    Ok(numbers)
}

fn read_strings(r: &mut &[u8]) -> io::Result<Vec<String>> {
    let count = r.read_length()?;
    // As in `read_numbers`
    let mut strings = vec![];
    for _ in 0..count {
        strings.push(r.read_string()?);
    }
    Ok(strings)
}

/// The version to use with a client that has these, or `None` if there is none in common
pub(crate) fn choose_version((lowest, highest): (u64, u64)) -> Option<u64> {
    let range = lowest..=highest;
    range
        .contains(&PROTOCOL_VERSION)
        .then_some(PROTOCOL_VERSION)
}

/// Start a message, which is a type and a request id, followed by the fields
fn message(
    kind: u64,
    request: u64,
    fields: impl FnOnce(&mut Vec<u8>) -> io::Result<()>,
) -> Vec<u8> {
    let mut bytes = vec![];
    bytes
        .write_varint(kind)
        .and_then(|()| bytes.write_varint(request))
        .and_then(|()| fields(&mut bytes))
        .expect("writing to memory can't fail");
    bytes
}

impl ClientMessage {
    pub fn encode(&self, request: u64) -> Vec<u8> {
        match self {
            ClientMessage::Connect {
                versions,
                client,
                token,
                session,
                number,
            } => message(CONNECT, request, |w| {
                w.write_varint(versions.0)?;
                w.write_varint(versions.1)?;
                w.write_str(client)?;
                w.write_str(token)?;
                w.write_bytes(session.as_bytes())?;
                w.write_varint(*number)
            }),
            ClientMessage::List { path, details } => message(LIST, request, |w| {
                w.write_str(path)?;
                write_details(w, *details)
            }),
            ClientMessage::Create { path, operations } => message(CREATE, request, |w| {
                w.write_str(path)?;
                w.write_bytes(operations)
            }),
            ClientMessage::Open {
                path,
                id,
                revision,
                hash,
            } => message(OPEN, request, |w| {
                w.write_str(path)?;
                write_optional(w, id.as_ref().map(|id| &id.as_bytes()[..]))?;
                w.write_varint(*revision)?;
                write_optional(w, hash.as_ref().map(|hash| &hash[..]))
            }),
            ClientMessage::Submit {
                channel,
                transactions,
                places,
                revision,
            } => message(SUBMIT, request, |w| {
                w.write_varint(*channel)?;
                w.write_bytes(transactions)?;
                let places = places.iter().map(|p| p.number());
                write_numbers(w, places)?;
                revision.map_or(Ok(()), |revision| w.write_varint(revision))
            }),
            ClientMessage::Close { channel } => {
                message(CLOSE, request, |w| w.write_varint(*channel))
            }
            ClientMessage::Present {
                channel,
                presence,
                revision,
            } => message(PRESENT, request, |w| {
                w.write_varint(*channel)?;
                presence.write(w)?;
                match presence.selection {
                    Some(_) => w.write_varint(*revision),
                    None => Ok(()),
                }
            }),
            ClientMessage::Move { path, id, new_path } => message(MOVE, request, |w| {
                w.write_str(path)?;
                write_optional(w, id.as_ref().map(|id| &id.as_bytes()[..]))?;
                w.write_str(new_path)
            }),
            ClientMessage::Delete { path, id } => message(DELETE, request, |w| {
                w.write_str(path)?;
                write_optional(w, id.as_ref().map(|id| &id.as_bytes()[..]))
            }),
            ClientMessage::Follow {
                path,
                below,
                details,
            } => message(FOLLOW, request, |w| {
                w.write_str(path)?;
                w.write_bool(*below)?;
                write_details(w, *details)
            }),
            ClientMessage::Unfollow { follow } => {
                message(UNFOLLOW, request, |w| w.write_varint(*follow))
            }
        }
    }

    /// Returns the request id and the message, or `None` if its type is unknown. Bytes after the known
    /// fields are ignored.
    pub fn decode(mut bytes: &[u8]) -> io::Result<(u64, Option<ClientMessage>)> {
        let r = &mut bytes;
        let kind = r.read_varint()?;
        let request = r.read_varint()?;
        let message = match kind {
            CONNECT => {
                let versions = (r.read_varint()?, r.read_varint()?);
                if choose_version(versions).is_none() {
                    // The other fields may be different, but this has to be answered
                    let connect = ClientMessage::Connect {
                        versions,
                        client: String::new(),
                        token: String::new(),
                        session: Uuid::nil(),
                        number: 0,
                    };
                    return Ok((request, Some(connect)));
                }
                ClientMessage::Connect {
                    versions,
                    client: r.read_string()?,
                    token: r.read_string()?,
                    session: Uuid::from_bytes(read_exactly(r)?),
                    number: r.read_varint()?,
                }
            }
            LIST => ClientMessage::List {
                path: r.read_string()?,
                details: read_details(r)?,
            },
            CREATE => ClientMessage::Create {
                path: r.read_string()?,
                operations: r.read_bytes()?,
            },
            OPEN => ClientMessage::Open {
                path: r.read_string()?,
                id: read_optional(r)?.map(Uuid::from_bytes),
                revision: r.read_varint()?,
                hash: read_optional(r)?,
            },
            SUBMIT => ClientMessage::Submit {
                channel: r.read_varint()?,
                transactions: r.read_bytes()?,
                places: read_numbers(r)?
                    .into_iter()
                    .map(Place::from_number)
                    .collect(),
                revision: match r.is_empty() {
                    true => None,
                    false => Some(r.read_varint()?),
                },
            },
            CLOSE => ClientMessage::Close {
                channel: r.read_varint()?,
            },
            PRESENT => {
                let channel = r.read_varint()?;
                let presence = Presence::read(r)?;
                let revision = match presence.selection {
                    Some(_) => r.read_varint()?,
                    None => 0,
                };
                ClientMessage::Present {
                    channel,
                    presence,
                    revision,
                }
            }
            MOVE => ClientMessage::Move {
                path: r.read_string()?,
                id: read_optional(r)?.map(Uuid::from_bytes),
                new_path: r.read_string()?,
            },
            DELETE => ClientMessage::Delete {
                path: r.read_string()?,
                id: read_optional(r)?.map(Uuid::from_bytes),
            },
            FOLLOW => ClientMessage::Follow {
                path: r.read_string()?,
                below: r.read_bool()?,
                details: read_details(r)?,
            },
            UNFOLLOW => ClientMessage::Unfollow {
                follow: r.read_varint()?,
            },
            _ => return Ok((request, None)),
        };
        Ok((request, Some(message)))
    }
}

impl ServerMessage {
    /// The request id is that of the message this is an answer to, or 0
    pub fn encode(&self, request: u64) -> Vec<u8> {
        match self {
            ServerMessage::Connected {
                version,
                server,
                max_size,
                operations,
                names,
            } => message(CONNECTED, request, |w| {
                w.write_varint(*version)?;
                w.write_str(server)?;
                w.write_varint(*max_size)?;
                write_numbers(w, operations.iter().copied())?;
                if names.is_empty() {
                    return Ok(());
                }
                w.write_length(names.len())?;
                names.iter().try_for_each(|name| w.write_str(name))
            }),
            ServerMessage::Listing { entries, details } => message(LISTING, request, |w| {
                w.write_length(entries.len())?;
                for entry in entries {
                    w.write_bool(entry.is_directory)?;
                    w.write_str(&entry.name)?;
                }
                write_entries(w, entries.iter(), *details)
            }),
            ServerMessage::Done => message(DONE, request, |_| Ok(())),
            ServerMessage::Opened {
                channel,
                id,
                start,
                current,
            } => message(OPENED, request, |w| {
                w.write_varint(*channel)?;
                write_optional(w, id.as_ref().map(|id| &id.as_bytes()[..]))?;
                w.write_varint(*start)?;
                w.write_varint(*current)
            }),
            ServerMessage::Appended {
                channel,
                revision,
                hash,
                operations,
            } => message(APPENDED, request, |w| {
                w.write_varint(*channel)?;
                w.write_varint(*revision)?;
                w.write_bytes(hash)?;
                w.write_bytes(operations)
            }),
            ServerMessage::Accepted { count, rejected } => message(ACCEPTED, request, |w| {
                w.write_varint(*count)?;
                w.write_bool(rejected.is_some())?;
                w.write_str(rejected.as_deref().unwrap_or_default())
            }),
            ServerMessage::Error(error) => message(ERROR, request, |w| {
                w.write_varint(error.code.number())?;
                w.write_str(&error.text)?;
                if let ErrorCode::Version { lowest, highest } = error.code {
                    w.write_varint(lowest)?;
                    w.write_varint(highest)?;
                }
                if let (ErrorCode::Token, Some(login)) = (error.code, &error.login) {
                    w.write_bool(true)?;
                    w.write_str(&login.issuer)?;
                    w.write_str(&login.client_id)?;
                    w.write_str(&login.scopes)?;
                    w.write_str(&login.audience)?;
                }
                if let (ErrorCode::NotFound, Some(path)) = (error.code, &error.moved) {
                    w.write_str(path)?;
                }
                Ok(())
            }),
            ServerMessage::Person {
                channel,
                person,
                presence,
            } => message(PERSON, request, |w| {
                w.write_varint(*channel)?;
                w.write_varint(*person)?;
                w.write_bool(presence.is_some())?;
                presence.clone().unwrap_or_default().write(w)
            }),
            ServerMessage::May { channel, right } => message(MAY, request, |w| {
                w.write_varint(*channel)?;
                w.write_varint(right.number())
            }),
            ServerMessage::Moved { channel, path } => message(MOVED, request, |w| {
                w.write_varint(*channel)?;
                w.write_str(path.as_deref().unwrap_or_default())
            }),
            ServerMessage::Changed {
                follow,
                changes,
                details,
            } => message(CHANGED, request, |w| {
                w.write_varint(*follow)?;
                w.write_length(changes.len())?;
                for change in changes {
                    let (is_gone, is_directory, path) = match change {
                        Change::Is(entry) => (false, entry.is_directory, &entry.name),
                        Change::Gone { path, is_directory } => (true, *is_directory, path),
                    };
                    w.write_bool(is_gone)?;
                    w.write_bool(is_directory)?;
                    w.write_str(path)?;
                }
                let entries = changes.iter().filter_map(|change| match change {
                    Change::Is(entry) => Some(entry),
                    Change::Gone { .. } => None,
                });
                write_entries(w, entries, *details)
            }),
        }
    }

    /// Returns the request id and the message, or `None` if its type is unknown. Bytes after the known
    /// fields are ignored.
    pub fn decode(mut bytes: &[u8]) -> io::Result<(u64, Option<ServerMessage>)> {
        let r = &mut bytes;
        let kind = r.read_varint()?;
        let request = r.read_varint()?;
        let message = match kind {
            CONNECTED => ServerMessage::Connected {
                version: r.read_varint()?,
                server: r.read_string()?,
                max_size: r.read_varint()?,
                operations: read_numbers(r)?,
                names: match r.is_empty() {
                    true => vec![],
                    false => read_strings(r)?,
                },
            },
            LISTING => {
                let count = r.read_length()?;
                // Not allocated at once, because the count may be wrong
                let mut entries = vec![];
                for _ in 0..count {
                    entries.push(Entry {
                        is_directory: r.read_bool()?,
                        name: r.read_string()?,
                        ..Entry::default()
                    });
                }
                let details = read_entries(r, &mut entries.iter_mut().collect::<Vec<_>>())?;
                ServerMessage::Listing { entries, details }
            }
            DONE => ServerMessage::Done,
            OPENED => ServerMessage::Opened {
                channel: r.read_varint()?,
                id: read_optional(r)?.map(Uuid::from_bytes),
                start: r.read_varint()?,
                current: r.read_varint()?,
            },
            APPENDED => ServerMessage::Appended {
                channel: r.read_varint()?,
                revision: r.read_varint()?,
                hash: read_exactly(r)?,
                operations: r.read_bytes()?,
            },
            ACCEPTED => {
                let count = r.read_varint()?;
                let is_rejected = r.read_bool()?;
                let reason = r.read_string()?;
                let rejected = is_rejected.then_some(reason);
                ServerMessage::Accepted { count, rejected }
            }
            ERROR => {
                let code = r.read_varint()?;
                let text = r.read_string()?;
                let code = match code {
                    VERSION_ERROR => ErrorCode::Version {
                        lowest: r.read_varint()?,
                        highest: r.read_varint()?,
                    },
                    code => ErrorCode::from_number(code),
                };
                let has_login = code == ErrorCode::Token && !r.is_empty() && r.read_bool()?;
                let login = match has_login {
                    true => Some(Box::new(LoginInfo {
                        issuer: r.read_string()?,
                        client_id: r.read_string()?,
                        scopes: r.read_string()?,
                        audience: r.read_string()?,
                    })),
                    false => None,
                };
                let moved = match code == ErrorCode::NotFound && !r.is_empty() {
                    true => Some(r.read_string()?).filter(|path| !path.is_empty()),
                    false => None,
                };
                ServerMessage::Error(RemoteError {
                    code,
                    text,
                    login,
                    moved,
                })
            }
            PERSON => {
                let channel = r.read_varint()?;
                let person = r.read_varint()?;
                let presence = match r.read_bool()? {
                    true => Some(Presence::read(r)?),
                    // What follows has no meaning
                    false => None,
                };
                ServerMessage::Person {
                    channel,
                    person,
                    presence,
                }
            }
            MOVED => ServerMessage::Moved {
                channel: r.read_varint()?,
                path: Some(r.read_string()?).filter(|path| !path.is_empty()),
            },
            CHANGED => {
                let follow = r.read_varint()?;
                let count = r.read_length()?;
                let mut changes = vec![];
                for _ in 0..count {
                    let (is_gone, is_directory) = (r.read_bool()?, r.read_bool()?);
                    let path = r.read_string()?;
                    changes.push(match is_gone {
                        true => Change::Gone { path, is_directory },
                        false => Change::Is(Entry {
                            name: path,
                            is_directory,
                            ..Entry::default()
                        }),
                    });
                }
                let entries = changes.iter_mut().filter_map(|change| match change {
                    Change::Is(entry) => Some(entry),
                    Change::Gone { .. } => None,
                });
                let details = read_entries(r, &mut entries.collect::<Vec<_>>())?;
                ServerMessage::Changed {
                    follow,
                    changes,
                    details,
                }
            }
            MAY => ServerMessage::May {
                channel: r.read_varint()?,
                right: Right::from_number(r.read_varint()?),
            },
            _ => return Ok((request, None)),
        };
        Ok((request, Some(message)))
    }
}
