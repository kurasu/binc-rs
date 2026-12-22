//! The server's side of the protocol

use crate::message::{
    ClientMessage, Details, Entry, ErrorCode, LoginInfo, PROTOCOL_VERSION, Presence, RemoteError,
    ServerMessage, choose_version,
};
use binc::alias::{AliasMap, Origin};
use binc::document::Document;
use binc::error::Problem;
use binc::hash::RunningHash;
use binc::journal::{Hash, Journal};
use binc::moved::Moved;
use binc::operation::Operation;
use binc::place::Place;
use std::collections::BTreeMap;
use std::io;
use std::ops::Range;
use uuid::Uuid;

/// Clients can show progress, and react to other things, between the parts of a large document
const CHUNK_SIZE: usize = 1 << 18;

/// Where the documents are stored. Paths have been checked: they consist of names separated by `/`, and none
/// of them is empty, `.` or `..`.
pub trait Storage {
    /// The contents of a directory. If finding out takes long, this returns `None`, and the result goes to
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
}

pub type ConnectionId = u64;

/// Somebody wants to know what is in a directory
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRequest {
    /// An empty path is the top
    pub path: String,
    /// What the entries should have. Others that they have are not sent.
    pub details: Details,
    connection: ConnectionId,
    request: u64,
}

impl ListRequest {
    /// For using a `Storage` without a server
    pub fn new(path: &str, details: Details) -> ListRequest {
        ListRequest {
            path: path.to_string(),
            details,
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

/// Someone who has logged in
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// Never changes, and nobody else has it
    pub id: String,
    /// What others see
    pub name: String,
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
    channels: BTreeMap<u64, String>,
    last_channel: u64,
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

impl OpenDocument {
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
    /// In milliseconds since 1970, or 0 if nobody has told
    now: u64,
    connections: BTreeMap<ConnectionId, Connection>,
    last_connection: ConnectionId,
    /// The documents that someone follows
    documents: BTreeMap<String, OpenDocument>,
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
        Server {
            storage,
            name: name.to_string(),
            token: token.to_string(),
            login: None,
            max_size,
            max_array_size: DEFAULT_MAX_ARRAY_SIZE,
            checkpoint_distance: Journal::CHECKPOINT_DISTANCE,
            keep_history: None,
            now: 0,
            connections: BTreeMap::new(),
            last_connection: 0,
            documents: BTreeMap::new(),
            actions: vec![],
        }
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

    /// Tell the time, in milliseconds since 1970. If old history is removed, transactions get it that don't have one.
    pub fn set_time(&mut self, now: u64) {
        self.now = now;
    }

    /// Remove old history from the documents that are open, if that is wanted. For the others, this happens when somebody
    /// opens them. Clients that have such a document open have to connect again, and receive it from the start.
    /// Once an hour is often enough.
    pub fn tick(&mut self) -> Vec<Action> {
        for path in self.documents.keys().cloned().collect::<Vec<_>>() {
            let Some(open) = self.documents.remove(&path) else {
                continue;
            };
            if self.compact(&path, &open.document).is_none() {
                self.documents.insert(path, open);
                continue;
            }
            let text = "the server has removed old history from the document";
            self.refuse_followers(open, &error(ErrorCode::TryLater, text));
        }
        std::mem::take(&mut self.actions)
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
            for (channel, path) in state.channels {
                self.unfollow(connection, channel, &path);
            }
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
                    connection,
                    request,
                };
                if let Some(result) = self.storage.list(&list) {
                    self.send_list(&list, result);
                }
                return;
            }
            Some(ClientMessage::Create { path, operations }) => self.create(&path, &operations),
            Some(ClientMessage::Open {
                path,
                revision,
                hash,
                ..
            }) => match self.open(connection, request, path, revision, hash) {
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
            Some(ClientMessage::Present { channel, presence }) => {
                match self.present(connection, channel, presence) {
                    Ok(()) => Ok(ServerMessage::Done),
                    Err(e) => return self.refuse(connection, request, e),
                }
            }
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
            match result {
                Ok(person) => self.let_in(connection, waiting, Some(person)),
                Err(e) if e.code == ErrorCode::Token => {
                    let e = self.token_error(&e.text);
                    self.refuse(connection, waiting.request, e);
                }
                Err(e) => self.refuse(connection, waiting.request, e),
            }
        }
        std::mem::take(&mut self.actions)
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
        if let Some(state) = self.connections.get_mut(&connection) {
            state.person = person;
        }
        let connected = ServerMessage::Connected {
            version,
            server: self.name.clone(),
            max_size: self.max_size as u64,
            operations: Operation::known_ids().collect(),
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

    fn send_list(&mut self, list: &ListRequest, result: io::Result<Vec<Entry>>) {
        let message = match result {
            Ok(mut entries) => {
                entries.sort();
                let details = list.details;
                ServerMessage::Listing { entries, details }
            }
            Err(e) => ServerMessage::Error(storage_error(e)),
        };
        self.send(list.connection, list.request, message);
    }

    /// The result of `Storage::list`, if that didn't return it at once
    pub fn listed(&mut self, list: &ListRequest, result: io::Result<Vec<Entry>>) -> Vec<Action> {
        if self.connections.contains_key(&list.connection) {
            self.send_list(list, result);
        }
        std::mem::take(&mut self.actions)
    }

    fn create(&mut self, path: &str, operations: &[u8]) -> Result<ServerMessage, RemoteError> {
        check_path(path)?;
        let mut data = vec![];
        Journal::new().write(&mut data).map_err(storage_error)?;
        data.extend(operations);
        let document = Document::read_with_limit(&mut data.as_slice(), self.max_array_size);
        let document = document.map_err(|e| error(ErrorCode::InvalidDocument, e))?;
        if document.id().is_none() {
            let text = "the document has no id";
            return Err(error(ErrorCode::InvalidDocument, text));
        }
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
            result => result.map_err(storage_error)?,
        }
        Ok(ServerMessage::Done)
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
            }
            Some(problem) => return Err(error(ErrorCode::Storage, problem)),
        }
        // Nobody has it open, so nobody has to load it again
        if let Some(new) = self.compact(path, &document) {
            document = new;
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
        revision: u64,
        hash: Option<Hash>,
    ) -> Result<(), RemoteError> {
        check_path(&path)?;
        if !self.documents.contains_key(&path) {
            let document = self.load(&path)?;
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
        state.channels.insert(channel, path);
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
        for message in messages {
            self.send(connection, 0, message.for_channel(channel));
        }
        Ok(())
    }

    fn close(&mut self, connection: ConnectionId, channel: u64) {
        let state = self.connections.get_mut(&connection);
        if let Some(path) = state.and_then(|s| s.channels.remove(&channel)) {
            self.unfollow(connection, channel, &path);
        }
    }

    fn present(
        &mut self,
        connection: ConnectionId,
        channel: u64,
        mut presence: Presence,
    ) -> Result<(), RemoteError> {
        let malformed = |text| Err(error(ErrorCode::Malformed, text));
        if presence.name.len() > Presence::MAX_NAME || presence.nodes.len() > Presence::MAX_NODES {
            return malformed("the presence is too large");
        }
        let state = self.connections.get(&connection);
        if let Some(person) = state.and_then(|s| s.person.as_ref()) {
            let end = person.name.floor_char_boundary(Presence::MAX_NAME);
            presence.name = person.name[..end].to_string();
        }
        let path = state.and_then(|s| s.channels.get(&channel));
        let Some(open) = path.and_then(|p| self.documents.get_mut(p)) else {
            return malformed("unknown channel");
        };
        let is_this = |f: &&mut Follower| f.connection == connection && f.channel == channel;
        let Some(this) = open.followers.iter_mut().find(is_this) else {
            return malformed("unknown channel");
        };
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
        let path = state.and_then(|s| s.channels.get(&channel)).cloned();
        let Some((path, open)) = path.and_then(|p| Some((p.clone(), self.documents.get_mut(&p)?)))
        else {
            let e = error(ErrorCode::Malformed, "unknown channel");
            return self.refuse(connection, request, e);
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
        }
        let mut aliases = AliasMap::default();
        let mut places = places.into_iter();
        let mut count = 0;
        let mut rejected = None;
        for transaction in submitted.transactions() {
            let document = &mut open.document;
            let origin = Origin {
                author: author.as_deref(),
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
            match result {
                Ok(()) => count += 1,
                Err(reason) => {
                    rejected = Some(reason.to_string());
                    break;
                }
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
                if let Some(open) = self.documents.remove(&path) {
                    self.refuse_followers(open, &e);
                }
                return;
            }
            let followers = open.followers.iter();
            let followers: Vec<_> = followers.map(|f| (f.connection, f.channel)).collect();
            for (follower, channel) in followers {
                for message in &messages {
                    self.send(follower, 0, message.for_channel(channel));
                }
            }
        }
        let reply = ServerMessage::Accepted { count, rejected };
        self.send(connection, request, reply);
    }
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
