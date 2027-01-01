//! A server for the live sync protocol, which stores the documents as files.
//!
//! One thread runs the engine of `binc_protocol` and does all the work on documents, so changes have a clear
//! order. The connections are tokio tasks, which only pass on messages. A client that is slow, sends too much or
//! sends nonsense only affects its own connection.

// The error is that of tungstenite
#![allow(clippy::result_large_err)]

mod login;
mod storage;

pub use login::LoginConfig;
pub use storage::FileStorage;

use binc_protocol::message::{Entry, RemoteError};
use binc_protocol::rights::RightsConfig;
use binc_protocol::server::{
    Action, ConnectionId, DEFAULT_MAX_ARRAY_SIZE, ListRequest, Person, Server,
};
use binc_protocol::transport::{
    self, PING_INTERVAL, Reader, Received, SILENCE, Writer, websocket_config,
};
use binc_protocol::url::WEBSOCKET_PROTOCOL;
use login::Login;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::{Handle, Runtime};
use tokio::sync::{Notify, Semaphore, mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::MaybeTlsStream;
use tokio_tungstenite::accept_hdr_async_with_config;
use tokio_tungstenite::tungstenite::handshake::server::{
    ErrorResponse, Request, Response, create_response,
};
use tokio_tungstenite::tungstenite::http::header::{ORIGIN, SEC_WEBSOCKET_PROTOCOL};
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode, Uri};

#[derive(Debug, Clone)]
pub struct Config {
    pub directory: PathBuf,
    /// The address for WebSocket connections. With port 0, the system picks one.
    pub address: SocketAddr,
    /// The address for plain TCP connections, if they are wanted
    pub tcp_address: Option<SocketAddr>,
    pub name: String,
    /// What clients need to know to be let in. If it is empty, everyone is, unless there is a login.
    pub token: String,
    /// Let people in who have an account somewhere else
    pub login: Option<LoginConfig>,
    /// Who may do what where no document says anything (SP27)
    pub rights: RightsConfig,
    /// The size of the largest message from a client, and so of the largest file that can be uploaded
    pub max_message: usize,
    /// The number of bytes in the largest array, without compression
    pub max_array: usize,
    pub max_connections: usize,
    /// Remove history from documents that is older than this. By default, everything is kept.
    pub keep_history: Option<Duration>,
    /// Remove documents for good that were deleted longer ago than this. By default, they stay in the trash.
    pub keep_trash: Option<Duration>,
    /// How often to look for old history in documents that are open, and into the trash
    pub compaction_interval: Duration,
    /// Web pages that may connect if there is no token, such as `https://example.com`. Those on this computer
    /// always can.
    pub origins: Vec<String>,
}

impl Config {
    pub fn new(directory: impl Into<PathBuf>, address: SocketAddr) -> Config {
        Config {
            directory: directory.into(),
            address,
            tcp_address: None,
            name: concat!("binc-server ", env!("CARGO_PKG_VERSION")).to_string(),
            token: String::new(),
            login: None,
            rights: RightsConfig::default(),
            max_message: 16 << 20,
            max_array: DEFAULT_MAX_ARRAY_SIZE,
            max_connections: 1000,
            keep_history: None,
            keep_trash: None,
            compaction_interval: Duration::from_secs(3600),
            origins: vec![],
        }
    }
}

/// A client has this long for the first message, and to receive each one
const PATIENCE: Duration = Duration::from_secs(30);

/// A client that is this many bytes behind gets nothing more. When it connects again, it continues where it was.
const MAX_QUEUED: usize = 32 << 20;

/// Messages from clients that wait for the engine
const QUEUE_LENGTH: usize = 64;

/// What the engine has to do
enum Input {
    Connect(Outbox, oneshot::Sender<ConnectionId>),
    Message(ConnectionId, Vec<u8>),
    Disconnect(ConnectionId),
    /// Whose token it is
    Checked(ConnectionId, Result<Person, RemoteError>),
    /// The token is not valid any more
    Expired(ConnectionId),
    /// What is in a directory
    Listed(ListRequest, io::Result<Vec<Entry>>),
    /// Look for old history, and into the trash
    Tick,
    /// There may be something to tell those who follow directories
    Tell,
}

/// Messages to a client. The connection is closed after sending them when this is dropped.
struct Outbox {
    sender: mpsc::UnboundedSender<Vec<u8>>,
    /// The number of bytes that have not been sent
    queued: Arc<AtomicUsize>,
    /// Tells to close the connection at once
    abort: Arc<Notify>,
    /// Checks the token, and tells when it expires
    check: Option<AbortHandle>,
}

impl Drop for Outbox {
    fn drop(&mut self) {
        if let Some(check) = &self.check {
            check.abort();
        }
    }
}

