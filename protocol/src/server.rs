//! The server's side of the protocol

use crate::follow::{FollowId, Follows};
use crate::message::{
    Change, ClientMessage, Details, Entry, ErrorCode, Kind, LoginInfo, PROTOCOL_VERSION, Presence,
    RemoteError, ServerMessage, choose_version,
};
use crate::moves::{Deleted, Moves, TRASH, after_move, is_below, is_in_trash, time_of, trash_name};
use crate::people::People;
pub use crate::rights::Person;
use crate::rights::{AllRights, Right, Rights, RightsConfig, folder_of};
use binc::alias::{AliasMap, Origin};
use binc::document::Document;
use binc::error::Problem;
use binc::hash::RunningHash;
use binc::journal::{Hash, Journal};
use binc::moved::Moved;
use binc::node_id::NodeId;
use binc::operation::Operation;
use binc::place::Place;
use binc::summary::LastChange;
use binc::text::{Selection, TextPosition};
use std::collections::BTreeMap;
use std::io;
use std::ops::Range;
use uuid::Uuid;

mod access;
use access::{DeletedItems, Views};

/// Clients can show progress, and react to other things, between the parts of a large document
const CHUNK_SIZE: usize = 1 << 18;

/// Where the documents are stored. Paths have been checked: they consist of names separated by `/`, and none
/// of them is empty, `.` or `..`.
pub trait Storage {
    /// The contents of a directory, or also of those in it if `below` is set. Then the names are paths from there on. If finding out takes long, this returns `None`, and the result goes to
    /// `Server::listed` later. So a large directory doesn't stop everybody else.
    fn list(&mut self, request: &ListRequest) -> Option<io::Result<Vec<Entry>>>;
    /// Make a new file. Fails with `AlreadyExists` if there is one. After a crash, the file must either be
    /// complete or not exist.
    fn create(&mut self, path: &str, data: &[u8]) -> io::Result<()>;
    fn read(&mut self, path: &str) -> io::Result<Vec<u8>>;
    /// Add to the end of a file. The data only has to survive a crash after the next `sync`.
    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()>;
    /// Make sure that everything that was added survives a crash. If this fails, a file may still have any part of
    /// what was added since the last time.
    fn sync(&mut self) -> io::Result<()>;
    /// Replace the contents of a file. After a crash, it has either the old or the new contents, and the new ones after
    /// the next `sync`. If this fails, nothing has changed.
    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()>;
    /// Cut off the end of a file, which was not completely written
    fn truncate(&mut self, path: &str, length: u64) -> io::Result<()>;
    /// What there is at a path, or `None`. The name doesn't matter.
    fn find(&mut self, path: &str, details: Details) -> io::Result<Option<Entry>>;
    /// Give a file or a directory another path, make the directories that this needs, and add it to `moves`. Fails with
    /// `AlreadyExists` if there is something. If this fails, or there is a crash in the meantime, nothing has changed.
    /// Afterwards, a crash changes neither the path nor `moves`, also before the next `sync`. If only one of them
    /// survived, nobody would find the document any more.
    ///
    /// Directories of the trash that are empty after that are removed.
    fn rename(&mut self, path: &str, new: &str) -> io::Result<()>;
    /// Remove a file or a directory for good. Afterwards, it is gone also after a crash. As this is only used in the
    /// trash, directories that are empty after that are removed.
    fn remove(&mut self, path: &str) -> io::Result<()>;
    /// Everything that was moved. It is still known after the next start.
    fn moves(&self) -> &Moves;
    /// The names of the directories in the trash
    fn trash(&mut self) -> io::Result<Vec<String>>;
    /// The names that belong to people who have logged in. They are still known after the next start.
    fn people(&self) -> &People;
    /// Add a name to `people`. It survives a crash before this returns.
    fn add_name(&mut self, id: &str, name: &str) -> io::Result<()>;
    /// The paths of all files with the name `RIGHTS`, also of those in the trash. This is only used at the start.
    fn rights(&mut self) -> Vec<String>;
    /// Whether `note_rights` was called, also before the last start
    fn had_rights(&self) -> bool;
    /// Remember that somebody has used rights on this server. Without that, what is in the trash could become visible to
    /// everybody when all rights are gone. It survives a crash before this returns.
    fn note_rights(&mut self) -> io::Result<()>;
}

pub type ConnectionId = u64;

/// Somebody wants to know what is in a directory
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRequest {
    /// An empty path is the top
    pub path: String,
    /// What the entries should have. Others that they have are not sent.
    pub details: Details,
    /// Also everything in the directories there, and below them
    pub below: bool,
    purpose: Purpose,
    connection: ConnectionId,
    request: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    List,
    /// The start of following a directory
    Follow,
    /// A directory that was moved to where somebody follows it. The request is that of `Follow`.
    Appeared,
}

impl ListRequest {
    /// For using a `Storage` without a server
    pub fn new(path: &str, details: Details) -> ListRequest {
        ListRequest {
            path: path.to_string(),
            details,
            below: false,
            purpose: Purpose::List,
            connection: 0,
            request: 0,
        }
    }
}

/// Something to do for a connection. The order matters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Send(ConnectionId, Vec<u8>),
    /// Close the connection after sending what came before. It has already been removed from the server.
    Close(ConnectionId),
    /// Find out who has this token, and call `Server::checked`. Only for a server with a login.
    Check(ConnectionId, String),
}

/// A connection that waits for its token to be checked
struct Waiting {
    request: u64,
    version: u64,
    session: Uuid,
    number: u64,
}

#[derive(Default)]
struct Connection {
    /// The session, and the number of the connection in it
    session: Option<(Uuid, u64)>,
    waiting: Option<Waiting>,
    /// `None` for those with the shared token, and on servers without a login
    person: Option<Person>,
    channels: BTreeMap<u64, Channel>,
    last_channel: u64,
}

/// A document that a client has open
#[derive(Debug, Clone)]
struct Channel {
    path: String,
    /// What the client knows of its rights
    right: Right,
}

struct OpenDocument {
    document: Document,
    /// The hash at the end of the document
    hash: RunningHash,
    followers: Vec<Follower>,
    /// The last number that was given to a follower
    last_person: u64,
}

#[derive(Debug, Clone)]
struct Follower {
    connection: ConnectionId,
    channel: u64,
    /// The number that others know them by
    person: u64,
    /// `None` for one who has not told anything, and doesn't hear about others either
    presence: Option<Presence>,
}

/// Where a selection is that a client had at a revision. `None` if it never was a possible one.
fn selection_now(document: &Document, selection: Selection, revision: u64) -> Option<Selection> {
    let operations = document.journal.operations();
    let is_possible = |position: TextPosition| position.at < usize::MAX / 4;
    if !is_possible(selection.anchor) || !is_possible(selection.head) {
        return None;
    }
    let new = operations.get(usize::try_from(revision).ok()?..)?;
    selection.after(new, false).within(&document.nodes)
}

impl OpenDocument {
    /// Move what everybody has selected after new operations. The clients do the same without being told, but they don't know
    /// who has made them. Returns whether that matters, because the author has typed something at the cursor.
    fn move_selections(
        &mut self,
        accepted: Range<usize>,
        is_author: impl Fn(&Follower) -> bool,
    ) -> bool {
        let operations = &self.document.journal.operations()[accepted];
        let mut has_typed = false;
        for follower in &mut self.followers {
            let follows = is_author(follower);
            let selection = follower.presence.as_mut().map(|p| &mut p.selection);
            if let Some(Some(selection)) = selection {
                let old = *selection;
                *selection = old.after(operations, follows);
                has_typed |= follows && *selection != old.after(operations, false);
            }
        }
        has_typed
    }

