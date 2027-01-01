//! The client's side of the protocol

use crate::message::{
    Change, ClientMessage, Details, Entry, ErrorCode, PROTOCOL_VERSION, Presence, RemoteError,
    ServerMessage,
};
use crate::moves::is_in_trash;
use crate::rights::Right;
use binc::document::Document;
use binc::error::{Error, InvalidOperation};
use binc::node_store::FIRST_ALIAS;
use binc::operation::{Operation, TransactionInfo};
use binc::replica::{Draft, Replica};
use binc::text::Selection;
use binc::transaction::Transaction;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::{Display, Formatter};
use uuid::Uuid;

/// A document that this client has opened
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocumentId(u64);

/// A directory that this client follows
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FolderId(u64);

#[derive(Debug, Clone)]
pub enum Event {
    /// The server has accepted the connection
    Connected,
    /// Others changed the document, or everything has been received after opening it
    Changed(DocumentId),
    /// Someone else came, selected something else, or left, see `Client::people`
    People(DocumentId),
    /// The server didn't accept a transaction, so it is undone. The user should be told.
    Rejected {
        document: DocumentId,
        draft: Draft,
        reason: String,
    },
    /// Changes were sent without an answer, and nobody can tell whether the server has them, because it has removed
    /// the history since then. Nothing is sent until the user decides: `Client::send_again` or
    /// `Client::discard_unclear`. See `Replica::unclear` for the number of them.
    Unclear(DocumentId),
    /// The document can't be opened. If the server says so, it is tried again with the next connection. If
    /// this client can't make sense of what it gets (`ErrorCode::Local`), only after `Client::retry`.
    Failed {
        document: DocumentId,
        error: RemoteError,
    },
    /// `details` is what was asked for. The server may not know all of it.
    Listing {
        path: String,
        details: Details,
        result: Result<Vec<Entry>, RemoteError>,
    },
    Created {
        path: String,
        result: Result<(), RemoteError>,
    },
    /// The document has another path now, see `Client::path`, which can be in the trash. Nothing else has changed.
    Moved(DocumentId),
    /// This user may do something else with the document than before, see `Client::right`. If it may not be read any more,
    /// that is `Failed` with `ErrorCode::NoRight`.
    Right(DocumentId),
    /// The answer to `Client::move_to`
    MovedTo {
        path: String,
        new_path: String,
        result: Result<(), RemoteError>,
    },
    /// The answer to `Client::delete`
    Deleted {
        path: String,
        result: Result<(), RemoteError>,
    },
    /// There is something else in a directory that this client follows, see `Client::folder`
    Folder(FolderId),
    /// The server can't tell what is in a directory. With `ErrorCode::Unsupported`, it is from before that was possible, and only
    /// `Client::list` works. It is tried again with the next connection.
    FolderFailed {
        folder: FolderId,
        error: RemoteError,
    },
}

/// The connection has to be closed. Unless the server refused the client, connecting again solves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionError {
    Refused(RemoteError),
    /// The server did something unexpected
    Protocol(String),
}

impl Display for ConnectionError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectionError::Refused(e) => write!(f, "{e}"),
            ConnectionError::Protocol(text) => write!(f, "unexpected data from the server: {text}"),
        }
    }
}

impl std::error::Error for ConnectionError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Offline,
    /// The document is being opened or received
    Opening,
    /// Changes are sent and received as they happen
    Live,
    /// See `Event::Failed`
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Offline,
    Opening,
    /// Receiving what was there when the document was opened
    CatchingUp {
        channel: u64,
        revision: u64,
    },
    Live {
        channel: u64,
    },
    Failed,
}

impl State {
    fn is_channel(self, channel: u64) -> bool {
        match self {
            State::CatchingUp { channel: c, .. } | State::Live { channel: c } => c == channel,
            _ => false,
        }
    }
}

struct OpenDocument {
    path: String,
    replica: Replica,
    state: State,
    /// `None` if the server hasn't told yet, or is from before SP27
    right: Option<Right>,
    /// The number of drafts that were submitted, and how many of them have come back
    submitted: Option<(usize, usize)>,
    /// How many times in a row this client couldn't make sense of the document
    failures: usize,
    /// How many times in a row the server said that it is somewhere else
    hops: usize,
    /// What to tell others about this client, if anything
    presence: Option<Presence>,
    /// What the server knows of it
    sent_presence: Option<Presence>,
    is_presence_waiting: bool,
    /// The others who have the document open
    people: BTreeMap<u64, Presence>,
}

impl OpenDocument {
    /// What the server is told now. It doesn't know the nodes that it has not confirmed.
    fn presence(&self) -> Option<Presence> {
        let presence = self.presence.as_ref()?;
        let nodes = self.replica.nodes();
        let ids = presence.nodes.iter().map(|id| nodes.resolve(*id));
        let ids = ids.filter(|id| id.index() < FIRST_ALIAS && nodes.exists(*id));
        Some(Presence {
            name: presence.name.clone(),
            nodes: ids.take(Presence::MAX_NODES).collect(),
            selection: self.replica.confirmed_selection(),
        })
    }