/// Checks tokens in the background, so that the engine never waits for the provider
struct Checker {
    login: Arc<Login>,
    runtime: Handle,
    /// The engine ends when nobody else can send anything
    inputs: mpsc::WeakSender<Input>,
}

impl Checker {
    fn start(&self, id: ConnectionId, token: String) -> AbortHandle {
        let (login, inputs) = (self.login.clone(), self.inputs.clone());
        let send = async move |input| {
            if let Some(inputs) = inputs.upgrade() {
                let _ = inputs.send(input).await;
            }
        };
        let check = async move {
            let (person, expiry) = match login.check(&token).await {
                Ok(result) => result,
                Err(e) => return send(Input::Checked(id, Err(e))).await,
            };
            send(Input::Checked(id, Ok(person))).await;
            // The clock may be changed, and doesn't go on while the computer sleeps
            while let Ok(left) = expiry.duration_since(SystemTime::now()) {
                tokio::time::sleep(left.min(Duration::from_secs(60))).await;
            }
            send(Input::Expired(id)).await;
        };
        self.runtime.spawn(check).abort_handle()
    }
}

/// Wakes the engine when it is time to tell something
struct Alarm {
    runtime: Handle,
    inputs: mpsc::WeakSender<Input>,
    /// When it is going to do that
    time: Option<u64>,
}

impl Alarm {
    fn set(&mut self, time: Option<u64>) {
        let Some(time) = time.filter(|time| self.time.is_none_or(|next| *time < next)) else {
            return;
        };
        self.time = Some(time);
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let wait = Duration::from_millis(time).saturating_sub(now.unwrap_or_default());
        let inputs = self.inputs.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(wait.min(MAX_WAIT)).await;
            if let Some(inputs) = inputs.upgrade() {
                let _ = inputs.send(Input::Tell).await;
            }
        });
    }
}

/// Longer only happens if the clock was changed
const MAX_WAIT: Duration = Duration::from_secs(2);

fn run_engine(
    mut server: Server<FileStorage>,
    mut inputs: mpsc::Receiver<Input>,
    checker: Option<Checker>,
    mut alarm: Alarm,
) {
    let mut outboxes: HashMap<ConnectionId, Outbox> = HashMap::new();
    while let Some(input) = inputs.blocking_recv() {
        // Storing changes takes a few milliseconds, but not longer if there are more. So everything that has arrived
        // in the meantime is handled together. Nobody is told anything before that.
        let mut actions = vec![];
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        server.set_time(now.map_or(0, |now| now.as_millis() as u64));
        let mut next = Some(input);
        let mut count = 0;
        while let Some(input) = next.take() {
            actions.extend(match input {
                Input::Connect(outbox, reply) => {
                    let id = server.connect();
                    outboxes.insert(id, outbox);
                    if reply.send(id).is_err() {
                        outboxes.remove(&id);
                        server.disconnect(id);
                    }
                    // It has not opened anything, so there is nobody to tell
                    vec![]
                }
                Input::Message(id, message) => server.receive(id, &message),
                Input::Disconnect(id) => {
                    outboxes.remove(&id);
                    server.disconnect(id)
                }
                Input::Checked(id, result) => server.checked(id, result),
                Input::Expired(id) => server.expire(id),
                Input::Listed(list, result) => server.listed(&list, result),
                Input::Tick => server.tick(),
                Input::Tell => {
                    alarm.time = None;
                    vec![]
                }
            });
            count += 1;
            if count < QUEUE_LENGTH {
                next = inputs.try_recv().ok();
            }
        }
        actions.extend(server.tell());
        alarm.set(server.next_time());
        let actions = server.sync(actions);

        // How far each client was behind before. One answer can be larger than the limit.
        let mut behind: HashMap<ConnectionId, usize> = HashMap::new();
        let mut actions = VecDeque::from(actions);
        while let Some(action) = actions.pop_front() {
            match action {
                Action::Close(id) => _ = outboxes.remove(&id),
                Action::Check(id, token) => {
                    if let (Some(checker), Some(outbox)) = (&checker, outboxes.get_mut(&id)) {
                        outbox.check = Some(checker.start(id, token));
                    }
                }
                Action::Send(id, message) => {
                    let Some(outbox) = outboxes.get(&id) else {
                        continue;
                    };
                    let queued = || outbox.queued.load(Ordering::Relaxed);
                    if *behind.entry(id).or_insert_with(queued) > MAX_QUEUED {
                        log::warn!("connection {id} is too slow");
                        outbox.abort.notify_one();
                        outboxes.remove(&id);
                        actions.extend(server.disconnect(id));
                    } else {
                        outbox.queued.fetch_add(message.len(), Ordering::Relaxed);
                        // If this fails, the connection is closed, and the engine will be told
                        let _ = outbox.sender.send(message);
                    }
                }
            }
        }
    }
}