    /// The messages that tell the others about one of the followers, or that they left
    fn tell_others(
        &self,
        follower: &Follower,
        is_here: bool,
    ) -> Vec<(ConnectionId, ServerMessage)> {
        if follower.presence.is_none() {
            return vec![];
        }
        let others = self.followers.iter();
        let others = others.filter(|f| f.person != follower.person && f.presence.is_some());
        let tell = |other: &Follower| {
            let presence = follower.presence.clone().filter(|_| is_here);
            (
                other.connection,
                person(other.channel, follower.person, presence),
            )
        };
        others.map(tell).collect()
    }
}

fn person(channel: u64, person: u64, presence: Option<Presence>) -> ServerMessage {
    ServerMessage::Person {
        channel,
        person,
        presence,
    }
}

/// See `Server::with_max_array_size`
pub const DEFAULT_MAX_ARRAY_SIZE: usize = 1 << 30;

pub struct Server<S> {
    storage: S,
    name: String,
    token: String,
    login: Option<LoginInfo>,
    max_size: usize,
    max_array_size: usize,
    checkpoint_distance: usize,
    /// In milliseconds
    keep_history: Option<u64>,
    /// In milliseconds
    keep_trash: Option<u64>,
    /// In milliseconds since 1970, or 0 if nobody has told
    now: u64,
    /// The last name that was used in the trash, without the number at the end, and that number
    last_deleted: (String, u64),
    connections: BTreeMap<ConnectionId, Connection>,
    last_connection: ConnectionId,
    /// The documents that someone follows
    documents: BTreeMap<String, OpenDocument>,
    follows: Follows,
    rights: AllRights,
    deleted: DeletedItems,
    actions: Vec<Action>,
}

fn error(code: ErrorCode, text: impl ToString) -> RemoteError {
    RemoteError::new(code, text)
}

fn storage_error(e: io::Error) -> RemoteError {
    let code = match e.kind() {
        io::ErrorKind::NotFound => ErrorCode::NotFound,
        io::ErrorKind::AlreadyExists => ErrorCode::AlreadyExists,
        _ => ErrorCode::Storage,
    };
    error(code, e)
}

fn is_missing(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

fn check_path(path: &str) -> Result<(), RemoteError> {
    let is_valid = |name: &str| {
        !matches!(name, "" | "." | "..") && !name.contains(|c: char| c == '\\' || c.is_control())
    };
    match path.split('/').all(is_valid) {
        true => Ok(()),
        false => Err(error(ErrorCode::InvalidPath, "invalid path")),
    }
}

/// Takes the same time wherever the difference is, so that a token can't be guessed byte by byte
fn is_same(a: &str, b: &str) -> bool {
    let difference = a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b));
    a.len() == b.len() && difference == 0
}

impl<S: Storage> Server<S> {
    /// Clients have to know the token. An empty one lets everyone in who sends an empty one.
    pub fn new(storage: S, name: &str, token: &str, max_size: usize) -> Server<S> {
        let mut server = Server {
            storage,
            name: name.to_string(),
            token: token.to_string(),
            login: None,
            max_size,
            max_array_size: DEFAULT_MAX_ARRAY_SIZE,
            checkpoint_distance: Journal::CHECKPOINT_DISTANCE,
            keep_history: None,
            keep_trash: None,
            now: 0,
            last_deleted: (String::new(), 0),
            connections: BTreeMap::new(),
            last_connection: 0,
            documents: BTreeMap::new(),
            follows: Follows::default(),
            rights: AllRights::default(),
            deleted: DeletedItems::new(),
            actions: vec![],
        };
        server.load_rights();
        server
    }

    /// Who may do what where no document says anything (SP27). By default, everybody may write, and nobody manages everything.
    #[must_use]
    pub fn with_rights(mut self, config: RightsConfig) -> Self {
        self.rights.config = config;
        self
    }

    /// The number of bytes that an array can have after a change by a client. A few bytes can describe a very large
    /// one, so without a limit, anyone could fill the memory.
    pub fn with_max_array_size(mut self, size: usize) -> Self {
        self.max_array_size = size;
        self
    }

    /// Add a checkpoint (SP12) to a document after this number of bytes. Only tests need another one.
    pub fn with_checkpoint_distance(mut self, distance: usize) -> Self {
        self.checkpoint_distance = distance;
        self
    }

    /// Remove history from documents (SP11) that is older than this, in milliseconds. By default, everything is kept.
    /// Call `tick` from time to time.
    pub fn with_history(mut self, keep: Option<u64>) -> Self {
        self.keep_history = keep;
        self
    }

    /// Remove documents for good that were deleted longer ago than this, in milliseconds. By default, they stay in the
    /// trash until somebody removes them there. Call `tick` from time to time.
    pub fn with_trash(mut self, keep: Option<u64>) -> Self {
        self.keep_trash = keep;
        self
    }

    /// Tell the time, in milliseconds since 1970. The trash needs it. If old history is removed, transactions get it that
    /// don't have one.
    pub fn set_time(&mut self, now: u64) {
        self.now = now;
    }

    /// Remove old history from the documents that are open, if that is wanted. For the others, this happens when somebody
    /// opens them. Clients that have such a document open have to connect again, and receive it from the start.
    ///
    /// Also remove what is in the trash for too long, if that is wanted. Once an hour is often enough.
    pub fn tick(&mut self) -> Vec<Action> {
        self.remove_old_trash();
        for path in self.documents.keys().cloned().collect::<Vec<_>>() {
            let Some(open) = self.documents.remove(&path) else {
                continue;
            };
            if self.compact(&path, &open.document).is_none() {
                self.documents.insert(path, open);
                continue;
            }
            self.follows.changed(&path);
            let text = "the server has removed old history from the document";
            self.refuse_followers(open, &error(ErrorCode::TryLater, text));
        }
        std::mem::take(&mut self.actions)
    }

    fn remove_old_trash(&mut self) {
        let Some(limit) = self.keep_trash.and_then(|keep| self.now.checked_sub(keep)) else {
            return;
        };
        let names = self.storage.trash().unwrap_or_else(|e| {
            log::warn!("can't look into the trash: {e}");
            vec![]
        });
        for name in names {
            if time_of(&name).is_some_and(|time| time < limit) {
                let path = format!("{TRASH}/{name}");
                match self.remove_for_good(&path) {
                    Ok(()) => log::info!("removed {path}, because it is old"),
                    Err(e) => log::warn!("can't remove {path}: {e}"),
                }
            }
        }
    }

    /// Remove old history, and return the new document if there was any
    fn compact(&mut self, path: &str, document: &Document) -> Option<Document> {
        let keep = self.keep_history?;
        // Clients have to load the document again, so do more at once instead of a bit every hour
        let limit = self.now.checked_sub(keep.saturating_add(keep / 4))?;
        if document.journal.oldest_time()? >= limit {
            return None;
        }
        let revision = document.journal.revision_at(self.now - keep);
        let new = match document.compact(revision) {
            Ok(new) => new?,
            Err(e) => {
                log::warn!("can't remove old history from {path}: {e}");
                return None;
            }
        };
        let mut data = vec![];
        let result = new.write(&mut data);
        if let Err(e) = result.and_then(|()| self.storage.replace(path, &data)) {
            log::warn!("can't replace {path}, to remove old history: {e}");
            return None;
        }
        let old_size = document.journal.file_length();
        log::info!(
            "removed old history from {path}, which had {old_size} bytes and has {} now",
            data.len()
        );
        Some(new)
    }

