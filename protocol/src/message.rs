//! The messages and their encoding

use binc::journal::Hash;
use binc::node_id::NodeId;
use binc::place::Place;
use binc::readwrite::{ReadExt, WriteExt};
use std::fmt::{Display, Formatter};
use std::io;
use uuid::Uuid;

pub const PROTOCOL_VERSION: u64 = 1;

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
    Other(u64),
}

const ERROR_CODES: [(ErrorCode, u64); 12] = [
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
}

impl RemoteError {
    pub fn new(code: ErrorCode, text: impl ToString) -> RemoteError {
        RemoteError {
            code,
            text: text.to_string(),
            login: None,
        }
    }
}

impl Display for RemoteError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({:?})", self.text, self.code)
    }
}

impl std::error::Error for RemoteError {}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub name: String,
    pub is_directory: bool,
}

/// What others see of someone who has a document open
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Presence {
    pub name: String,
    /// The nodes that are selected, with their real ids
    pub nodes: Vec<NodeId>,
}

impl Presence {
    /// Limits, so that nobody can fill the memory of the others
    pub const MAX_NAME: usize = 256;
    pub const MAX_NODES: usize = 1000;

    fn write(&self, w: &mut Vec<u8>) -> io::Result<()> {
        w.write_str(&self.name)?;
        write_numbers(w, self.nodes.iter().map(|id| id.index() as u64))
    }

    fn read(r: &mut &[u8]) -> io::Result<Presence> {
        let name = r.read_string()?;
        let nodes = read_numbers(r)?.into_iter();
        let nodes = nodes.map(|id| NodeId::new(usize::try_from(id).unwrap_or(usize::MAX)));
        Ok(Presence {
            name,
            nodes: nodes.collect(),
        })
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
    List { path: String },
    /// Make a new document from the operations of a file. It must have an id.
    Create { path: String, operations: Vec<u8> },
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
        /// The last revision that the client has. The server needs it to reject old positions in arrays. Clients
        /// from before arrays don't send it.
        revision: Option<u64>,
    },
    /// Stop following a document
    Close { channel: u64 },
    /// Tell others who follow the document about this client. From then on, it also hears about them.
    Present { channel: u64, presence: Presence },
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
    },
    Listing {
        entries: Vec<Entry>,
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
}

const CONNECT: u64 = 1;
const LIST: u64 = 2;
const CREATE: u64 = 3;
const OPEN: u64 = 4;
const SUBMIT: u64 = 5;
const CLOSE: u64 = 6;
const PRESENT: u64 = 7;

const CONNECTED: u64 = 65;
const LISTING: u64 = 66;
const DONE: u64 = 67;
const OPENED: u64 = 68;
const APPENDED: u64 = 69;
const ACCEPTED: u64 = 70;
const ERROR: u64 = 71;
const PERSON: u64 = 72;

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
            ClientMessage::List { path } => message(LIST, request, |w| w.write_str(path)),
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
            ClientMessage::Present { channel, presence } => message(PRESENT, request, |w| {
                w.write_varint(*channel)?;
                presence.write(w)
            }),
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
            PRESENT => ClientMessage::Present {
                channel: r.read_varint()?,
                presence: Presence::read(r)?,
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
            } => message(CONNECTED, request, |w| {
                w.write_varint(*version)?;
                w.write_str(server)?;
                w.write_varint(*max_size)?;
                write_numbers(w, operations.iter().copied())
            }),
            ServerMessage::Listing { entries } => message(LISTING, request, |w| {
                w.write_length(entries.len())?;
                entries.iter().try_for_each(|entry| {
                    w.write_bool(entry.is_directory)?;
                    w.write_str(&entry.name)
                })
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
            },
            LISTING => {
                let count = r.read_length()?;
                // Not allocated at once, because the count may be wrong
                let mut entries = vec![];
                for _ in 0..count {
                    entries.push(Entry {
                        is_directory: r.read_bool()?,
                        name: r.read_string()?,
                    });
                }
                ServerMessage::Listing { entries }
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
                ServerMessage::Error(RemoteError { code, text, login })
            }
            PERSON => {
                let channel = r.read_varint()?;
                let person = r.read_varint()?;
                let is_here = r.read_bool()?;
                let presence = Presence::read(r)?;
                ServerMessage::Person {
                    channel,
                    person,
                    presence: is_here.then_some(presence),
                }
            }
            _ => return Ok((request, None)),
        };
        Ok((request, Some(message)))
    }
}