/// What the connections have in common
struct Shared {
    config: Config,
    inputs: mpsc::Sender<Input>,
    connections: Arc<Semaphore>,
}

/// Without a token, any web page that someone on this computer opens could connect to a server that is only
/// meant for local use. Browsers tell where a page is from, and other programs don't send an origin.
fn is_allowed(origin: &str, config: &Config) -> bool {
    let is_local = || {
        let uri = origin.parse::<Uri>().ok();
        let host = uri.as_ref().and_then(Uri::host);
        host.is_some_and(|h| matches!(h, "localhost" | "127.0.0.1" | "[::1]"))
    };
    let needs_token = !config.token.is_empty() || config.login.is_some();
    needs_token || config.origins.iter().any(|o| o == origin) || is_local()
}

impl Shared {
    fn check(&self, request: &Request, mut response: Response) -> Result<Response, ErrorResponse> {
        let refuse = |status: StatusCode| {
            let mut refused = create_response(request)
                .unwrap_or_default()
                .map(|()| Some(status.to_string()));
            *refused.status_mut() = status;
            Err(refused)
        };
        if request.uri().path() != "/binc" {
            return refuse(StatusCode::NOT_FOUND);
        }
        if let Some(origin) = request.headers().get(ORIGIN)
            && !origin.to_str().is_ok_and(|o| is_allowed(o, &self.config))
        {
            log::warn!("refused a web page: {origin:?}");
            return refuse(StatusCode::FORBIDDEN);
        }
        let protocols = request.headers().get_all(SEC_WEBSOCKET_PROTOCOL).iter();
        let mut protocols = protocols.filter_map(|p| p.to_str().ok());
        if protocols.any(|p| p.split(',').any(|p| p.trim() == WEBSOCKET_PROTOCOL)) {
            let protocol = HeaderValue::from_static(WEBSOCKET_PROTOCOL);
            response
                .headers_mut()
                .insert(SEC_WEBSOCKET_PROTOCOL, protocol);
        }
        Ok(response)
    }

    async fn handshake(&self, stream: TcpStream, is_tcp: bool) -> io::Result<(Reader, Writer)> {
        if is_tcp {
            return transport::tcp(stream, self.config.max_message);
        }
        stream.set_nodelay(true)?;
        let stream = accept_hdr_async_with_config(
            MaybeTlsStream::Plain(stream),
            |request: &Request, response| self.check(request, response),
            Some(websocket_config(self.config.max_message)),
        );
        let stream = stream.await.map_err(io::Error::other)?;
        Ok(transport::websocket(stream))
    }

    async fn serve(&self, stream: TcpStream, is_tcp: bool) -> io::Result<()> {
        let (reader, writer) = timeout(PATIENCE, self.handshake(stream, is_tcp)).await??;
        let (sender, messages) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let abort = Arc::new(Notify::new());
        let outbox = Outbox {
            sender,
            queued: queued.clone(),
            abort: abort.clone(),
            check: None,
        };
        let (reply, id) = oneshot::channel();
        let stopped = || io::Error::other("the server has stopped");
        let connect = Input::Connect(outbox, reply);
        self.inputs.send(connect).await.map_err(|_| stopped())?;
        let id = id.await.map_err(|_| stopped())?;

        // Whichever ends first ends the connection
        let result = tokio::select! {
            result = self.receive(id, reader) => result,
            result = send(writer, messages, &queued) => result,
            () = abort.notified() => Ok(()),
        };
        let _ = self.inputs.send(Input::Disconnect(id)).await;
        result
    }

    async fn receive(&self, id: ConnectionId, mut reader: Reader) -> io::Result<()> {
        let mut deadline = Instant::now() + PATIENCE;
        let mut is_first = true;
        loop {
            let has_deadline = is_first || reader.has_pings();
            let received = tokio::select! {
                received = reader.receive() => received?,
                () = sleep_until(deadline), if has_deadline => {
                    return Err(io::ErrorKind::TimedOut.into());
                }
            };
            match received {
                None => return Ok(()),
                Some(Received::Ping) if is_first => {}
                Some(Received::Ping) => deadline = Instant::now() + SILENCE,
                Some(Received::Message(message)) => {
                    is_first = false;
                    // Waits while the engine is busy, and so does the client
                    let input = Input::Message(id, message);
                    if self.inputs.send(input).await.is_err() {
                        return Ok(());
                    }
                    deadline = Instant::now() + SILENCE;
                }
            }
        }
    }
}