    /// Everyone who has a document open has to connect again, which reads the file
    fn refuse_followers(&mut self, open: OpenDocument, e: &RemoteError) {
        for follower in open.followers {
            if self.connections.contains_key(&follower.connection) {
                self.refuse(follower.connection, 0, e.clone());
            }
        }
    }

    /// Let people in who have logged in. An empty token doesn't let everyone in any more, but one that is set
    /// can still be used.
    #[must_use]
    pub fn with_login(self, login: LoginInfo) -> Server<S> {
        let login = Some(login);
        Server { login, ..self }
    }

    pub fn storage(&self) -> &S {
        &self.storage
    }

    pub fn into_storage(self) -> S {
        self.storage
    }

    pub fn connect(&mut self) -> ConnectionId {
        self.last_connection += 1;
        self.connections
            .insert(self.last_connection, Connection::default());
        self.last_connection
    }

    /// Call this before doing any of the actions that the other functions have returned, and do those that this
    /// returns instead. Only then are the changes stored, and may others know about them.
    ///
    /// This takes much longer than everything else, and just as long for many changes as for one. So handle all
    /// messages that have arrived first, and then call it once with all actions.
    pub fn sync(&mut self, mut actions: Vec<Action>) -> Vec<Action> {
        if let Err(e) = self.storage.sync() {
            // Nobody knows what is stored now, and nobody was told anything. All clients have to connect again.
            // They find out what became of their changes, and the documents are read again.
            actions.retain(|action| !matches!(action, Action::Send(..)));
            self.documents.clear();
            self.load_rights_again();
            for connection in self.connections.keys().copied().collect::<Vec<_>>() {
                self.refuse(connection, 0, error(ErrorCode::Storage, &e));
            }
            actions.append(&mut self.actions);
        }
        actions
    }

    /// Tell that a connection is closed, and return what to tell the others. It is fine if the server knows
    /// already.
    pub fn disconnect(&mut self, connection: ConnectionId) -> Vec<Action> {
        self.remove(connection);
        std::mem::take(&mut self.actions)
    }

    fn remove(&mut self, connection: ConnectionId) {
        if let Some(state) = self.connections.remove(&connection) {
            for (number, channel) in state.channels {
                self.unfollow(connection, number, &channel.path);
            }
            self.follows.remove_all(connection);
        }
    }

    fn unfollow(&mut self, connection: ConnectionId, channel: u64, path: &str) {
        let Some(open) = self.documents.get_mut(path) else {
            return;
        };
        let is_this = |f: &Follower| f.connection == connection && f.channel == channel;
        if let Some(index) = open.followers.iter().position(is_this) {
            let follower = open.followers.remove(index);
            for (to, message) in open.tell_others(&follower, false) {
                self.send(to, 0, message);
            }
        }
        if self
            .documents
            .get(path)
            .is_some_and(|o| o.followers.is_empty())
        {
            self.documents.remove(path);
        }
    }

    /// Handle a message, and return what to do. A message from a connection that is closed is ignored.
    pub fn receive(&mut self, connection: ConnectionId, bytes: &[u8]) -> Vec<Action> {
        if let Some(state) = self.connections.get(&connection) {
            if state.waiting.is_some() {
                let e = error(ErrorCode::Malformed, "the token has not been checked yet");
                self.refuse(connection, 0, e);
                return std::mem::take(&mut self.actions);
            }
            let is_connected = state.session.is_some();
            match self.decode(bytes, is_connected) {
                Ok((request, message)) => self.handle(connection, request, message),
                Err(e) => self.refuse(connection, 0, e),
            }
        }
        std::mem::take(&mut self.actions)
    }

    fn decode(
        &self,
        bytes: &[u8],
        is_connected: bool,
    ) -> Result<(u64, Option<ClientMessage>), RemoteError> {
        let malformed = |text: &str| Err(error(ErrorCode::Malformed, text));
        if bytes.len() > self.max_size {
            return malformed("the message is too large");
        }
        let decoded = ClientMessage::decode(bytes);
        let (request, message) = decoded.map_err(|e| error(ErrorCode::Malformed, e))?;
        if matches!(message, Some(ClientMessage::Connect { .. })) == is_connected {
            return malformed("exactly the first message must be Connect");
        }
        Ok((request, message))
    }

    fn send(&mut self, connection: ConnectionId, request: u64, message: ServerMessage) {
        let action = Action::Send(connection, message.encode(request));
        self.actions.push(action);
    }

    /// Send an error and close the connection
    fn refuse(&mut self, connection: ConnectionId, request: u64, e: RemoteError) {
        self.send(connection, request, ServerMessage::Error(e));
        self.actions.push(Action::Close(connection));
        self.remove(connection);
    }

    fn handle(&mut self, connection: ConnectionId, request: u64, message: Option<ClientMessage>) {
        let result = match message {
            None => Err(error(ErrorCode::Unsupported, "unknown message type")),
            Some(ClientMessage::Connect {
                versions,
                token,
                session,
                number,
                ..
            }) => {
                let Some(version) = choose_version(versions) else {
                    let code = ErrorCode::Version {
                        lowest: PROTOCOL_VERSION,
                        highest: PROTOCOL_VERSION,
                    };
                    let e = error(code, "the server and the client have no version in common");
                    return self.refuse(connection, request, e);
                };
                let waiting = Waiting {
                    request,
                    version,
                    session,
                    number,
                };
                let has_shared_token = !self.token.is_empty() || self.login.is_none();
                if has_shared_token && is_same(&token, &self.token) {
                    return self.let_in(connection, waiting, None);
                }
                if self.login.is_none() || token.is_empty() {
                    let e = self.token_error("wrong token");
                    return self.refuse(connection, request, e);
                }
                if let Some(state) = self.connections.get_mut(&connection) {
                    state.waiting = Some(waiting);
                    self.actions.push(Action::Check(connection, token));
                }
                return;
            }
            Some(ClientMessage::List { path, details }) => {
                if !path.is_empty()
                    && let Err(e) = check_path(&path)
                {
                    return self.send(connection, request, ServerMessage::Error(e));
                }
                let list = ListRequest {
                    path,
                    details: details.and(Details::ALL),
                    below: false,
                    purpose: Purpose::List,
                    connection,
                    request,
                };
                return self.list(list);
            }
            Some(ClientMessage::Follow {
                path,
                below,
                details,
            }) => {
                if !path.is_empty()
                    && let Err(e) = check_path(&path)
                {
                    return self.send(connection, request, ServerMessage::Error(e));
                }
                let details = details.and(Details::ALL);
                if !self
                    .follows
                    .add((connection, request), &path, below, details)
                {
                    let text = "too many directories are followed, or one with the same id";
                    let e = error(ErrorCode::Malformed, text);
                    return self.refuse(connection, request, e);
                }
                return self.list(ListRequest {
                    path,
                    details,
                    below,
                    purpose: Purpose::Follow,
                    connection,
                    request,
                });
            }
            Some(ClientMessage::Unfollow { follow }) => {
                self.follows.remove((connection, follow));
                Ok(ServerMessage::Done)
            }
            Some(ClientMessage::Create { path, operations }) => {
                self.create(&self.person(connection), &path, &operations)
            }
            Some(ClientMessage::Move { path, id, new_path }) => {
                let result = self.move_to(&self.person(connection), &path, id, &new_path);
                if result.is_ok() {
                    log::info!("{}moved {path} to {new_path}", self.who(connection));
                }
                result.map(|()| ServerMessage::Done)
            }
            Some(ClientMessage::Delete { path, id }) => {
                let result = self.delete(&self.person(connection), &path, id);
                if result.is_ok() {
                    log::info!("{}deleted {path}", self.who(connection));
                }
                result.map(|()| ServerMessage::Done)
            }
            Some(ClientMessage::Open {
                path,
                id,
                revision,
                hash,
            }) => match self.open(connection, request, path, id, revision, hash) {
                Ok(()) => return,
                Err(e) => Err(e),
            },
            Some(ClientMessage::Submit {
                channel,
                transactions,
                places,
                revision,
            }) => {
                return self.submit(
                    connection,
                    request,
                    channel,
                    &transactions,
                    places,
                    revision,
                );
            }
            Some(ClientMessage::Close { channel }) => {
                self.close(connection, channel);
                Ok(ServerMessage::Done)
            }
            Some(ClientMessage::Present {
                channel,
                presence,
                revision,
            }) => match self.present(connection, channel, presence, revision) {
                Ok(()) => Ok(ServerMessage::Done),
                Err(e) if e.code == ErrorCode::NotFound => Err(e),
                Err(e) => return self.refuse(connection, request, e),
            },
        };
        let reply = result.unwrap_or_else(ServerMessage::Error);
        self.send(connection, request, reply);
    }

