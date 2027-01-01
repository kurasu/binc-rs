//! What is in a folder, on a server or on this computer, kept up to date while the application looks at it (SP26)

use crate::Error;
use crate::handle::lock;
use crate::remote::{FIRST_DELAY, LAST_DELAY, ServerStatus, Session, refused_at};
#[cfg(target_arch = "wasm32")]
use crate::time::{Instant, sleep_until};
use crate::tokens::Access;
use binc_protocol::client;
use binc_protocol::message::{Details, Entry};
use binc_protocol::url::DocumentUrl;
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
use tokio::sync::Notify;
#[cfg(not(target_arch = "wasm32"))]
use tokio::time::{Instant, sleep_until};
use uuid::Uuid;

/// How often to look into folders on this computer
#[cfg(not(target_arch = "wasm32"))]
const INTERVAL: Duration = Duration::from_secs(2);

/// What is in a folder, by the path from there on
pub type Entries = BTreeMap<String, Entry>;

struct State {
    entries: Option<Arc<Entries>>,
    status: ServerStatus,
    access: Access,
    senders: Vec<Sender<()>>,
    callbacks: Vec<Box<dyn FnMut() + Send>>,
}

pub(crate) struct Shared {
    /// The server of the folder, if it is on one
    pub server: Option<DocumentUrl>,
    state: Mutex<State>,
    /// Connect again
    again: Notify,
    stop: Notify,
}

/// A folder that is followed until this is dropped. See `Repo::follow`.
pub struct FollowedFolder {
    pub(crate) shared: Arc<Shared>,
}

impl FollowedFolder {
    /// What is there, by the path from the folder on. `None` until it is known. Without a connection, this is what was there
    /// last.
    pub fn entries(&self) -> Option<Arc<Entries>> {
        lock(&self.shared.state).entries.clone()
    }

    /// `Live` means that changes are heard of as they happen. A folder on this computer is `Live` as long as it can be read.
    pub fn status(&self) -> ServerStatus {
        lock(&self.shared.state).status.clone()
    }

    /// Get something after every change of the entries or the status from now on
    pub fn subscribe(&self) -> Receiver<()> {
        let (sender, receiver) = channel();
        lock(&self.shared.state).senders.push(sender);
        receiver
    }

    /// Call a function after every change, possibly on another thread. It must be short and not use this folder.
    pub fn on_change(&self, callback: impl FnMut() + Send + 'static) {
        lock(&self.shared.state).callbacks.push(Box::new(callback));
    }

    /// Try at once to connect to the server
    pub fn retry(&self) {
        self.shared.again.notify_one();
    }

    fn new(server: Option<DocumentUrl>, access: Access) -> FollowedFolder {
        let state = State {
            entries: None,
            status: ServerStatus::Opening,
            access,
            senders: vec![],
            callbacks: vec![],
        };
        let shared = Arc::new(Shared {
            server,
            state: Mutex::new(state),
            again: Notify::new(),
            stop: Notify::new(),
        });
        FollowedFolder { shared }
    }

    pub(crate) fn on_server(
        url: DocumentUrl,
        below: bool,
        details: Details,
        access: Access,
    ) -> Result<FollowedFolder, Error> {
        let folder = FollowedFolder::new(Some(url.server()), access);
        let shared = folder.shared.clone();
        let run = async move {
            tokio::select! {
                () = shared.stay_connected(&url, below, details) => {}
                () = shared.stop.notified() => {}
            }
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(run);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            std::thread::Builder::new()
                .name("binc folder".to_string())
                .spawn(move || runtime.block_on(run))?;
        }
        Ok(folder)
    }