async fn send(
    mut writer: Writer,
    mut messages: mpsc::UnboundedReceiver<Vec<u8>>,
    queued: &AtomicUsize,
) -> io::Result<()> {
    let mut next_ping = Instant::now() + PING_INTERVAL;
    loop {
        tokio::select! {
            message = messages.recv() => {
                let Some(message) = message else {
                    let _ = timeout(PATIENCE, writer.close()).await;
                    return Ok(());
                };
                let size = message.len();
                timeout(PATIENCE, writer.send(message)).await??;
                queued.fetch_sub(size, Ordering::Relaxed);
            }
            () = sleep_until(next_ping) => {
                timeout(PATIENCE, writer.ping()).await??;
                next_ping = Instant::now() + PING_INTERVAL;
            }
        }
    }
}

async fn accept(shared: Arc<Shared>, listener: TcpListener, is_tcp: bool) {
    loop {
        // The others wait until one leaves
        let permit = shared.connections.clone().acquire_owned().await;
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                // Such as too many open files
                log::warn!("can't accept a connection: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let shared = shared.clone();
        tokio::spawn(async move {
            log::info!("{peer} connected");
            match shared.serve(stream, is_tcp).await {
                Ok(()) => log::info!("{peer} disconnected"),
                Err(e) => log::info!("{peer} disconnected: {e}"),
            }
            drop(permit);
        });
    }
}

/// A server that runs in the background, until this is dropped
pub struct Running {
    pub address: SocketAddr,
    pub tcp_address: Option<SocketAddr>,
    runtime: Option<Runtime>,
    engine: Option<std::thread::JoinHandle<()>>,
}

/// Start a server. Every change that a client knows to be accepted is on the disk already, so it can be stopped
/// at any time.
pub fn start(config: Config) -> io::Result<Running> {
    let mut storage = FileStorage::new(&config.directory)?;
    let runtime = Runtime::new()?;
    let (inputs, receiver) = mpsc::channel(QUEUE_LENGTH);
    storage.list_in_background(runtime.handle().clone(), inputs.downgrade());
    let mut server = Server::new(storage, &config.name, &config.token, config.max_message)
        .with_max_array_size(config.max_array)
        .with_rights(config.rights.clone())
        .with_history(config.keep_history.map(|keep| keep.as_millis() as u64))
        .with_trash(config.keep_trash.map(|keep| keep.as_millis() as u64));
    let login = config.login.clone().map(Login::new).transpose()?;
    if let Some(login) = &login {
        server = server.with_login(login.info());
    }
    let listener = runtime.block_on(TcpListener::bind(config.address))?;
    let address = listener.local_addr()?;
    let tcp_listener = match config.tcp_address {
        Some(address) => Some(runtime.block_on(TcpListener::bind(address))?),
        None => None,
    };
    let tcp_address = tcp_listener.as_ref().map(TcpListener::local_addr);
    let tcp_address = tcp_address.transpose()?;

    let checker = login.map(|login| Checker {
        login: Arc::new(login),
        runtime: runtime.handle().clone(),
        inputs: inputs.downgrade(),
    });
    let alarm = Alarm {
        runtime: runtime.handle().clone(),
        inputs: inputs.downgrade(),
        time: None,
    };
    let engine = std::thread::Builder::new()
        .name("engine".to_string())
        .spawn(move || run_engine(server, receiver, checker, alarm))?;
    if config.keep_history.is_some() || config.keep_trash.is_some() {
        let (inputs, interval) = (inputs.clone(), config.compaction_interval);
        runtime.spawn(async move {
            loop {
                if inputs.send(Input::Tick).await.is_err() {
                    return;
                }
                tokio::time::sleep(interval).await;
            }
        });
    }
    let shared = Arc::new(Shared {
        connections: Arc::new(Semaphore::new(config.max_connections)),
        config,
        inputs,
    });
    runtime.spawn(accept(shared.clone(), listener, false));
    if let Some(listener) = tcp_listener {
        runtime.spawn(accept(shared, listener, true));
    }
    Ok(Running {
        address,
        tcp_address,
        runtime: Some(runtime),
        engine: Some(engine),
    })
}

impl Running {
    /// Wait until the engine ends, which only happens if it has a bug. The server can't go on then.
    pub fn wait(mut self) {
        if let Some(engine) = self.engine.take() {
            let _ = engine.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // This closes all connections, and the engine ends when none is left
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_secs(1));
        }
        if let Some(engine) = self.engine.take() {
            let _ = engine.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        let mut config = Config::new(".", ([127, 0, 0, 1], 0).into());
        config.origins = vec!["https://example.com".to_string()];
        for (origin, expected) in [
            ("https://example.com", true),
            ("http://localhost:8080", true),
            ("http://127.0.0.1", true),
            ("http://[::1]:1", true),
            ("https://evil.com", false),
            ("http://localhost.evil.com", false),
            ("https://example.com.evil.com", false),
            ("null", false),
        ] {
            assert_eq!(is_allowed(origin, &config), expected, "{origin}");
        }
        config.token = "secret".to_string();
        assert!(is_allowed("https://evil.com", &config));
    }
}