    fn token_error(&self, text: &str) -> RemoteError {
        RemoteError {
            login: self.login.clone().map(Box::new),
            ..error(ErrorCode::Token, text)
        }
    }

    /// The answer to `Action::Check`. It is ignored if the connection is closed by now.
    pub fn checked(
        &mut self,
        connection: ConnectionId,
        result: Result<Person, RemoteError>,
    ) -> Vec<Action> {
        let state = self.connections.get_mut(&connection);
        if let Some(waiting) = state.and_then(|s| s.waiting.take()) {
            let request = waiting.request;
            match result {
                Ok(person) => match self.with_own_name(person) {
                    Ok(person) => self.let_in(connection, waiting, Some(person)),
                    Err(e) => {
                        log::warn!("can't store the name of somebody: {e}");
                        let e = error(ErrorCode::TryLater, "the name can't be stored");
                        self.refuse(connection, request, e);
                    }
                },
                Err(e) if e.code == ErrorCode::Token => {
                    let e = self.token_error(&e.text);
                    self.refuse(connection, waiting.request, e);
                }
                Err(e) => self.refuse(connection, waiting.request, e),
            }
        }
        std::mem::take(&mut self.actions)
    }

    /// Nobody gets a name that belongs to somebody else
    fn with_own_name(&mut self, person: Person) -> io::Result<Person> {
        let people = self.storage.people();
        let name = people.choose(&person.id, &person.name);
        if people.names(&person.id).last() != Some(&name) {
            self.storage.add_name(&person.id, &name)?;
            log::info!("{:?} is the name of {:?} now", name, person.id);
        }
        Ok(Person { name, ..person })
    }

    /// Close a connection whose token is not valid any more. The client can connect again with a new one.
    pub fn expire(&mut self, connection: ConnectionId) -> Vec<Action> {
        if self.connections.contains_key(&connection) {
            let e = self.token_error("the login has expired");
            self.refuse(connection, 0, e);
        }
        std::mem::take(&mut self.actions)
    }

    fn let_in(&mut self, connection: ConnectionId, waiting: Waiting, person: Option<Person>) {
        let Waiting {
            request,
            version,
            session,
            number,
        } = waiting;
        // Nobody may end the connection of somebody else. But the same client can also log in as another
        // person, while messages from before are on the way. If both were let in, those could be stored twice.
        let id = |person: &Option<Person>| person.as_ref().map(|p| p.id.clone());
        let is_other = |c: &Connection| {
            c.session.is_some_and(|(s, _)| s == session) && id(&c.person) != id(&person)
        };
        if self.connections.values().any(is_other) {
            let e = error(ErrorCode::TryLater, "somebody else is still connected");
            return self.refuse(connection, request, e);
        }
        if !self.replace_older(connection, session, number) {
            let e = error(ErrorCode::Replaced, "there is a newer connection");
            return self.refuse(connection, request, e);
        }
        let names = person.as_ref().map(|p| self.storage.people().names(&p.id));
        let names = names.unwrap_or_default().iter().rev().cloned().collect();
        if let Some(state) = self.connections.get_mut(&connection) {
            state.person = person;
        }
        let connected = ServerMessage::Connected {
            version,
            server: self.name.clone(),
            max_size: self.max_size as u64,
            operations: Operation::known_ids().collect(),
            names,
        };
        self.send(connection, request, connected);
    }

    /// Older connections of the same client may still have messages on the way. The client doesn't know
    /// whether those arrived, and will send them again, so they must not be used any more.
    /// Returns false if this is an older connection itself, whose first message came late.
    fn replace_older(&mut self, connection: ConnectionId, session: Uuid, number: u64) -> bool {
        let is_newer = |c: &Connection| c.session.is_some_and(|(s, n)| s == session && n >= number);
        if self.connections.values().any(is_newer) {
            return false;
        }
        let is_old = |c: &Connection| c.session.is_some_and(|(s, _)| s == session);
        let old = self.connections.iter().filter(|(_, c)| is_old(c));
        for id in old.map(|(id, _)| *id).collect::<Vec<_>>() {
            let e = error(ErrorCode::Replaced, "replaced by a new connection");
            self.refuse(id, 0, e);
        }
        if let Some(state) = self.connections.get_mut(&connection) {
            state.session = Some((session, number));
        }
        true
    }

    fn list(&mut self, list: ListRequest) {
        if let Some(result) = self.storage.list(&list) {
            self.use_list(&list, result);
        }
    }

    fn use_list(&mut self, list: &ListRequest, result: io::Result<Vec<Entry>>) {
        let id = (list.connection, list.request);
        let person = self.person(list.connection);
        let mut result = result;
        if list.purpose != Purpose::Appeared {
            if !self.can_see(&person, &list.path) {
                result = Err(io::ErrorKind::NotFound.into());
            }
            if let Ok(entries) = &mut result {
                self.leave_out(&person, &list.path, entries);
            }
        }
        match list.purpose {
            Purpose::List => self.send_list(list, result),
            Purpose::Follow => {
                // What isn't there can still be made
                let is_missing = result.as_ref().is_err_and(is_missing);
                let result = if is_missing { Ok(vec![]) } else { result };
                if result.is_err() {
                    self.follows.remove(id);
                }
                self.send_list(list, result);
                self.follows.listed(id, vec![]);
            }
            Purpose::Appeared => {
                if let Err(e) = result.as_ref()
                    && !is_missing(e)
                {
                    log::warn!("can't tell what is in {}: {e}", list.path);
                }
                let mut entries = result.unwrap_or_default();
                if !list.path.is_empty() {
                    for entry in &mut entries {
                        entry.name.insert(0, '/');
                        entry.name.insert_str(0, &list.path);
                    }
                }
                self.follows.listed(id, entries);
            }
        }
    }

