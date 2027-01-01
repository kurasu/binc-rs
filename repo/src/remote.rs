//! A document on a server. A thread keeps the connection, or in a browser a task, so everything else works
//! without waiting for it.

use crate::cache::{Cache, Pending};
use crate::events::Subscribers;
use crate::handle::lock;
#[cfg(target_arch = "wasm32")]
use crate::time::{Instant, sleep_until, timeout};
use crate::tokens::{Access, Token};
use crate::{Error, Event, Notice};
use binc::document::Document;
use binc::replica::{Replica, Unconfirmed};
use binc::text::Selection;
use binc_protocol::client::{self, Client, DocumentId, Status};
#[cfg(target_arch = "wasm32")]
use binc_protocol::message::{Details, Entry};
use binc_protocol::message::{ErrorCode, LoginInfo, Presence, RemoteError};
use binc_protocol::transport::{self, Reader, Received, SILENCE, Writer};
use binc_protocol::url::DocumentUrl;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
#[cfg(not(target_arch = "wasm32"))]
use tokio::time::{Instant, sleep_until, timeout};
use uuid::Uuid;

/// The name that servers see
const NAME: &str = concat!("binc-repo ", env!("CARGO_PKG_VERSION"));

pub(crate) const PATIENCE: Duration = Duration::from_secs(20);
/// The time before trying to connect again, which doubles every time
pub(crate) const FIRST_DELAY: Duration = Duration::from_millis(500);
pub(crate) const LAST_DELAY: Duration = Duration::from_secs(30);
/// Changes are stored on this computer after this time, if the server has not confirmed them by then
const SAVE_DELAY: Duration = Duration::from_millis(200);
/// How long to wait for the server when a document is closed
const LAST_WAIT: Duration = Duration::from_secs(2);
/// The copy of the document is only there to save time later
const SAVE_DOCUMENT_DELAY: Duration = Duration::from_secs(5);

/// How a document on a server is doing
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
    /// Connecting, or receiving the document
    Opening,
    /// Changes are sent and received as they happen
    Live,
    /// There is no connection, for this reason. It is tried again and again. Editing works, and the changes are
    /// sent later.
    Offline(String),
    /// The server doesn't let us in, or the document can't be opened. See `DocHandle::retry`.
    Failed(String),
    /// Somebody has to log in, and then `Repo::tokens_changed` has to be called. Editing works if the document has
    /// been received before.
    LoginNeeded(Box<LoginInfo>),
}

enum Connection {
    Trying,
    Connected,
    Lost(String),
    Refused(String),
    LoginNeeded(Box<LoginInfo>),
}

pub(crate) struct State {
    /// The same as in `Shared`
    url: Arc<Mutex<DocumentUrl>>,
    pub client: Client,
    pub id: DocumentId,
    connection: Connection,
    failure: Option<RemoteError>,
    access: Access,
    /// Who made the changes that have not been sent, if it is known
    person: String,
    /// Connect again, although there is a connection
    is_outdated: bool,
    pub subscribers: Subscribers,
    pub notice: Option<Notice>,
}

impl State {
    pub fn replica(&self) -> &Replica {
        let replica = self.client.replica(self.id);
        replica.expect("the document is open until the end")
    }

    /// Where the document is now
    pub fn url(&self) -> DocumentUrl {
        lock(&self.url).clone()
    }

    /// Whether the document was on the server, but isn't any more
    pub fn is_gone(&self) -> bool {
        let is_missing = |e: &RemoteError| e.code == ErrorCode::NotFound;
        self.failure.as_ref().is_some_and(is_missing) && self.replica().is_received()
    }

    pub fn names(&self) -> Vec<String> {
        self.client.names().to_vec()
    }

    pub fn people(&self) -> Vec<Presence> {
        let people = self.client.people(self.id);
        people.map_or(vec![], |p| p.into_values().collect())
    }