    /// `look` makes a list of what is there
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn on_this_computer(
        path: PathBuf,
        look: impl Fn(&std::path::Path) -> std::io::Result<Vec<Entry>> + Send + 'static,
    ) -> Result<FollowedFolder, Error> {
        let folder = FollowedFolder::new(None, Access::default());
        let shared = folder.shared.clone();
        let run = async move {
            loop {
                match look(&path) {
                    Ok(entries) => shared.set(ServerStatus::Live, Some(entries)),
                    // It can still be made
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        shared.set(ServerStatus::Live, Some(vec![]))
                    }
                    Err(e) => shared.set(ServerStatus::Offline(e.to_string()), None),
                }
                tokio::select! {
                    () = shared.again.notified() => {}
                    () = tokio::time::sleep(INTERVAL) => {}
                    () = shared.stop.notified() => return,
                }
            }
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        std::thread::Builder::new()
            .name("binc folder".to_string())
            .spawn(move || runtime.block_on(run))?;
        Ok(folder)
    }
}

impl Drop for FollowedFolder {
    fn drop(&mut self) {
        self.shared.stop.notify_one();
    }
}

impl Shared {
    /// Connect again, because somebody has logged in or out
    pub fn tokens_changed(&self, fixed: &str) {
        lock(&self.state).access.fixed = fixed.to_string();
        self.again.notify_one();
    }

    /// The entries stay if there are no others
    #[cfg(not(target_arch = "wasm32"))]
    fn set(&self, status: ServerStatus, entries: Option<Vec<Entry>>) {
        let entries = entries.map(|e| e.into_iter().map(|e| (e.name.clone(), e)).collect());
        self.set_entries(status, entries);
    }

    fn set_entries(&self, status: ServerStatus, entries: Option<Entries>) {
        let mut state = lock(&self.state);
        let state = &mut *state;
        let is_new = entries
            .as_ref()
            .is_some_and(|new| state.entries.as_deref() != Some(new));
        if !is_new && state.status == status {
            return;
        }
        state.status = status;
        if let Some(entries) = entries.filter(|_| is_new) {
            state.entries = Some(Arc::new(entries));
        }
        state.senders.retain(|sender| sender.send(()).is_ok());
        state.callbacks.iter_mut().for_each(|callback| callback());
    }

    async fn stay_connected(&self, url: &DocumentUrl, below: bool, details: Details) {
        let mut delay = FIRST_DELAY;
        loop {
            let access = lock(&self.state).access.clone();
            let connection = async {
                let mut session = Session::open(url, &access).await?;
                delay = FIRST_DELAY;
                self.listen(url, &mut session, below, details).await
            };
            // It is also given up when somebody logs in or out
            let error = tokio::select! {
                result = connection => result.err(),
                () = self.again.notified() => None,
            };
            let Some(error) = error else {
                continue;
            };
            let status = match error {
                Error::LoginNeeded(login) => ServerStatus::LoginNeeded(login),
                Error::NoConnection(reason) => ServerStatus::Offline(reason),
                other => ServerStatus::Failed(other.to_string()),
            };
            let can_retry = matches!(status, ServerStatus::Offline(_));
            self.set_entries(status, None);
            let time = Instant::now() + delay;
            tokio::select! {
                () = sleep_until(time), if can_retry => {}
                () = self.again.notified() => {}
            }
            // Not all clients should come back at the same time after the server was restarted
            let random = Uuid::new_v4().as_bytes()[0];
            delay = (delay * 2)
                .min(LAST_DELAY)
                .mul_f64(0.75 + f64::from(random) / 1024.0);
        }
    }

    /// Returns an error when the connection is lost
    async fn listen(
        &self,
        url: &DocumentUrl,
        session: &mut Session,
        below: bool,
        details: Details,
    ) -> Result<(), Error> {
        let path = url.path.trim_matches('/');
        let folder = session.client.follow(path, below, details);
        loop {
            match session.next_event().await? {
                client::Event::Folder(_) => {
                    let entries = session.client.folder(folder).cloned();
                    self.set_entries(ServerStatus::Live, entries);
                }
                client::Event::FolderFailed { error, .. } => {
                    return Err(refused_at(url, error));
                }
                _ => {}
            }
        }
    }
}