    /// Tell those who follow directories what has changed there, if it is time for that. Call it after the other functions, and
    /// before `sync`. If nobody calls any, `next_time` says when there is something to tell.
    pub fn tell(&mut self) -> Vec<Action> {
        if self.follows.is_empty() {
            return vec![];
        }
        while let Some(((connection, request), path)) = self.follows.next_list() {
            let follow = self.follows.get((connection, request));
            let Some((details, below)) = follow.map(|f| (f.details, f.below)) else {
                continue;
            };
            self.list(ListRequest {
                path,
                details,
                below,
                purpose: Purpose::Appeared,
                connection,
                request,
            });
        }
        // Many can follow the same
        let mut known = BTreeMap::new();
        let due = self.follows.due(self.now);
        let details = due.iter().filter_map(|id| self.follows.get(*id));
        let details = details.fold(Details::NONE, |all, follow| all.or(follow.details));
        for id in due {
            self.tell_one(id, details, &mut known);
        }
        std::mem::take(&mut self.actions)
    }

    /// When to call `tell` next, in milliseconds since 1970
    pub fn next_time(&self) -> Option<u64> {
        self.follows.next_time(self.now)
    }

    /// `all_details` are those that anybody wants
    fn tell_one(
        &mut self,
        id: FollowId,
        all_details: Details,
        known: &mut BTreeMap<String, Option<Entry>>,
    ) {
        let news = self.follows.take_news(id, self.now);
        let Some(follow) = self.follows.get(id) else {
            return;
        };
        let (directory, details) = (follow.path.clone(), follow.details);
        let person = self.person(id.0);
        let inside = |path: &str| {
            let rest = path.strip_prefix(&directory).unwrap_or(path);
            rest.strip_prefix('/').unwrap_or(rest).to_string()
        };
        let gone = news.gone.iter().map(|path| Change::Gone {
            path: inside(path),
            is_directory: true,
        });
        let mut changes: Vec<Change> = gone.collect();
        let mut found = news.found;
        found.retain(|entry| !news.changed.contains(&entry.name));
        self.leave_out(&person, "", &mut found);
        let found = found.into_iter();
        changes.extend(found.map(|entry| {
            let name = inside(&entry.name);
            Change::Is(Entry { name, ..entry })
        }));
        for path in news.changed {
            if !known.contains_key(&path) {
                match self.describe(&path, all_details) {
                    Ok(entry) => _ = known.insert(path.clone(), entry),
                    Err(e) => {
                        log::warn!("can't tell what has changed about {path}: {e}");
                        continue;
                    }
                }
            }
            let is_directory = known[&path].as_ref().is_some_and(|e| e.is_directory);
            if !self.is_visible(&person, &path, is_directory, &mut BTreeMap::new()) {
                continue;
            }
            let name = inside(&path);
            changes.push(match &known[&path] {
                Some(entry) => Change::Is(Entry {
                    name,
                    ..entry.clone()
                }),
                None => Change::Gone {
                    path: name,
                    is_directory: false,
                },
            });
        }
        if !changes.is_empty() {
            let message = ServerMessage::Changed {
                follow: id.1,
                changes,
                details,
            };
            self.send(id.0, 0, message);
        }
    }

    /// Everything that a list has about something. What is open doesn't have to be read.
    fn describe(&mut self, path: &str, details: Details) -> io::Result<Option<Entry>> {
        let details = match self.documents.contains_key(path) {
            true => details.and(Details::FILE),
            false => details,
        };
        let mut entry = self.storage.find(path, details)?;
        if let (Some(entry), Some(open)) = (&mut entry, self.documents.get(path)) {
            let document = &open.document;
            let document_type =
                document.string_attribute(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE);
            entry.kind = Some(Kind::Document {
                id: document.id(),
                document_type: document_type.map(str::to_string),
            });
            entry.last_change = Some(LastChange::of(&document.journal));
        }
        Ok(entry)
    }

    /// Something is about to be made here. Returns the directories above it that are missing.
    fn missing_directories(&mut self, path: &str) -> Vec<String> {
        if self.follows.is_empty() {
            return vec![];
        }
        let ends: Vec<_> = path.match_indices('/').map(|(i, _)| i).collect();
        let mut missing = vec![];
        for end in ends.into_iter().rev() {
            if !matches!(self.storage.find(&path[..end], Details::NONE), Ok(None)) {
                break;
            }
            missing.push(path[..end].to_string());
        }
        missing
    }

    fn send_list(&mut self, list: &ListRequest, result: io::Result<Vec<Entry>>) {
        let message = match result {
            Ok(mut entries) => {
                entries.sort();
                let details = list.details;
                ServerMessage::Listing { entries, details }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && list.path == TRASH => {
                // It is made when it is needed
                ServerMessage::Listing {
                    entries: vec![],
                    details: list.details,
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let person = self.person(list.connection);
                ServerMessage::Error(self.not_found(&person, &list.path, None))
            }
            Err(e) => ServerMessage::Error(storage_error(e)),
        };
        self.send(list.connection, list.request, message);
    }

    /// The result of `Storage::list`, if that didn't return it at once
    pub fn listed(&mut self, list: &ListRequest, result: io::Result<Vec<Entry>>) -> Vec<Action> {
        if self.connections.contains_key(&list.connection) {
            self.use_list(list, result);
        }
        std::mem::take(&mut self.actions)
    }

    fn create(
        &mut self,
        person: &Person,
        path: &str,
        operations: &[u8],
    ) -> Result<ServerMessage, RemoteError> {
        check_path(path)?;
        if is_in_trash(path) {
            let text = "nothing can be made in the trash";
            return Err(error(ErrorCode::InvalidPath, text));
        }
        self.check_new_place(person, path)?;
        let mut data = vec![];
        Journal::new().write(&mut data).map_err(storage_error)?;
        data.extend(operations);
        let document = Document::read_with_limit(&mut data.as_slice(), self.max_array_size);
        let document = document.map_err(|e| error(ErrorCode::InvalidDocument, e))?;
        if document.id().is_none() {
            let text = "the document has no id";
            return Err(error(ErrorCode::InvalidDocument, text));
        }
        let rights = match folder_of(path) {
            Some(folder) => {
                let rights = self.check_rights(path, &document);
                let rights = rights.map_err(|e| error(ErrorCode::InvalidDocument, e))?;
                self.use_rights();
                Some((folder, rights, self.views(&[folder])))
            }
            None => None,
        };
        let missing = self.missing_directories(path);
        match self.storage.create(path, &data) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                // It may have been made by the same client, which didn't get the reply and tries again
                let is_same = match self.documents.get(path) {
                    Some(open) => starts_with(&open.document.journal, &document),
                    None => {
                        let existing = self.storage.read(path).map_err(storage_error)?;
                        Journal::load(&mut existing.as_slice())
                            .is_ok_and(|(journal, _)| starts_with(&journal, &document))
                    }
                };
                is_same.then_some(()).ok_or(storage_error(e))?;
            }
            result => {
                result.map_err(storage_error)?;
                missing.iter().for_each(|p| self.follows.changed(p));
                self.follows.changed(path);
                if let Some((folder, rights, views)) = rights {
                    self.rights.insert(path, rights);
                    self.folders_changed(&views, &[folder]);
                }
            }
        }
        Ok(ServerMessage::Done)
    }