    /// Move what everybody has selected after new operations, as the server does. `own` are the transactions from here
    /// that were not confirmed before.
    fn move_selections(&mut self, start: usize, own: &BTreeSet<Uuid>) {
        let journal = &self.replica.confirmed().journal;
        // The server hasn't seen the selection yet when it accepted what comes before its answer, so it doesn't know that
        // some of that is from here
        let is_seen = !self.is_presence_waiting;
        let sent = self.sent_presence.as_mut().map(|p| &mut p.selection);
        if let Some(Some(selection)) = sent {
            for transaction in journal.transactions_from(start) {
                let operations = &journal.operations()[transaction];
                let is_own = matches!(operations.first(), Some(Operation::Transaction { info, .. })
                    if info.id.is_some_and(|id| own.contains(&id)));
                *selection = selection.after(operations, is_own && is_seen);
            }
        }
        for selection in self.people.values_mut().flat_map(|p| &mut p.selection) {
            *selection = selection.after(&journal.operations()[start..], false);
        }
    }

    /// There is no connection to the server for this document any more
    fn forget_people(&mut self) {
        self.sent_presence = None;
        self.is_presence_waiting = false;
        self.people.clear();
    }
}

/// After the first failure, the document is received again from the start. If that fails as well, trying again
/// doesn't help: the server and this client disagree about what is valid.
const MAX_FAILURES: usize = 2;

/// Then the server sends this client in circles
const MAX_HOPS: usize = 10;

enum Request {
    Connect,
    List(String, Details),
    Create(String),
    /// The old path and the new one
    Move(String, String),
    Delete(String),
    Open(DocumentId),
    /// The channel is that of the document when it was submitted
    Submit(DocumentId, u64),
    Present(DocumentId, u64),
    Close,
    Follow(FolderId),
    Unfollow,
}

/// See `Client::follow`
struct Folder {
    path: String,
    below: bool,
    details: Details,
    /// The request of this connection that asked for it
    request: Option<u64>,
    entries: Option<BTreeMap<String, Entry>>,
}