    pub fn status(&self) -> ServerStatus {
        match (&self.connection, &self.failure) {
            (Connection::Refused(reason), _) => ServerStatus::Failed(reason.clone()),
            (Connection::LoginNeeded(login), _) => ServerStatus::LoginNeeded(login.clone()),
            (_, Some(error)) => ServerStatus::Failed(error.text.clone()),
            (Connection::Lost(reason), _) => ServerStatus::Offline(reason.clone()),
            (Connection::Trying, _) => ServerStatus::Opening,
            (Connection::Connected, _) => match self.client.status(self.id) {
                Some(Status::Live) => ServerStatus::Live,
                _ => ServerStatus::Opening,
            },
        }
    }

    /// Whether there are changes that the server will answer
    fn is_sending(&self) -> bool {
        self.replica().drafts().len() > 0 && self.replica().unclear() == 0
    }

    fn pending(&self, url: String) -> Pending {
        let mut unconfirmed = self.replica().unconfirmed();
        if self.client.status(self.id) == Some(Status::Live) && unconfirmed.unclear == 0 {
            // They may be sent before this is stored the next time
            unconfirmed.sent = unconfirmed.drafts.len();
        }
        Pending {
            url,
            session: self.client.session(),
            connections: self.client.connections(),
            person: self.person.clone(),
            unconfirmed,
        }
    }

    /// Use a token for the next connection. Fails if there are changes of somebody else.
    fn use_token(&mut self, token: &Token) -> Result<(), String> {
        if !token.person.is_empty() && token.person != self.person {
            if !self.person.is_empty() && self.replica().drafts().len() > 0 {
                return Err(
                    "somebody else changed this document here, and that has not been sent yet. They have to \
                     log in again first"
                        .to_string(),
                );
            }
            self.person = token.person.clone();
        }
        self.client.set_token(&token.text);
        Ok(())
    }

    /// Pass on what happened. Returns whether anything did.
    fn handle_events(&mut self) {
        while let Some(event) = self.client.next_event() {
            match event {
                client::Event::Changed(_) => self.subscribers.send(&Event::Changed),
                client::Event::Rejected { reason, .. } => {
                    self.subscribers.send(&Event::Rejected { reason });
                    self.subscribers.send(&Event::Changed);
                }
                client::Event::Unclear(_) => self.subscribers.send(&Event::Unclear),
                client::Event::People(_) => self.subscribers.send(&Event::People),
                client::Event::Failed { error, .. } => self.failure = Some(error),
                client::Event::Right(_) => self.subscribers.send(&Event::Right),
                client::Event::Moved(id) => {
                    if let Some(path) = self.client.path(id) {
                        lock(&self.url).path = path.to_string();
                    }
                    self.subscribers.send(&Event::Moved);
                }
                _ => {}
            }
        }
    }
}

struct Shared {
    /// The address of the server, without a document
    server: DocumentUrl,
    /// Where the document is now. This has its own lock, because it is needed while somebody edits, to open a source.
    url: Arc<Mutex<DocumentUrl>>,
    state: Mutex<State>,
    /// Something may have to be sent, or tried again
    wake: Notify,
    stop: Notify,
    /// For those who wait for something. Used with `state`.
    #[cfg(not(target_arch = "wasm32"))]
    changed: std::sync::Condvar,
}