    /// Who does something, for the log
    fn who(&self, connection: ConnectionId) -> String {
        let person = self.connections.get(&connection);
        let person = person.and_then(|c| c.person.as_ref());
        person.map_or(String::new(), |p| format!("{} ({}) ", p.name, p.id))
    }

    /// Whether there is something at a path, and it is the document with this id if there is one
    fn is_there(&mut self, path: &str, id: Option<Uuid>) -> Result<bool, RemoteError> {
        if let Some(open) = self.documents.get(path) {
            return Ok(id.is_none() || open.document.id() == id);
        }
        let details = id.map_or(Details::NONE, |_| Details::KIND);
        let found = self.storage.find(path, details).map_err(storage_error)?;
        Ok(match found {
            None => false,
            Some(_) if id.is_none() => true,
            Some(entry) => {
                matches!(entry.kind, Some(Kind::Document { id: found, .. }) if found == id)
            }
        })
    }

    /// Where something is now that was at this path before, if this person may know that
    fn find_moved(&mut self, person: &Person, path: &str, id: Option<Uuid>) -> Option<String> {
        let mut found = self.storage.moves().find(path).into_iter();
        found.find(|path| self.is_there(path, id).unwrap_or(false) && self.can_see(person, path))
    }

    fn not_found(&mut self, person: &Person, path: &str, id: Option<Uuid>) -> RemoteError {
        RemoteError {
            moved: self.find_moved(person, path, id),
            ..error(ErrorCode::NotFound, "there is nothing with this name")
        }
    }

    fn move_to(
        &mut self,
        person: &Person,
        path: &str,
        id: Option<Uuid>,
        new: &str,
    ) -> Result<(), RemoteError> {
        check_path(path)?;
        check_path(new)?;
        let invalid = |text| Err(error(ErrorCode::InvalidPath, text));
        if path == TRASH || is_in_trash(new) {
            return invalid("only deleting moves something to the trash");
        }
        let can_see = self.can_see(person, path);
        if !can_see || !self.is_there(path, id)? {
            let e = self.not_found(person, path, id);
            // The client may not have got the answer, and tries again
            let is_gone = !can_see || !self.is_there(path, None)?;
            let is_done = e.moved.as_deref() == Some(new) && is_gone;
            return is_done.then_some(()).ok_or(e);
        }
        if path == new {
            return Ok(());
        }
        if is_below(new, path) {
            return invalid("a folder can't be moved into itself");
        }
        if folder_of(path).is_some() != folder_of(new).is_some() {
            return invalid("a document with rights can't have another name");
        }
        self.check_right(person, path, Right::Write)?;
        self.check_new_place(person, new)?;
        if folder_of(path).is_some() {
            let data = self.storage.read(path).map_err(storage_error)?;
            let document = Document::read(&mut data.as_slice());
            let document = document.map_err(|e| error(ErrorCode::Storage, e))?;
            let result = self.check_rights(new, &document);
            result.map_err(|e| error(ErrorCode::InvalidDocument, e))?;
        }
        self.rename(path, new)
    }

    fn delete(&mut self, person: &Person, path: &str, id: Option<Uuid>) -> Result<(), RemoteError> {
        check_path(path)?;
        if !self.can_see(person, path) || !self.is_there(path, id)? {
            return match path {
                TRASH => Ok(()),
                _ => Err(self.not_found(person, path, id)),
            };
        }
        if is_in_trash(path) {
            self.check_removal(person, path)?;
            return self.remove_for_good(path);
        }
        self.check_right(person, path, Right::Write)?;
        let name = trash_name(self.now, 1);
        if self.last_deleted.0 != name {
            self.last_deleted = (name, 0);
        }
        // There can be others from before the server was started
        let new = loop {
            self.last_deleted.1 += 1;
            let name = trash_name(self.now, self.last_deleted.1);
            let directory = format!("{TRASH}/{name}");
            if !self.is_there(&directory, None)? {
                break format!("{directory}/{path}");
            }
        };
        self.rename(path, &new)
    }

    /// The open documents at a path or below it
    fn open_below(&self, path: &str) -> Vec<String> {
        // Between the two, there can be names such as `a.b` for `a`
        let below = self.documents.range(path.to_string()..);
        let below = below.take_while(|(p, _)| p.starts_with(path));
        let below = below.filter(|(p, _)| is_below(p, path));
        below.map(|(p, _)| p.clone()).collect()
    }

    fn rename(&mut self, path: &str, new: &str) -> Result<(), RemoteError> {
        let found = self.storage.find(path, Details::NONE);
        let is_directory = found.is_ok_and(|entry| entry.is_some_and(|e| e.is_directory));
        let missing = self.missing_directories(new);
        // The document with the rights for a folder changes what everybody may do there
        let folders = folder_of(path).zip(folder_of(new));
        let folders = folders.map(|(old, new)| [old, new]);
        let views = match &folders {
            Some(folders) => self.views(folders),
            None => self.views(&[path, new]),
        };
        self.storage.rename(path, new).map_err(storage_error)?;
        if let Some((directory, item)) = Deleted::split(new) {
            let deleted = (item.to_string(), self.storage.moves().last());
            self.deleted.insert(directory.to_string(), deleted);
        }
        self.note_gone(path, is_directory, &views);
        self.rights.rename(path, new);
        missing.iter().for_each(|p| self.follows.changed(p));
        match is_directory {
            true => self.follows.directory_appeared(new),
            false => self.follows.changed(new),
        }
        for old in self.open_below(path) {
            let new = after_move(&old, path, new).expect("it is below");
            let open = self.documents.remove(&old).expect("it was just found");
            let followers = open.followers.iter();
            let followers: Vec<_> = followers.map(|f| (f.connection, f.channel)).collect();
            self.documents.insert(new.clone(), open);
            for (connection, number) in followers {
                let state = self.connections.get_mut(&connection);
                let Some(channel) = state.and_then(|s| s.channels.get_mut(&number)) else {
                    continue;
                };
                channel.path.clone_from(&new);
                let channel = channel.clone();
                // Whoever may not read it there doesn't hear where it is
                let person = self.person(connection);
                if self.right_of(&person, &new) != Right::None {
                    let moved = ServerMessage::Moved {
                        channel: number,
                        path: Some(new.clone()),
                    };
                    self.send(connection, 0, moved);
                }
                self.check_channel(connection, number, &channel);
            }
        }
        match folders {
            Some(folders) => self.folders_changed(&views, &folders),
            None => {
                self.update_views(&views, &[path, new]);
                if is_directory {
                    self.rights_changed();
                }
            }
        }
        Ok(())
    }

    fn note_gone(&mut self, path: &str, is_directory: bool, views: &Views) {
        match is_directory {
            true => (self.follows).directory_gone(path, |id| views.knew(path, id)),
            false => self.follows.changed(path),
        }
        // Directories of the trash are removed when nothing is in them any more
        if is_in_trash(path) && !self.follows.is_empty() {
            let ends = path.match_indices('/').map(|(i, _)| i);
            for directory in ends.map(|end| &path[..end]) {
                if matches!(self.storage.find(directory, Details::NONE), Ok(None)) {
                    (self.follows).directory_gone(directory, |id| views.knew(directory, id));
                }
            }
        }
    }