impl Folder {
    fn apply(&mut self, change: Change) {
        let entries = self.entries.get_or_insert_default();
        match change {
            Change::Is(entry) => _ = entries.insert(entry.name.clone(), entry),
            Change::Gone { path, .. } if path.is_empty() => entries.clear(),
            Change::Gone { path, .. } => {
                entries.remove(&path);
                // Everything below it is between these two
                let below = entries.range(format!("{path}/")..format!("{path}0"));
                for path in below.map(|(p, _)| p.clone()).collect::<Vec<_>>() {
                    entries.remove(&path);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Connection {
    None,
    Connecting,
    Ready { max_size: usize },
}

/// Follows any number of documents over one connection at a time. Documents can be edited without one.
///
/// Whoever uses this has to connect, call `connected`, pass on what `next_message` returns after every other
/// call, and connect again if the connection is lost.
pub struct Client {
    name: String,
    token: String,
    session: Uuid,
    /// The number of connections so far
    connections: u64,
    /// The operations that the server knows
    known_operations: BTreeSet<u64>,
    /// False for a server from before there was presence
    has_presence: bool,
    /// See `names`
    names: Vec<String>,
    connection: Connection,
    documents: BTreeMap<DocumentId, OpenDocument>,
    last_document: u64,
    folders: BTreeMap<FolderId, Folder>,
    last_folder: u64,
    requests: BTreeMap<u64, Request>,
    last_request: u64,
    messages: VecDeque<Vec<u8>>,
    events: VecDeque<Event>,
}

/// A large odd number, to make a session that is very different from another one
const SPREAD: u128 = 0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835;

/// The size of all fields that have a limited size, at most
const ROOM_FOR_FIELDS: usize = 64;

type Outcome = Result<(), ConnectionError>;

fn local_error(text: impl ToString) -> RemoteError {
    RemoteError::new(ErrorCode::Local, text)
}

fn protocol_error<T>(text: impl ToString) -> Result<T, ConnectionError> {
    Err(ConnectionError::Protocol(text.to_string()))
}

impl Client {
    /// The session has to be random. It identifies this client while it runs.
    pub fn new(name: &str, token: &str, session: Uuid) -> Client {
        Client {
            name: name.to_string(),
            token: token.to_string(),
            session,
            connections: 0,
            known_operations: BTreeSet::new(),
            has_presence: true,
            names: vec![],
            connection: Connection::None,
            documents: BTreeMap::new(),
            last_document: 0,
            folders: BTreeMap::new(),
            last_folder: 0,
            requests: BTreeMap::new(),
            last_request: 0,
            messages: VecDeque::new(),
            events: VecDeque::new(),
        }
    }

    /// Continue as a client that was stored, with its session and the number of connections it had. That number
    /// must have been stored before the last connection was made.
    pub fn resume(name: &str, token: &str, session: Uuid, connections: u64) -> Client {
        Client {
            connections,
            ..Client::new(name, token, session)
        }
    }

    /// Use another token from the next connection on
    pub fn set_token(&mut self, token: &str) {
        self.token = token.to_string();
    }

    /// The names that belong to the user on the server (SP27). Others see the first one, and it is the author of what the user
    /// does now. The others are from before. Empty if nobody has logged in, for an older server, and before the first
    /// connection.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn session(&self) -> Uuid {
        self.session
    }

    /// The number of connections so far
    pub fn connections(&self) -> u64 {
        self.connections
    }

    /// The next message to send to the server
    pub fn next_message(&mut self) -> Option<Vec<u8>> {
        self.messages.pop_front()
    }

    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Returns the id of the request
    fn request(&mut self, message: ClientMessage, request: Request) -> u64 {
        self.last_request += 1;
        self.requests.insert(self.last_request, request);
        self.messages.push_back(message.encode(self.last_request));
        self.last_request
    }

    /// Tell that there is a new connection
    pub fn connected(&mut self) {
        self.disconnected();
        self.connection = Connection::Connecting;
        self.connections += 1;
        let connect = ClientMessage::Connect {
            versions: (PROTOCOL_VERSION, PROTOCOL_VERSION),
            client: self.name.clone(),
            token: self.token.clone(),
            session: self.session,
            number: self.connections,
        };
        self.request(connect, Request::Connect);
    }

    /// Tell that the connection is lost. Edits are kept until there is a new one.
    pub fn disconnected(&mut self) {
        self.connection = Connection::None;
        self.messages.clear();
        for (_, request) in std::mem::take(&mut self.requests) {
            let lost = || local_error("the connection was lost");
            let event = match request {
                Request::List(path, details) => Event::Listing {
                    path,
                    details,
                    result: Err(lost()),
                },
                Request::Create(path) => Event::Created {
                    path,
                    result: Err(lost()),
                },
                Request::Move(path, new_path) => Event::MovedTo {
                    path,
                    new_path,
                    result: Err(lost()),
                },
                Request::Delete(path) => Event::Deleted {
                    path,
                    result: Err(lost()),
                },
                _ => continue,
            };
            self.events.push_back(event);
        }
        for folder in self.folders.values_mut() {
            folder.request = None;
        }
        for (id, open) in &mut self.documents {
            open.state = match open.failures {
                MAX_FAILURES.. => State::Failed,
                _ => State::Offline,
            };
            open.submitted = None;
            open.hops = 0;
            if !open.people.is_empty() {
                self.events.push_back(Event::People(*id));
            }
            open.forget_people();
        }
    }

    /// Hear about everything that changes in a directory, or also in those below it (SP26). An empty path is the top. There is an
    /// `Event::Folder` when it is known what is there, and after every change. It is asked for again after a lost
    /// connection.
    pub fn follow(&mut self, path: &str, below: bool, details: Details) -> FolderId {
        self.last_folder += 1;
        let id = FolderId(self.last_folder);
        let folder = Folder {
            path: path.to_string(),
            below,
            details,
            request: None,
            entries: None,
        };
        self.folders.insert(id, folder);
        self.send_follow(id);
        id
    }

    fn send_follow(&mut self, id: FolderId) {
        if let (Some(folder), Connection::Ready { .. }) = (self.folders.get(&id), self.connection) {
            let message = ClientMessage::Follow {
                path: folder.path.clone(),
                below: folder.below,
                details: folder.details,
            };
            let request = self.request(message, Request::Follow(id));
            if let Some(folder) = self.folders.get_mut(&id) {
                folder.request = Some(request);
            }
        }
    }

    /// What is in a directory that this client follows, by the path from there on. `None` until it is known. Without a
    /// connection, this is what was there last.
    pub fn folder(&self, id: FolderId) -> Option<&BTreeMap<String, Entry>> {
        self.folders.get(&id)?.entries.as_ref()
    }

    pub fn unfollow(&mut self, id: FolderId) {
        if let Some(follow) = self.folders.remove(&id).and_then(|f| f.request) {
            self.request(ClientMessage::Unfollow { follow }, Request::Unfollow);
        }
    }

    /// Ask for the contents of a directory. Only possible with a connection; returns whether there is one.
    pub fn list(&mut self, path: &str, details: Details) -> bool {
        let path = path.to_string();
        let message = ClientMessage::List {
            path: path.clone(),
            details,
        };
        self.request_if_ready(message, Request::List(path, details))
    }

    /// Put a document on the server, which can be new or have contents. It gets an id if it has none. If the
    /// answer is lost, it can be tried again with the same document. Only possible with a connection; returns
    /// whether there is one.
    pub fn create(&mut self, path: &str, document: &mut Document) -> Result<bool, Error> {
        let Connection::Ready { max_size } = self.connection else {
            return Ok(false);
        };
        document.get_or_assign_id()?;
        let mut operations = vec![];
        let range = 0..document.num_operations();
        document.journal.write_operations(range, &mut operations)?;
        let path = path.to_string();
        if operations.len() + path.len() + ROOM_FOR_FIELDS > max_size {
            let result = Err(local_error("the document is too large for the server"));
            self.events.push_back(Event::Created { path, result });
            return Ok(true);
        }
        let message = ClientMessage::Create {
            path: path.clone(),
            operations,
        };
        self.request(message, Request::Create(path));
        Ok(true)
    }

    /// Give a document or a directory another path (SP18). With an id, only if it is still that document. If the answer is
    /// lost, it can be tried again. Only possible with a connection; returns whether there is one.
    pub fn move_to(&mut self, path: &str, id: Option<Uuid>, new_path: &str) -> bool {
        let (path, new_path) = (path.to_string(), new_path.to_string());
        let message = ClientMessage::Move {
            path: path.clone(),
            id,
            new_path: new_path.clone(),
        };
        self.request_if_ready(message, Request::Move(path, new_path))
    }

    /// Move a document or a directory to the trash, or remove it for good if it is there already. Otherwise like
    /// `move_to`.
    pub fn delete(&mut self, path: &str, id: Option<Uuid>) -> bool {
        let path = path.to_string();
        let message = ClientMessage::Delete {
            path: path.clone(),
            id,
        };
        self.request_if_ready(message, Request::Delete(path))
    }

    fn request_if_ready(&mut self, message: ClientMessage, request: Request) -> bool {
        let is_ready = matches!(self.connection, Connection::Ready { .. });
        if is_ready {
            self.request(message, request);
        }
        is_ready
    }

    /// Follow a document. It is empty until `Event::Changed`.
    pub fn open(&mut self, path: &str) -> DocumentId {
        // Every replica needs its own session
        let session = u128::from_be_bytes(*self.session.as_bytes());
        let session = Uuid::from_u128(session.wrapping_add(u128::from(self.last_document + 1)));
        self.open_replica(path, Replica::new(session))
    }

    /// Follow a document of which there is a copy already, see `Replica::resume`
    pub fn open_replica(&mut self, path: &str, replica: Replica) -> DocumentId {
        self.last_document += 1;
        let id = DocumentId(self.last_document);
        let open = OpenDocument {
            path: path.to_string(),
            replica,
            state: State::Offline,
            right: None,
            submitted: None,
            failures: 0,
            hops: 0,
            presence: None,
            sent_presence: None,
            is_presence_waiting: false,
            people: BTreeMap::new(),
        };
        self.documents.insert(id, open);
        self.send_open(id);
        id
    }

    /// Stop following a document. Changes that have not been sent are lost, see `Replica::drafts`.
    pub fn close(&mut self, id: DocumentId) {
        if let Some(open) = self.documents.remove(&id)
            && let State::CatchingUp { channel, .. } | State::Live { channel } = open.state
        {
            self.request(ClientMessage::Close { channel }, Request::Close);
        }
    }

    /// Try to open a document again after `Event::Failed`
    pub fn retry(&mut self, id: DocumentId) {
        if let Some(open) = self.documents.get_mut(&id)
            && open.state == State::Failed
        {
            open.failures = 0;
            open.state = State::Offline;
            self.send_open(id);
        }
    }

    /// Forget the copy of a document and all changes that the server doesn't have, and open what is at its path now. This
    /// is for a document that is gone, if nobody wants it any more.
    pub fn discard(&mut self, id: DocumentId, session: Uuid) {
        if let Some(open) = self.documents.get_mut(&id) {
            open.replica = Replica::new(session);
            self.events.push_back(Event::Changed(id));
            self.retry(id);
        }
    }

    /// Send the changes again of which nobody knows whether the server has them, see `Event::Unclear`
    pub fn send_again(&mut self, id: DocumentId) {
        if let Some(open) = self.documents.get_mut(&id) {
            open.replica.send_again();
            self.submit(id);
        }
    }

    /// Give up the changes of which nobody knows whether the server has them, see `Event::Unclear`
    pub fn discard_unclear(&mut self, id: DocumentId) {
        if let Some(open) = self.documents.get_mut(&id)
            && open.replica.unclear() > 0
        {
            open.replica.discard_unclear();
            self.events.push_back(Event::Changed(id));
            self.submit(id);
        }
    }

    /// Where the document is on the server. This changes when it is moved.
    pub fn path(&self, id: DocumentId) -> Option<&str> {
        self.documents.get(&id).map(|open| open.path.as_str())
    }

    /// Whether somebody has deleted the document, but not for good
    pub fn is_in_trash(&self, id: DocumentId) -> bool {
        self.path(id).is_some_and(is_in_trash)
    }

    /// Look for the document somewhere else on the server, such as after it was put back there
    pub fn set_path(&mut self, id: DocumentId, path: &str) {
        if let Some(open) = self.documents.get_mut(&id)
            && open.path != path
        {
            open.path = path.to_string();
            self.events.push_back(Event::Moved(id));
        }
    }

    /// What this user may do with the document, as far as the server has told. Changes that are not allowed are rejected, so an
    /// application shouldn't offer them. A server from before there were rights tells nothing, and everybody can read and change
    /// what is there.
    pub fn right(&self, id: DocumentId) -> Option<Right> {
        self.documents.get(&id)?.right
    }

    pub fn replica(&self, id: DocumentId) -> Option<&Replica> {
        self.documents.get(&id).map(|open| &open.replica)
    }

    pub fn status(&self, id: DocumentId) -> Option<Status> {
        self.documents.get(&id).map(|open| match open.state {
            State::Offline => Status::Offline,
            State::Opening | State::CatchingUp { .. } => Status::Opening,
            State::Live { .. } => Status::Live,
            State::Failed => Status::Failed,
        })
    }

    /// Edit a document. The edits are visible at once, and are sent as soon as possible.
    pub fn transact<R>(
        &mut self,
        id: DocumentId,
        info: TransactionInfo,
        edit: impl FnOnce(&mut Transaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let Some(open) = self.documents.get_mut(&id) else {
            return Err(std::io::Error::other("the document is closed").into());
        };
        let result = open.replica.transact_with(info, edit);
        self.submit(id);
        result
    }

    /// Mark the document as it is now as a version that somebody may want to come back to (SP13)
    pub fn add_snapshot(&mut self, id: DocumentId, info: TransactionInfo) -> Result<(), Error> {
        let Some(open) = self.documents.get_mut(&id) else {
            return Err(std::io::Error::other("the document is closed").into());
        };
        let result = open.replica.add_snapshot(info);
        self.submit(id);
        result
    }

    pub fn undo(&mut self, id: DocumentId) {
        if let Some(open) = self.documents.get_mut(&id) {
            open.replica.undo();
            self.submit(id);
        }
    }

    pub fn redo(&mut self, id: DocumentId) {
        if let Some(open) = self.documents.get_mut(&id) {
            open.replica.redo();
            self.submit(id);
        }
    }

    /// Tell others who have the document open about this user, now and after connecting again. From then on,
    /// `people` has the others.
    pub fn set_presence(&mut self, id: DocumentId, mut presence: Presence) {
        let end = (0..=Presence::MAX_NAME.min(presence.name.len()))
            .rev()
            .find(|i| presence.name.is_char_boundary(*i));
        presence.name.truncate(end.unwrap_or(0));
        if let Some(open) = self.documents.get_mut(&id) {
            open.presence = Some(presence);
            self.send_presence(id);
        }
    }

    /// Remember what the user has selected in a text, see `Replica::selection`. The others hear of it after `set_presence`.
    pub fn set_selection(&mut self, id: DocumentId, selection: Option<Selection>) {
        if let Some(open) = self.documents.get_mut(&id) {
            open.replica.set_selection(selection);
            self.send_presence(id);
        }
    }

    /// The others who have the document open, by a number that each keeps while they are there. Only known with a
    /// connection, and after `set_presence`. Their selections are as in the view.
    pub fn people(&self, id: DocumentId) -> Option<BTreeMap<u64, Presence>> {
        let open = self.documents.get(&id)?;
        let mut people = open.people.clone();
        for person in people.values_mut() {
            let in_view = |s| open.replica.selection_in_view(s);
            person.selection = person.selection.and_then(in_view);
        }
        Some(people)
    }

    /// Tell the server about a new selection. If it still has to answer the last time, that is done later, so
    /// that it isn't flooded.
    fn send_presence(&mut self, id: DocumentId) {
        if !self.has_presence {
            return;
        }
        if let Some(open) = self.documents.get_mut(&id)
            && let State::Live { channel } = open.state
            && !open.is_presence_waiting
            && let Some(presence) = open.presence()
            && open.sent_presence.as_ref() != Some(&presence)
        {
            open.sent_presence = Some(presence.clone());
            open.is_presence_waiting = true;
            let message = ClientMessage::Present {
                channel,
                presence,
                revision: open.replica.revision() as u64,
            };
            self.request(message, Request::Present(id, channel));
        }
    }

    fn send_open(&mut self, id: DocumentId) {
        if !matches!(self.connection, Connection::Ready { .. }) {
            return;
        }
        if let Some(open) = self.documents.get_mut(&id)
            && open.failures < MAX_FAILURES
        {
            open.state = State::Opening;
            open.forget_people();
            let replica = &open.replica;
            let revision = replica.revision() as u64;
            let message = ClientMessage::Open {
                path: open.path.clone(),
                id: replica.document_id(),
                revision,
                hash: (revision > 0).then(|| replica.hash()),
            };
            self.request(message, Request::Open(id));
        }
    }

    /// Send what is new after the view has changed
    fn submit(&mut self, id: DocumentId) {
        self.submit_drafts(id);
        // A selected node may be gone, or be back after a draft was rejected
        self.send_presence(id);
    }

    /// Send everything that has not been sent, unless the server still has to answer the last time
    fn submit_drafts(&mut self, id: DocumentId) {
        let (Connection::Ready { max_size }, Some(open)) =
            (self.connection, self.documents.get_mut(&id))
        else {
            return;
        };
        let (State::Live { channel }, None) = (open.state, open.submitted) else {
            return;
        };
        if open.replica.unclear() > 0 {
            return;
        }
        let max_size = max_size.saturating_sub(ROOM_FOR_FIELDS);
        // A place takes at most 9 bytes
        let size = |draft: &Draft| draft.encode().len() + 9 * draft.places.len();
        // An alias may get its id before it is a draft's turn
        let known = &self.known_operations;
        let is_unsafe = |draft: &Draft| draft.is_too_new(|id| known.contains(&id));
        let problem = |replica: &Replica| {
            let first = replica.drafts().next()?;
            if size(first) > max_size {
                Some("the change is too large for the server".to_string())
            } else if first.known.is_none() {
                Some(InvalidOperation::OldPosition.to_string())
            } else if is_unsafe(first) {
                Some("the server is too old for this change".to_string())
            } else {
                None
            }
        };
        while let Some(reason) = problem(&open.replica) {
            if let Some(draft) = open.replica.reject_first() {
                let document = id;
                self.events.push_back(Event::Rejected {
                    document,
                    draft,
                    reason,
                });
            }
            open.replica.update_view();
        }

        let mut transactions = vec![];
        let mut places = vec![];
        let mut count = 0;
        let mut total = 0;
        for draft in open.replica.drafts() {
            total += size(draft);
            if total > max_size || is_unsafe(draft) || draft.known.is_none() {
                break;
            }
            transactions.extend(draft.encode());
            places.extend(&draft.places);
            count += 1;
        }
        if count > 0 {
            open.replica.mark_sent(count);
            open.submitted = Some((count, 0));
            let message = ClientMessage::Submit {
                channel,
                transactions,
                places,
                revision: Some(open.replica.revision() as u64),
            };
            self.request(message, Request::Submit(id, channel));
        }
    }

    /// Handle a message from the server. After an error, the connection has to be closed.
    pub fn receive(&mut self, bytes: &[u8]) -> Outcome {
        let result = self.handle(bytes);
        if let Err(ConnectionError::Refused(e)) = &result
            && e.code == ErrorCode::Replaced
        {
            // This is the newest connection of this client, so another one has the same session, such as a
            // copy of it. The server handles nothing more from the old connections, so it is safe to change.
            let session = u128::from_be_bytes(*self.session.as_bytes());
            let session =
                session.rotate_left(64) ^ u128::from(self.connections).wrapping_mul(SPREAD);
            self.session = Uuid::from_u128(session.wrapping_mul(SPREAD));
        }
        result
    }

    fn handle(&mut self, bytes: &[u8]) -> Outcome {
        if self.connection == Connection::None {
            return Ok(());
        }
        let (request, message) = match ServerMessage::decode(bytes) {
            Ok((request, Some(message))) => (request, message),
            // From a later version. Everything that needs an answer has a known one.
            Ok((_, None)) => return Ok(()),
            Err(e) => return protocol_error(e),
        };
        if request == 0 {
            return match message {
                ServerMessage::Appended {
                    channel,
                    revision,
                    operations,
                    hash,
                } => self.appended(channel, revision, &operations, hash),
                ServerMessage::Person {
                    channel,
                    person,
                    presence,
                } => {
                    self.person(channel, person, presence);
                    Ok(())
                }
                ServerMessage::Moved { channel, path } => {
                    self.moved(channel, path);
                    Ok(())
                }
                ServerMessage::May { channel, right } => {
                    self.may(channel, right);
                    Ok(())
                }
                ServerMessage::Changed {
                    follow, changes, ..
                } => {
                    let mut folders = self.folders.iter_mut();
                    let folder = folders.find(|(_, f)| f.request == Some(follow));
                    // Otherwise it isn't wanted any more
                    if let Some((id, folder)) = folder {
                        changes.into_iter().for_each(|change| folder.apply(change));
                        self.events.push_back(Event::Folder(*id));
                    }
                    Ok(())
                }
                ServerMessage::Error(e) => Err(ConnectionError::Refused(e)),
                _ => Ok(()),
            };
        }

        let Some(request) = self.requests.remove(&request) else {
            return protocol_error("an answer without a request");
        };
        match (request, message) {
            (
                Request::Connect,
                ServerMessage::Connected {
                    max_size,
                    operations,
                    names,
                    ..
                },
            ) => {
                self.names = names;
                self.known_operations = operations.into_iter().collect();
                self.has_presence = true;
                let max_size = usize::try_from(max_size).unwrap_or(usize::MAX);
                self.connection = Connection::Ready { max_size };
                self.events.push_back(Event::Connected);
                for id in self.documents.keys().copied().collect::<Vec<_>>() {
                    self.send_open(id);
                }
                for id in self.folders.keys().copied().collect::<Vec<_>>() {
                    self.send_follow(id);
                }
            }
            (Request::Connect, ServerMessage::Error(e)) => return Err(ConnectionError::Refused(e)),
            (Request::List(path, details), ServerMessage::Listing { entries, .. }) => {
                self.events.push_back(Event::Listing {
                    path,
                    details,
                    result: Ok(entries),
                });
            }
            (Request::List(path, details), ServerMessage::Error(e)) => {
                self.events.push_back(Event::Listing {
                    path,
                    details,
                    result: Err(e),
                });
            }
            (Request::Follow(id), ServerMessage::Listing { entries, .. }) => {
                if let Some(folder) = self.folders.get_mut(&id) {
                    let entries = entries.into_iter().map(|e| (e.name.clone(), e)).collect();
                    // After connecting again, often nothing has changed
                    if folder.entries.as_ref() != Some(&entries) {
                        folder.entries = Some(entries);
                        self.events.push_back(Event::Folder(id));
                    }
                }
            }
            (Request::Follow(folder), ServerMessage::Error(error)) => {
                if let Some(open) = self.folders.get_mut(&folder) {
                    open.request = None;
                    self.events.push_back(Event::FolderFailed { folder, error });
                }
            }
            (Request::Unfollow, _) => {}
            (Request::Create(path), ServerMessage::Done) => {
                let result = Ok(());
                self.events.push_back(Event::Created { path, result });
            }
            (Request::Create(path), ServerMessage::Error(e)) => {
                let result = Err(e);
                self.events.push_back(Event::Created { path, result });
            }
            (
                Request::Open(document),
                ServerMessage::Opened {
                    channel,
                    id,
                    start,
                    current,
                },
            ) => return self.opened(document, channel, id, start, current),
            (Request::Move(path, new_path), ServerMessage::Done) => {
                let result = Ok(());
                self.events.push_back(Event::MovedTo {
                    path,
                    new_path,
                    result,
                });
            }
            (Request::Move(path, new_path), ServerMessage::Error(e)) => {
                // Then this was done before, but the answer was lost
                let is_done = e.moved.as_ref() == Some(&new_path);
                let result = if is_done { Ok(()) } else { Err(e) };
                self.events.push_back(Event::MovedTo {
                    path,
                    new_path,
                    result,
                });
            }
            (Request::Delete(path), ServerMessage::Done) => {
                let result = Ok(());
                self.events.push_back(Event::Deleted { path, result });
            }
            (Request::Delete(path), ServerMessage::Error(e)) => {
                let is_done = !is_in_trash(&path) && e.moved.as_deref().is_some_and(is_in_trash);
                let result = if is_done { Ok(()) } else { Err(e) };
                self.events.push_back(Event::Deleted { path, result });
            }
            (Request::Open(document), ServerMessage::Error(error)) => {
                if let Some(open) = self.documents.get_mut(&document)
                    && let Some(path) = &error.moved
                    && open.hops < MAX_HOPS
                {
                    open.hops += 1;
                    let path = path.clone();
                    self.set_path(document, &path);
                    self.send_open(document);
                } else if let Some(open) = self.documents.get_mut(&document) {
                    open.state = State::Failed;
                    self.events.push_back(Event::Failed { document, error });
                }
            }
            (Request::Submit(id, channel), ServerMessage::Accepted { count, rejected }) => {
                self.accepted(id, channel, count, rejected);
            }
            // The document was removed before that arrived, so nothing was stored. `Moved` has told about it.
            (Request::Submit(..) | Request::Present(..), ServerMessage::Error(e))
                if e.code == ErrorCode::NotFound => {}
            (Request::Present(..), ServerMessage::Error(e)) if e.code == ErrorCode::Unsupported => {
                self.has_presence = false;
            }
            (Request::Present(id, channel), ServerMessage::Done) => {
                if let Some(open) = self.documents.get_mut(&id)
                    && open.state == (State::Live { channel })
                {
                    open.is_presence_waiting = false;
                    self.send_presence(id);
                }
            }
            (_, ServerMessage::Error(e)) => return Err(ConnectionError::Refused(e)),
            (Request::Close, _) => {}
            _ => return protocol_error("an answer of the wrong type"),
        }
        Ok(())
    }

    fn opened(
        &mut self,
        document: DocumentId,
        channel: u64,
        id: Option<Uuid>,
        start: u64,
        revision: u64,
    ) -> Outcome {
        let Some(open) = self.documents.get_mut(&document) else {
            // It was closed in the meantime
            self.request(ClientMessage::Close { channel }, Request::Close);
            return Ok(());
        };
        open.hops = 0;
        open.right = None;
        let replica = &mut open.replica;
        let old_id = replica.document_id();
        if old_id.is_some() && old_id != id && replica.drafts().len() > 0 {
            // The user has to decide what happens to these changes
            open.state = State::Failed;
            let text = "there is another document at this address now";
            let error = RemoteError::new(ErrorCode::NotFound, text);
            self.events.push_back(Event::Failed { document, error });
            self.request(ClientMessage::Close { channel }, Request::Close);
            return Ok(());
        }
        if start != replica.revision() as u64 {
            if start != 0 {
                return protocol_error("the document starts at the wrong revision");
            }
            replica.restart();
        }
        replica.check_revision(usize::try_from(revision).unwrap_or(usize::MAX));
        open.state = State::CatchingUp { channel, revision };
        self.check_live(document);
        Ok(())
    }

    /// The document of a channel has another path, or was removed for good
    fn moved(&mut self, channel: u64, path: Option<String>) {
        let mut documents = self.documents.iter_mut();
        let Some((&id, _)) = documents.find(|(_, o)| o.state.is_channel(channel)) else {
            // It was closed in the meantime
            return;
        };
        match path {
            Some(path) => self.set_path(id, &path),
            None => {
                let error = RemoteError::new(ErrorCode::NotFound, "the document was deleted");
                self.closed(id, error);
            }
        }
    }

    fn may(&mut self, channel: u64, right: Right) {
        let mut documents = self.documents.iter_mut();
        let Some((&id, open)) = documents.find(|(_, o)| o.state.is_channel(channel)) else {
            return;
        };
        open.right = Some(right);
        if right == Right::None {
            let text = "you may not read this document any more";
            return self.closed(id, RemoteError::new(ErrorCode::NoRight, text));
        }
        self.events.push_back(Event::Right(id));
    }

    /// The server has closed the channel of a document
    fn closed(&mut self, id: DocumentId, error: RemoteError) {
        let Some(open) = self.documents.get_mut(&id) else {
            return;
        };
        open.state = State::Failed;
        open.submitted = None;
        if !open.people.is_empty() {
            self.events.push_back(Event::People(id));
        }
        open.forget_people();
        let document = id;
        self.events.push_back(Event::Failed { document, error });
    }

    fn person(&mut self, channel: u64, person: u64, presence: Option<Presence>) {
        let is_open = |o: &OpenDocument| o.state == (State::Live { channel });
        if let Some((id, open)) = self.documents.iter_mut().find(|(_, o)| is_open(o)) {
            match presence {
                Some(presence) => _ = open.people.insert(person, presence),
                None => _ = open.people.remove(&person),
            }
            self.events.push_back(Event::People(*id));
        }
    }

    /// When everything has been received after opening, show it, and send what is waiting
    fn check_live(&mut self, id: DocumentId) {
        if let Some(open) = self.documents.get_mut(&id)
            && let State::CatchingUp { channel, revision } = open.state
            && open.replica.revision() as u64 >= revision
        {
            open.state = State::Live { channel };
            open.failures = 0;
            open.replica.update_view();
            self.events.push_back(Event::Changed(id));
            if open.replica.unclear() > 0 {
                self.events.push_back(Event::Unclear(id));
            }
            self.submit(id);
        }
    }

    fn appended(
        &mut self,
        channel: u64,
        revision: u64,
        operations: &[u8],
        hash: [u8; 32],
    ) -> Outcome {
        let mut documents = self.documents.iter_mut();
        let open = documents.find(|(_, o)| o.state.is_channel(channel));
        let Some((&id, open)) = open else {
            // It was closed in the meantime
            return Ok(());
        };
        let start = open.replica.revision();
        // Only those that were sent can come back
        let sent = open.submitted.map_or(0, |(count, _)| count);
        let sent = open.replica.drafts().take(sent);
        let own: BTreeSet<_> = sent.filter_map(|draft| draft.info.id).collect();
        let count = match open.replica.receive(operations) {
            Ok(count)
                if open.replica.revision() as u64 == revision && open.replica.hash() == hash =>
            {
                count
            }
            result => {
                let reason = result.err().map(|e| e.to_string());
                let reason = reason.unwrap_or("the hash is different".to_string());
                self.start_again(id, channel, &reason);
                return Ok(());
            }
        };
        open.move_selections(start, &own);
        if let Some((_, confirmed)) = &mut open.submitted {
            *confirmed += count;
        }
        if matches!(open.state, State::Live { .. }) {
            open.replica.update_view();
            self.events.push_back(Event::Changed(id));
            // A selected node may have got its real id, or be gone
            self.send_presence(id);
        }
        self.check_live(id);
        Ok(())
    }

    /// This copy and that of the server are different, which should not happen. Get everything again.
    fn start_again(&mut self, id: DocumentId, channel: u64, reason: &str) {
        self.request(ClientMessage::Close { channel }, Request::Close);
        let Some(open) = self.documents.get_mut(&id) else {
            return;
        };
        open.replica.restart();
        open.submitted = None;
        open.forget_people();
        open.failures += 1;
        if open.failures < MAX_FAILURES {
            self.send_open(id);
        } else {
            open.state = State::Failed;
            let error = local_error(format!("the document can't be used: {reason}"));
            let document = id;
            self.events.push_back(Event::Failed { document, error });
        }
    }

    fn accepted(&mut self, id: DocumentId, channel: u64, count: u64, rejected: Option<String>) {
        let Some(open) = self.documents.get_mut(&id) else {
            return;
        };
        if open.state != (State::Live { channel }) {
            // It has been opened again since
            return;
        }
        // All that were accepted have already come back
        let is_expected = open.submitted.take().is_some_and(|(submitted, confirmed)| {
            confirmed as u64 == count && (confirmed < submitted) == rejected.is_some()
        });
        if !is_expected {
            let reason = "a wrong number of accepted transactions";
            return self.start_again(id, channel, reason);
        }
        if let Some(reason) = rejected {
            if let Some(draft) = open.replica.reject_first() {
                let document = id;
                self.events.push_back(Event::Rejected {
                    document,
                    draft,
                    reason,
                });
            }
            open.replica.update_view();
        }
        self.submit(id);
    }
}