pub(crate) struct Remote {
    shared: Arc<Shared>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Remote {
    pub fn open(url: DocumentUrl, access: Access, folder: Option<&Path>) -> Result<Remote, Error> {
        let mut client = Client::new(NAME, "", Uuid::new_v4());
        let mut person = String::new();
        let mut replica = Replica::new(Uuid::new_v4());
        let mut cache = None;
        let mut notice = None;
        if let Some(folder) = folder {
            match Cache::open(folder, &url.to_string()) {
                Ok(stored) => {
                    let mut unconfirmed = Unconfirmed::default();
                    if let Some(pending) = stored.pending {
                        let session = pending.session;
                        client = Client::resume(NAME, "", session, pending.connections);
                        person = pending.person;
                        unconfirmed = pending.unconfirmed;
                    }
                    replica = Replica::resume(Uuid::new_v4(), stored.document, unconfirmed);
                    notice = stored.damaged.map(Notice::DamagedChanges);
                    cache = Some(stored.cache);
                }
                // The other program stores its changes, but not this one
                Err(e) if e.kind() == io::ErrorKind::ResourceBusy => {
                    notice = Some(Notice::NotStored);
                }
                Err(e) => return Err(e.into()),
            }
        }
        let id = client.open_replica(&url.path, replica);
        let server = url.server();
        let url = Arc::new(Mutex::new(url));
        let state = State {
            url: url.clone(),
            client,
            id,
            connection: Connection::Trying,
            failure: None,
            access,
            person,
            is_outdated: false,
            subscribers: Subscribers::default(),
            notice,
        };
        let shared = Arc::new(Shared {
            server,
            url,
            state: Mutex::new(state),
            wake: Notify::new(),
            stop: Notify::new(),
            #[cfg(not(target_arch = "wasm32"))]
            changed: std::sync::Condvar::new(),
        });
        let worker = Worker {
            shared: shared.clone(),
            cache,
            not_moved: None,
            save_at: None,
            save_document_at: None,
        };
        #[cfg(target_arch = "wasm32")]
        {
            wasm_bindgen_futures::spawn_local(worker.run());
            Ok(Remote { shared })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let thread = std::thread::Builder::new()
                .name("binc".to_string())
                .spawn(move || runtime.block_on(worker.run()))?;
            Ok(Remote {
                shared,
                thread: Some(thread),
            })
        }
    }

    pub fn server(&self) -> &DocumentUrl {
        &self.shared.server
    }

    pub fn url(&self) -> DocumentUrl {
        lock(&self.shared.url).clone()
    }

    /// Look for the document at another path, because it was put there
    pub fn set_path(&self, path: &str) {
        let mut state = lock(&self.shared.state);
        let id = state.id;
        state.client.set_path(id, path);
        state.handle_events();
        drop(state);
        self.retry();
    }

    /// Give up a document that is gone, with all changes
    pub fn discard(&self) {
        let mut state = lock(&self.shared.state);
        let id = state.id;
        state.failure = None;
        state.client.discard(id, Uuid::new_v4());
        state.handle_events();
        self.shared.wake.notify_one();
    }

    pub fn read<R>(&self, read: impl FnOnce(&State) -> R) -> R {
        read(&lock(&self.shared.state))
    }

    /// Edit the document, and send the result
    pub fn edit<R>(&self, edit: impl FnOnce(&mut Client, DocumentId) -> R) -> Result<R, Error> {
        let mut state = lock(&self.shared.state);
        let state = &mut *state;
        if !state.replica().is_received() {
            return Err(Error::NotReceived);
        }
        let result = edit(&mut state.client, state.id);
        state.handle_events();
        self.shared.wake.notify_one();
        Ok(result)
    }

    pub fn set_presence(&self, presence: Presence) {
        let mut state = lock(&self.shared.state);
        let id = state.id;
        state.client.set_presence(id, presence);
        self.shared.wake.notify_one();
    }

    pub fn set_selection(&self, selection: Option<Selection>) {
        let mut state = lock(&self.shared.state);
        let id = state.id;
        state.client.set_selection(id, selection);
        self.shared.wake.notify_one();
    }

    pub fn subscribe(&self, subscribe: impl FnOnce(&mut Subscribers)) {
        subscribe(&mut lock(&self.shared.state).subscribers);
    }

    /// Use another token from the next connection on
    pub fn set_token(&self, token: &str) {
        lock(&self.shared.state).access.fixed = token.to_string();
    }

    /// Connect again with another token
    pub fn tokens_changed(&self) {
        {
            let mut state = lock(&self.shared.state);
            state.is_outdated = true;
            state.connection = Connection::Trying;
        }
        self.retry();
    }

    pub fn retry(&self) {
        let mut state = lock(&self.shared.state);
        let id = state.id;
        state.failure = None;
        if !matches!(state.connection, Connection::Connected) {
            state.connection = Connection::Trying;
        }
        state.client.retry(id);
        self.shared.wake.notify_one();
    }

    /// Wait until the document is here, and everything has been sent. Fails at once if there is no connection.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, limit: Duration) -> Result<(), Error> {
        let is_waiting = |state: &mut State| match state.status() {
            ServerStatus::Opening => true,
            ServerStatus::Live => state.is_sending(),
            _ => false,
        };
        let state = lock(&self.shared.state);
        let result = self
            .shared
            .changed
            .wait_timeout_while(state, limit, is_waiting);
        let (state, result) = result.unwrap_or_else(|e| e.into_inner());
        match state.status() {
            ServerStatus::Offline(reason) => Err(Error::NoConnection(reason)),
            ServerStatus::Failed(reason) => Err(match &state.failure {
                Some(error) => refused(error.clone()),
                None => Error::Server(reason),
            }),
            ServerStatus::LoginNeeded(login) => Err(Error::LoginNeeded(login)),
            _ if state.replica().unclear() > 0 => Err(Error::Unclear),
            _ if result.timed_out() => Err(no_connection("the server doesn't answer")),
            _ => Ok(()),
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.shared.stop.notify_one();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(thread) = self.thread.take()
            // The last handle can be in a callback, which this thread runs
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

/// Why a connection ended
enum End {
    Lost(String),
    Refused(String),
    /// The token is missing or not accepted any more
    LoginNeeded(Box<LoginInfo>),
    /// Connect again at once
    Again,
}

struct Worker {
    shared: Arc<Shared>,
    cache: Option<Cache>,
    /// The address for which the files can't be used
    not_moved: Option<String>,
    save_at: Option<Instant>,
    save_document_at: Option<Instant>,
}

impl Shared {
    /// Returns when nobody uses the document any more, and the last changes have been sent if possible
    async fn stopped(&self) {
        self.stop.notified().await;
        let start = Instant::now();
        let is_sending = || {
            let state = lock(&self.state);
            state.status() == ServerStatus::Live && state.is_sending()
        };
        while is_sending() && start.elapsed() < LAST_WAIT {
            sleep_until(Instant::now() + Duration::from_millis(5)).await;
        }
    }
}

impl Worker {
    async fn run(mut self) {
        let shared = self.shared.clone();
        tokio::select! {
            () = self.stay_connected() => {}
            () = shared.stopped() => {}
        }
        self.save(true);
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        let mut state = lock(&self.shared.state);
        let before = state.status();
        change(&mut state);
        state.handle_events();
        if state.status() != before {
            state.subscribers.send(&Event::Status);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.shared.changed.notify_all();
    }

    async fn stay_connected(&mut self) {
        let mut delay = FIRST_DELAY;
        // A token that has just expired is replaced without asking anyone
        let mut refused = None;
        loop {
            let access = {
                let mut state = lock(&self.shared.state);
                state.is_outdated = false;
                state.access.clone()
            };
            let was_refused = refused.is_some();
            let token = access.token(&self.shared.server, refused.take()).await;
            let mut end = match token {
                Ok(token) => {
                    let result = lock(&self.shared.state).use_token(&token);
                    match result {
                        Ok(()) => {
                            let (end, was_live) = self.connect().await;
                            if was_live {
                                delay = FIRST_DELAY;
                            }
                            let is_new = was_live || !was_refused;
                            if matches!(end, End::LoginNeeded(_))
                                && is_new
                                && !token.text.is_empty()
                            {
                                refused = Some(token.text);
                            }
                            end
                        }
                        Err(reason) => End::Refused(reason),
                    }
                }
                Err(reason) => End::Lost(reason),
            };
            let is_outdated = lock(&self.shared.state).is_outdated;
            if is_outdated || (refused.is_some() && access.fixed.is_empty()) {
                end = End::Again;
            } else {
                refused = None;
            }
            let retry_at = match end {
                End::Again => Some(Instant::now()),
                End::Lost(_) => Some(Instant::now() + delay),
                End::Refused(_) | End::LoginNeeded(_) => None,
            };
            self.change(|state| {
                state.client.disconnected();
                state.failure = None;
                state.connection = match end {
                    End::Again => Connection::Trying,
                    End::Lost(reason) => Connection::Lost(reason),
                    End::Refused(reason) => Connection::Refused(reason),
                    End::LoginNeeded(login) => Connection::LoginNeeded(login),
                };
            });
            self.wait_to_retry(retry_at).await;
            self.change(|state| state.connection = Connection::Trying);
            // Not all clients should come back at the same time after the server was restarted
            let random = Uuid::new_v4().as_bytes()[0];
            delay = (delay * 2)
                .min(LAST_DELAY)
                .mul_f64(0.75 + f64::from(random) / 1024.0);
        }
    }

    /// Also returns whether the document could be opened
    async fn connect(&mut self) -> (End, bool) {
        match timeout(PATIENCE, transport::connect(&self.shared.server)).await {
            Ok(Ok((reader, writer))) => self.follow(reader, writer).await,
            Ok(Err(e)) => (End::Lost(e.to_string()), false),
            Err(_) => (End::Lost("the server doesn't answer".to_string()), false),
        }
    }

    /// Wait until this time, or until the user wants to try again. Edits are stored in the meantime.
    async fn wait_to_retry(&mut self, time: Option<Instant>) {
        loop {
            self.plan_saving();
            let time_to_save = self.next_save();
            tokio::select! {
                () = sleep_until(time.unwrap_or_else(Instant::now)), if time.is_some() => return,
                () = self.shared.wake.notified() => {
                    if matches!(lock(&self.shared.state).connection, Connection::Trying) {
                        return;
                    }
                }
                () = sleep_until(time_to_save.unwrap_or_else(Instant::now)),
                    if time_to_save.is_some() => self.save(false),
            }
        }
    }

    /// Exchange changes until the connection ends. Also returns whether the document could be opened.
    async fn follow(&mut self, mut reader: Reader, mut writer: Writer) -> (End, bool) {
        self.change(|state| {
            state.client.connected();
            state.connection = Connection::Connected;
        });
        // If this program is restarted, it must not use the same connection number again
        if self.cache.is_some() {
            self.save_at = Some(Instant::now());
            self.save(false);
        }
        let mut was_live = false;
        let mut last_received = Instant::now();
        let mut asked = None;
        loop {
            loop {
                let message = lock(&self.shared.state).client.next_message();
                let Some(message) = message else {
                    break;
                };
                match timeout(PATIENCE, writer.send(message)).await {
                    // All messages of a client have an answer
                    Ok(Ok(())) => asked = Some(Instant::now()),
                    Ok(Err(e)) => {
                        // The server may have said why it closed the connection
                        if let Some(end) = self.last_words(&mut reader).await {
                            return (end, was_live);
                        }
                        return (End::Lost(e.to_string()), was_live);
                    }
                    Err(_) => return (End::Lost("the connection is stuck".into()), was_live),
                }
            }
            was_live |= lock(&self.shared.state).status() == ServerStatus::Live;
            if lock(&self.shared.state).is_outdated {
                writer.close().await;
                return (End::Again, was_live);
            }
            self.plan_saving();
            let time_to_save = self.next_save();
            let deadline = match asked {
                // Without pings, only a missing answer tells that the connection is lost
                Some(time) if !reader.has_pings() => time + SILENCE,
                _ => last_received + SILENCE,
            };
            tokio::select! {
                received = reader.receive() => {
                    last_received = Instant::now();
                    asked = None;
                    match received {
                        Ok(Some(Received::Message(message))) => {
                            if let Some(end) = self.receive(&message) {
                                return (end, was_live);
                            }
                        }
                        Ok(Some(Received::Ping)) => {}
                        Ok(None) => {
                            return (End::Lost("the server closed the connection".into()), was_live);
                        }
                        Err(e) => return (End::Lost(e.to_string()), was_live),
                    }
                }
                () = self.shared.wake.notified() => {}
                () = sleep_until(deadline), if reader.has_pings() || asked.is_some() => {
                    return (End::Lost("the server is silent".into()), was_live);
                }
                () = sleep_until(time_to_save.unwrap_or_else(Instant::now)),
                    if time_to_save.is_some() => self.save(false),
            }
        }
    }

    async fn last_words(&mut self, reader: &mut Reader) -> Option<End> {
        let receive = async {
            while let Ok(Some(received)) = reader.receive().await {
                if let Received::Message(message) = received
                    && let Some(end) = self.receive(&message)
                {
                    return Some(end);
                }
            }
            None
        };
        timeout(Duration::from_secs(1), receive)
            .await
            .ok()
            .flatten()
    }

    fn receive(&self, message: &[u8]) -> Option<End> {
        let mut result = Ok(());
        self.change(|state| result = state.client.receive(message));
        match result {
            Ok(()) => None,
            Err(client::ConnectionError::Refused(e)) => Some(match e.code {
                ErrorCode::Replaced => End::Again,
                // Trying again would not change anything
                ErrorCode::Token => match e.login {
                    Some(login) => End::LoginNeeded(login),
                    None => End::Refused(e.text),
                },
                ErrorCode::NotAllowed | ErrorCode::Version { .. } | ErrorCode::Malformed => {
                    End::Refused(e.text)
                }
                _ => End::Lost(e.text),
            }),
            Err(e) => Some(End::Lost(e.to_string())),
        }
    }

    /// Decide when to save, if something has changed
    fn plan_saving(&mut self) {
        let Some(cache) = &self.cache else {
            return;
        };
        let state = lock(&self.shared.state);
        let replica = state.replica();
        let is_moved = {
            let url = state.url().to_string();
            url != cache.url && self.not_moved.as_ref() != Some(&url)
        };
        if (replica.drafts().len() > 0 || is_moved) && self.save_at.is_none() {
            self.save_at = Some(Instant::now() + SAVE_DELAY);
        }
        // Not while it is only partly here, unless it stays like that
        if cache.needs_document(replica) && self.save_document_at.is_none() {
            self.save_document_at = Some(Instant::now() + SAVE_DOCUMENT_DELAY);
        }
    }

    fn next_save(&self) -> Option<Instant> {
        [self.save_at, self.save_document_at]
            .into_iter()
            .flatten()
            .min()
    }

    fn save(&mut self, is_end: bool) {
        let Some(cache) = &mut self.cache else {
            return;
        };
        let now = Instant::now();
        let url = lock(&self.shared.state).url().to_string();
        let mut result = Ok(());
        if url != cache.url && self.not_moved.as_ref() != Some(&url) {
            let pending = lock(&self.shared.state).pending(url.clone());
            match cache.move_to(&pending) {
                Ok(true) => self.not_moved = None,
                Ok(false) => self.not_moved = Some(url),
                Err(e) => {
                    self.not_moved = Some(url);
                    result = Err(e);
                }
            }
        }
        let with_document = is_end || self.save_document_at.is_some_and(|t| t <= now);
        let (pending, document) = {
            let state = lock(&self.shared.state);
            let replica = state.replica();
            let is_wanted = with_document && cache.needs_document(replica);
            let document = is_wanted.then(|| (replica.confirmed().clone(), replica.revision()));
            (state.pending(cache.url.clone()), document)
        };
        let result = result
            .and_then(|()| cache.save_pending(&pending))
            .and_then(|()| {
                let Some((document, revision)) = document else {
                    return Ok(());
                };
                let mut bytes = vec![];
                document.write(&mut bytes)?;
                cache.save_document(&bytes, revision)
            });
        let has_drafts = !pending.unconfirmed.drafts.is_empty();
        self.save_at = None;
        if with_document {
            self.save_document_at = None;
        }
        if let Err(e) = result {
            // The changes are still in memory, and are sent as usual
            self.change(|state| state.notice = Some(Notice::CantStore(e.to_string())));
            if has_drafts {
                self.save_at = Some(now + LAST_DELAY);
            }
        }
    }
}

pub(crate) fn no_connection(e: impl ToString) -> Error {
    Error::NoConnection(e.to_string())
}

/// The same for a request about something at this address
pub(crate) fn refused_at(url: &DocumentUrl, mut e: RemoteError) -> Error {
    match e.moved.take() {
        Some(path) => {
            let url = DocumentUrl {
                path,
                ..url.clone()
            };
            Error::Moved(url.to_string())
        }
        None => refused(e),
    }
}

pub(crate) fn refused(e: RemoteError) -> Error {
    match e.login {
        Some(login) => Error::LoginNeeded(login),
        None if e.code == ErrorCode::NotFound => Error::NotFound(e.text),
        None if e.code == ErrorCode::NoRight => Error::NoRight(e.text),
        None => Error::Server(e.text),
    }
}

/// A connection for requests, without documents
pub(crate) struct Session {
    pub client: Client,
    reader: Reader,
    pub writer: Writer,
}

impl Session {
    pub async fn open(url: &DocumentUrl, access: &Access) -> Result<Session, Error> {
        let token = access.token(url, None).await.map_err(no_connection)?;
        match Session::with_token(url, &token).await {
            // It may have expired
            Err(Error::LoginNeeded(_)) if !token.text.is_empty() && access.fixed.is_empty() => {
                let token = access.token(url, Some(token.text)).await;
                Session::with_token(url, &token.map_err(no_connection)?).await
            }
            result => result,
        }
    }

    async fn with_token(url: &DocumentUrl, token: &Token) -> Result<Session, Error> {
        let connection = timeout(PATIENCE, transport::connect(url)).await;
        let connection = connection.map_err(|_| no_connection("the server doesn't answer"))?;
        let (reader, writer) = connection.map_err(no_connection)?;
        let mut client = Client::new(NAME, &token.text, Uuid::new_v4());
        client.connected();
        let mut session = Session {
            client,
            reader,
            writer,
        };
        while !matches!(session.next_event().await?, client::Event::Connected) {}
        Ok(session)
    }

    pub async fn next_event(&mut self) -> Result<client::Event, Error> {
        loop {
            self.send().await?;
            if let Some(event) = self.client.next_event() {
                return Ok(event);
            }
            let received = timeout(SILENCE, self.receive()).await;
            received.map_err(|_| no_connection("the server doesn't answer"))??;
        }
    }

    /// Send everything that the client has to say
    pub async fn send(&mut self) -> Result<(), Error> {
        while let Some(message) = self.client.next_message() {
            let sent = timeout(PATIENCE, self.writer.send(message)).await;
            let sent = sent.map_err(|_| no_connection("the connection is stuck"))?;
            sent.map_err(no_connection)?;
        }
        Ok(())
    }

    /// Wait for one message. Nothing is lost if this is dropped before it is done.
    pub async fn receive(&mut self) -> Result<(), Error> {
        match self.reader.receive().await.map_err(no_connection)? {
            None => Err(no_connection("the server closed the connection")),
            Some(Received::Ping) => Ok(()),
            Some(Received::Message(message)) => {
                self.client.receive(&message).map_err(|e| match e {
                    client::ConnectionError::Refused(e) => refused(e),
                    e => no_connection(e),
                })
            }
        }
    }
}

/// Connect, do one thing, and return the result
async fn request<R>(
    url: DocumentUrl,
    access: Access,
    start: impl FnOnce(&mut Client) -> Result<(), Error>,
    mut finish: impl FnMut(client::Event) -> Option<Result<R, Error>>,
) -> Result<R, Error> {
    let mut session = Session::open(&url, &access).await?;
    start(&mut session.client)?;
    loop {
        let event = session.next_event().await?;
        if let Some(result) = finish(event) {
            session.writer.close().await;
            return result;
        }
    }
}

/// Wait for a request to end
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn block_on<R: Send>(
    request: impl Future<Output = Result<R, Error>> + Send,
) -> Result<R, Error> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // An application that uses tokio itself can't start another runtime on the same thread
    let result = std::thread::scope(|s| s.spawn(|| runtime.block_on(request)).join());
    result.map_err(|_| Error::Server("the request failed because of a bug".to_string()))?
}

/// What is in a directory. Other programs have `Lists`.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn list(url: DocumentUrl, access: Access) -> Result<Vec<Entry>, Error> {
    let path = url.path.trim_matches('/').to_string();
    let start = move |client: &mut Client| {
        client.list(&path, Details::NONE);
        Ok(())
    };
    request(url, access, start, |event| match event {
        client::Event::Listing { result, .. } => Some(result.map_err(refused)),
        _ => None,
    })
    .await
}

pub(crate) async fn upload(
    url: DocumentUrl,
    access: Access,
    mut document: Document,
) -> Result<(), Error> {
    let path = url.path.clone();
    let start = move |client: &mut Client| {
        client.create(&path, &mut document)?;
        Ok(())
    };
    request(url, access, start, |event| match event {
        client::Event::Created { result, .. } => Some(result.map_err(|e| match e.code {
            ErrorCode::AlreadyExists => {
                Error::Server("there is already another document with this name".to_string())
            }
            _ => refused(e),
        })),
        _ => None,
    })
    .await
}

/// Give something another path on the same server
pub(crate) async fn move_to(
    url: DocumentUrl,
    access: Access,
    id: Option<Uuid>,
    new_path: String,
) -> Result<(), Error> {
    let path = url.path.clone();
    let start = move |client: &mut Client| {
        client.move_to(&path, id, &new_path);
        Ok(())
    };
    request(url.clone(), access, start, |event| match event {
        client::Event::MovedTo { result, .. } => Some(result.map_err(|e| match e.code {
            ErrorCode::AlreadyExists => {
                Error::Server("there is already something with this name".to_string())
            }
            _ => too_old_or(&url, e),
        })),
        _ => None,
    })
    .await
}

pub(crate) async fn delete(
    url: DocumentUrl,
    access: Access,
    id: Option<Uuid>,
) -> Result<(), Error> {
    let path = url.path.clone();
    let start = move |client: &mut Client| {
        client.delete(&path, id);
        Ok(())
    };
    request(url.clone(), access, start, |event| match event {
        client::Event::Deleted { result, .. } => Some(result.map_err(|e| too_old_or(&url, e))),
        _ => None,
    })
    .await
}

/// Put a document back that is in the trash, or gone. The path is the old one if there is none.
pub(crate) async fn restore(
    remote: &Remote,
    access: Access,
    to: Option<DocumentUrl>,
) -> Result<(), Error> {
    let url = remote.url();
    let to = match to {
        Some(to) if to.server() != *remote.server() => return Err(other_server()),
        Some(to) => to,
        None => url.without_trash(),
    };
    if to == url && !remote.read(State::is_gone) {
        return Ok(());
    }
    if remote.read(State::is_gone) {
        let document = remote.read(|state| {
            let replica = state.replica();
            // Otherwise only a part of it may be here
            (!replica.is_received_again()).then(|| replica.confirmed().clone())
        });
        upload(to.clone(), access, document.ok_or(Error::NotReceived)?).await?;
        remote.set_path(&to.path);
    } else {
        let id = remote.read(|state| state.replica().document_id());
        // Those who have it open hear of it, and so does this one
        move_to(url, access, id, to.path).await?;
    }
    Ok(())
}

fn too_old_or(url: &DocumentUrl, e: RemoteError) -> Error {
    match e.code {
        ErrorCode::Unsupported => {
            let text = "this server is too old for moving and deleting documents";
            Error::Server(text.to_string())
        }
        _ => refused_at(url, e),
    }
}

pub(crate) fn other_server() -> Error {
    Error::Address("a document can only be moved on the same server".to_string())
}