    fn remove_for_good(&mut self, path: &str) -> Result<(), RemoteError> {
        let found = self.storage.find(path, Details::NONE);
        let is_directory = found.is_ok_and(|entry| entry.is_some_and(|e| e.is_directory));
        let folder = folder_of(path);
        let views = self.views(&[folder.unwrap_or(path)]);
        self.storage.remove(path).map_err(storage_error)?;
        self.note_gone(path, is_directory, &views);
        self.rights.remove(path);
        for path in self.open_below(path) {
            let open = self.documents.remove(&path).expect("it was just found");
            for follower in open.followers {
                if let Some(state) = self.connections.get_mut(&follower.connection) {
                    state.channels.remove(&follower.channel);
                }
                let gone = ServerMessage::Moved {
                    channel: follower.channel,
                    path: None,
                };
                self.send(follower.connection, 0, gone);
            }
        }
        self.deleted
            .retain(|directory, _| !is_below(directory, path));
        match folder {
            Some(folder) => self.folders_changed(&views, &[folder]),
            None => {
                self.update_views(&views, &[path]);
                if is_directory {
                    self.rights_changed();
                }
            }
        }
        Ok(())
    }

    /// The client may not know yet that the document of a channel was removed. But it can't use one that never existed.
    fn unknown_channel(&self, connection: ConnectionId, channel: u64) -> RemoteError {
        let state = self.connections.get(&connection);
        match state.is_some_and(|s| (1..=s.last_channel).contains(&channel)) {
            true => error(ErrorCode::NotFound, "the document is closed"),
            false => error(ErrorCode::Malformed, "unknown channel"),
        }
    }

    fn load(&mut self, path: &str) -> Result<OpenDocument, RemoteError> {
        let data = self.storage.read(path).map_err(storage_error)?;
        let loaded = Document::load(&mut data.as_slice());
        let loaded = loaded.map_err(|e| error(ErrorCode::Storage, e))?;
        let mut document = loaded.document;
        // What is stored may be larger, if the limit was different before
        document.set_max_array_size(self.max_array_size);
        match loaded.problem {
            None => {}
            Some(Problem::Torn) => {
                // Nobody was told that this had been accepted
                let length = document.journal.file_length() as u64;
                let result = self.storage.truncate(path, length);
                result.map_err(storage_error)?;
                self.follows.changed(path);
            }
            Some(problem) => return Err(error(ErrorCode::Storage, problem)),
        }
        // Nobody has it open, so nobody has to load it again
        if let Some(new) = self.compact(path, &document) {
            document = new;
            self.follows.changed(path);
        }
        Ok(OpenDocument {
            hash: document.journal.running_hash(document.num_operations()),
            document,
            followers: vec![],
            last_person: 0,
        })
    }

    fn open(
        &mut self,
        connection: ConnectionId,
        request: u64,
        path: String,
        id: Option<Uuid>,
        revision: u64,
        hash: Option<Hash>,
    ) -> Result<(), RemoteError> {
        check_path(&path)?;
        let person = self.person(connection);
        let right = self.right_of(&person, &path);
        if right < Right::Read {
            return Err(self.not_found(&person, &path, id));
        }
        let loaded = match self.documents.contains_key(&path) {
            true => None,
            false => match self.load(&path) {
                Err(e) if e.code == ErrorCode::NotFound => {
                    return Err(self.not_found(&person, &path, id));
                }
                result => Some(result?),
            },
        };
        let open = loaded.as_ref().or(self.documents.get(&path));
        if id.is_some() && open.is_some_and(|open| open.document.id() != id) {
            // Another document may have the path of one that was moved
            let e = self.not_found(&person, &path, id);
            if e.moved.is_some() {
                return Err(e);
            }
        }
        if let Some(document) = loaded {
            self.documents.insert(path.clone(), document);
        }
        let (Some(open), Some(state)) = (
            self.documents.get_mut(&path),
            self.connections.get_mut(&connection),
        ) else {
            return Ok(());
        };
        state.last_channel += 1;
        let channel = state.last_channel;
        state.channels.insert(channel, Channel { path, right });
        open.last_person += 1;
        open.followers.push(Follower {
            connection,
            channel,
            person: open.last_person,
            presence: None,
        });

        let journal = &open.document.journal;
        let is_known = |revision: &usize| {
            *revision <= journal.len()
                && journal.is_boundary(*revision)
                && Some(journal.hash_at(*revision)) == hash
        };
        let revision = usize::try_from(revision).ok();
        let start = revision.filter(is_known).unwrap_or(0);
        let mut hash = journal.running_hash(start);
        let messages = appended(journal, start..journal.len(), &mut hash, self.max_size);
        let opened = ServerMessage::Opened {
            channel,
            id: open.document.id(),
            start: start as u64,
            current: journal.len() as u64,
        };
        self.send(connection, request, opened);
        self.send(connection, 0, ServerMessage::May { channel, right });
        for message in messages {
            self.send(connection, 0, message.for_channel(channel));
        }
        Ok(())
    }

    fn close(&mut self, connection: ConnectionId, channel: u64) {
        let state = self.connections.get_mut(&connection);
        if let Some(found) = state.and_then(|s| s.channels.remove(&channel)) {
            self.unfollow(connection, channel, &found.path);
        }
    }

    fn present(
        &mut self,
        connection: ConnectionId,
        channel: u64,
        mut presence: Presence,
        revision: u64,
    ) -> Result<(), RemoteError> {
        let malformed = |text| Err(error(ErrorCode::Malformed, text));
        if presence.name.len() > Presence::MAX_NAME || presence.nodes.len() > Presence::MAX_NODES {
            return malformed("the presence is too large");
        }
        let state = self.connections.get(&connection);
        if let Some(person) = state.and_then(|s| s.person.as_ref()) {
            presence.name.clone_from(&person.name);
        } else if self.storage.people().owner(&presence.name).is_some() {
            presence.name.clear();
        }
        let found = state.and_then(|s| s.channels.get(&channel));
        let Some(open) = found.and_then(|c| self.documents.get_mut(&c.path)) else {
            return Err(self.unknown_channel(connection, channel));
        };
        if let Some(selection) = presence.selection {
            presence.selection = selection_now(&open.document, selection, revision);
        }
        let is_this = |f: &&mut Follower| f.connection == connection && f.channel == channel;
        let Some(this) = open.followers.iter_mut().find(is_this) else {
            return malformed("unknown channel");
        };
        if this.presence.as_ref() == Some(&presence) {
            // The others have moved its selection already
            return Ok(());
        }
        let is_new = this.presence.is_none();
        this.presence = Some(presence);
        let this = this.clone();
        let mut messages = open.tell_others(&this, true);
        if is_new {
            let others = open.followers.iter();
            let others = others.filter(|f| f.person != this.person && f.presence.is_some());
            let others = others.map(|f| person(channel, f.person, f.presence.clone()));
            messages.extend(others.map(|message| (connection, message)));
        }
        for (to, message) in messages {
            self.send(to, 0, message);
        }
        Ok(())
    }

    fn submit(
        &mut self,
        connection: ConnectionId,
        request: u64,
        channel: u64,
        bytes: &[u8],
        places: Vec<Place>,
        revision: Option<u64>,
    ) {
        let state = self.connections.get(&connection);
        let author = state.and_then(|s| s.person.as_ref().map(|p| p.name.clone()));
        let path = state.and_then(|s| s.channels.get(&channel));
        let path = path.map(|c| c.path.clone());
        let person = self.person(connection);
        let right = path.as_ref().map(|path| self.right_of(&person, path));
        let Some((path, open)) = path.and_then(|p| Some((p.clone(), self.documents.get_mut(&p)?)))
        else {
            let e = self.unknown_channel(connection, channel);
            return match e.code {
                ErrorCode::NotFound => self.send(connection, request, ServerMessage::Error(e)),
                _ => self.refuse(connection, request, e),
            };
        };
        let has_id = |o: &Operation| match o {
            Operation::Transaction { info, .. } | Operation::Snapshot { info } => info.id.is_some(),
            _ => false,
        };
        let submitted = match Journal::parse_operations(bytes) {
            Ok(j) if j.transactions().all(|t| has_id(&j.operations()[t.start])) => j,
            Ok(_) => {
                let e = error(ErrorCode::Malformed, "a transaction without an id");
                return self.refuse(connection, request, e);
            }
            Err(e) => return self.refuse(connection, request, error(ErrorCode::Malformed, e)),
        };

        let start = open.document.num_operations();
        // Without a revision, nobody can tell whether positions in arrays are right
        let mut moved = match revision {
            Some(_) => Moved::default(),
            None => Moved::nothing_known(),
        };
        let known = revision.unwrap_or(start as u64);
        if known > start as u64 {
            let e = error(ErrorCode::Malformed, "a revision that doesn't exist");
            return self.refuse(connection, request, e);
        }
        // What the client didn't know yet. It has no changes of its own there, because only one submission is
        // on its way at a time.
        let unknown = &open.document.journal.operations()[known as usize..];
        for (index, operation) in unknown.iter().enumerate() {
            moved.note(operation, known as usize + index + 1);
            moved.note_shift(operation);
        }
        let mut aliases = AliasMap::default();
        let mut places = places.into_iter();
        let mut count = 0;
        let mut rejected = None;
        if right < Some(Right::Write) {
            rejected = Some("you may only read this document".to_string());
        }
        // Small, so it can be copied before each change
        let old_rights = folder_of(&path).and_then(|_| self.rights.get(&path).cloned());
        let mut new_rights = None;
        for transaction in submitted.transactions() {
            if rejected.is_some() {
                break;
            }
            let document = &mut open.document;
            let before = old_rights.is_some().then(|| document.clone());
            // Those who have not logged in can write what they want there, but not the name of somebody who has
            let operations = &submitted.operations()[transaction.clone()];
            let is_taken = author.is_none()
                && authors(operations).any(|a| self.storage.people().owner(a).is_some());
            let origin = Origin {
                author: author.as_deref().or(is_taken.then_some("")),
                // Otherwise nobody would know when it is old. Those from before count as old as the next one.
                time: self.keep_history.map_or(0, |_| self.now),
            };
            let result = document.accept(
                &submitted,
                transaction,
                origin,
                &mut aliases,
                &mut places,
                &mut moved,
            );
            let mut result = result.map_err(|reason| reason.to_string());
            if let (Ok(()), Some(old), Some(before)) = (&result, &old_rights, before) {
                match Rights::check(document, old, self.storage.people()) {
                    Ok(rights) => new_rights = Some(rights),
                    Err(reason) => {
                        *document = before;
                        result = Err(reason);
                    }
                }
            }
            match result {
                Ok(()) => count += 1,
                Err(reason) => rejected = Some(reason),
            }
        }

        if count > 0 {
            let accepted = start..open.document.num_operations();
            let journal = &open.document.journal;
            let mut messages = appended(journal, accepted.clone(), &mut open.hash, self.max_size);
            if open.hash.piece_length() >= self.checkpoint_distance {
                open.document.add_checkpoint_with(open.hash.value());
                let journal = &open.document.journal;
                let checkpoint = accepted.end..journal.len();
                messages.extend(appended(journal, checkpoint, &mut open.hash, self.max_size));
            }
            let journal = &open.document.journal;
            let mut data = vec![];
            let result = journal
                .write_operations(start..journal.len(), &mut data)
                .and_then(|()| self.storage.append(&path, &data));
            if let Err(e) = result {
                // What is in memory is not what is stored. The clients have to connect again, which reads
                // the file.
                let e = storage_error(e);
                self.follows.changed(&path);
                if let Some(open) = self.documents.remove(&path) {
                    self.refuse_followers(open, &e);
                }
                return;
            }
            let is_author = |f: &Follower| (f.connection, f.channel) == (connection, channel);
            let has_typed = open.move_selections(accepted, is_author);
            let author = open.followers.iter().find(|f| has_typed && is_author(f));
            let people = author.map_or(vec![], |f| open.tell_others(f, true));
            let followers = open.followers.iter();
            let followers: Vec<_> = followers.map(|f| (f.connection, f.channel)).collect();
            for (follower, channel) in followers {
                for message in &messages {
                    self.send(follower, 0, message.for_channel(channel));
                }
            }
            for (follower, message) in people {
                self.send(follower, 0, message);
            }
            self.follows.changed(&path);
        }
        let reply = ServerMessage::Accepted { count, rejected };
        self.send(connection, request, reply);
        if let (Some(rights), Some(folder)) = (new_rights, folder_of(&path)) {
            let views = self.views(&[folder]);
            self.rights.insert(&path, rights);
            self.folders_changed(&views, &[folder]);
        }
    }
}

/// Those that operations name
fn authors(operations: &[Operation]) -> impl Iterator<Item = &str> {
    let authors = operations.iter().filter_map(|operation| match operation {
        Operation::Transaction { info, .. } | Operation::Snapshot { info } => Some(&info.author),
        Operation::AddComment { author, .. } => Some(author),
        _ => None,
    });
    authors.map(String::as_str).filter(|a| !a.is_empty())
}

/// Whether a journal starts with all operations of a document
fn starts_with(journal: &Journal, document: &Document) -> bool {
    let revision = document.journal.len();
    revision <= journal.len() && journal.hash_at(revision) == document.hash()
}

/// The contents of an `Appended` message
struct Chunk {
    revision: usize,
    hash: Hash,
    operations: Vec<u8>,
}

impl Chunk {
    fn for_channel(&self, channel: u64) -> ServerMessage {
        ServerMessage::Appended {
            channel,
            revision: self.revision as u64,
            hash: self.hash,
            operations: self.operations.clone(),
        }
    }
}

/// Split operations into messages. Each has at least one whole transaction, and ends before it gets much
/// larger than `size`. `hash` is the one before them, and afterwards the one at the end.
fn appended(
    journal: &Journal,
    range: Range<usize>,
    hash: &mut RunningHash,
    size: usize,
) -> Vec<Chunk> {
    let size = size.min(CHUNK_SIZE);
    let mut parts: Vec<(Range<usize>, Vec<u8>)> = vec![];
    for transaction in journal.transactions_from(range.start) {
        let mut operations = vec![];
        journal
            .write_operations(transaction.clone(), &mut operations)
            .expect("writing to memory can't fail");
        match parts.last_mut() {
            Some((range, last)) if last.len() + operations.len() <= size => {
                last.extend(operations);
                range.end = transaction.end;
            }
            _ => parts.push((transaction, operations)),
        }
    }
    let chunks = parts.into_iter().map(|(range, operations)| {
        let revision = range.end;
        hash.add(journal, range);
        Chunk {
            revision,
            hash: hash.value(),
            operations,
        }
    });
    chunks.collect()
}
