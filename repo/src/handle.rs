#[cfg(not(target_arch = "wasm32"))]
use crate::cache::Cache;
use crate::events::{Event, Subscribers};
#[cfg(not(target_arch = "wasm32"))]
use crate::file::ReadFile;
use crate::file::{OpenFile, canonical, read};
use crate::folder::{self, FollowedFolder};
#[cfg(not(target_arch = "wasm32"))]
use crate::lists::Lists;
use crate::remote::{self, Remote, ServerStatus};
use crate::sources::Permissions;
#[cfg(not(target_arch = "wasm32"))]
use crate::sources::files::Readers;
use crate::timeline::{LogEntry, Timeline, log, snapshots};
use crate::tokens::{Access, Tokens};
use crate::view::Source;
use crate::{Error, Notice, View};
use binc::document::Document;
use binc::node_id::NodeId;
use binc::operation::{Operation, TransactionInfo};
#[cfg(not(target_arch = "wasm32"))]
use binc::summary::Summaries;
use binc::text::Selection;
use binc::transaction::Transaction;
#[cfg(not(target_arch = "wasm32"))]
use binc_protocol::directory;
use binc_protocol::message::{Details, Entry, Presence};
use binc_protocol::moves::is_in_trash;
use binc_protocol::rights::Right;
use binc_protocol::url::DocumentUrl;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
use uuid::Uuid;

/// Gives access to documents. A program usually has one.
#[derive(Clone, Default)]
pub struct Repo {
    shared: Arc<Mutex<Shared>>,
}

#[derive(Default)]
pub(crate) struct Shared {
    storage: Option<PathBuf>,
    access: Access,
    /// The documents in files that are open now, by canonical path
    files: HashMap<PathBuf, Weak<Mutex<State>>>,
    remotes: Vec<Weak<Remote>>,
    folders: Vec<Weak<folder::Shared>>,
    permissions: Permissions,
    permissions_folder: Option<PathBuf>,
    /// Files that are only read, because they are sources (SP17)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) readers: Readers,
    /// Connections for lists, by server
    #[cfg(not(target_arch = "wasm32"))]
    lists: HashMap<String, Lists>,
    /// What is known about files
    #[cfg(not(target_arch = "wasm32"))]
    summaries: Arc<Summaries>,
}

/// A document that is open. Copies of a handle are for the same document.
///
/// All methods return at once, except those that use a file, and `wait` and `upload`. Don't call any inside of
/// [`DocHandle::transact`]: use the transaction there.
#[derive(Clone)]
pub struct DocHandle {
    repo: Repo,
    inner: Inner,
}

#[derive(Clone)]
pub(crate) enum Inner {
    Local(Arc<Mutex<State>>),
    Remote(Arc<Remote>),
}

/// A document that is not on a server
pub(crate) struct State {
    pub(crate) document: Arc<Document>,
    /// Not in the document, or moving the cursor would copy it while there is a view
    selection: Option<Selection>,
    file: Option<OpenFile>,
    /// Then nothing can be edited
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) reader: Option<ReadFile>,
    notice: Option<Notice>,
    is_changed: bool,
    pub(crate) subscribers: Subscribers,
}

/// Where a document is stored
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// Nowhere yet
    Memory,
    File(PathBuf),
    Server {
        url: String,
        status: ServerStatus,
        /// The number of transactions that the server has not confirmed
        pending: usize,
    },
}

/// How much of the history stays, see `DocHandle::compact`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Everything since a time, in milliseconds since 1970
    Since(u64),
    /// Everything after a revision, such as the end of the range of a snapshot in `DocHandle::snapshots`
    After(usize),
    /// Only the document as it is now
    Nothing,
}

/// What `DocHandle::compact` did
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    /// The number of transactions and snapshots that are gone, and of those that are left
    pub removed: usize,
    pub kept: usize,
    /// The number of bytes in a file with the document, before and after
    pub old_size: usize,
    pub new_size: usize,
}

/// What `Repo::move_document` did after moving
#[derive(Debug, Default)]
pub struct Relocated {
    /// The number of sources that have another address now
    pub corrected: usize,
    /// Why they could not be corrected
    pub problem: Option<Error>,
}

/// What was done with a document, see `DocHandle::history`
#[derive(Debug, Clone, Default)]
pub struct History {
    /// The operations up to now. The last one is the newest.
    pub done: Vec<Operation>,
    /// The operations that can be redone, starting with the next one
    pub undone: Vec<Operation>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // After a panic in the function of a transaction, the document is as it was before. See `State::change`.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn parse_url(url: &str) -> Result<DocumentUrl, Error> {
    let url = DocumentUrl::parse(url).map_err(|e| Error::Address(e.to_string()))?;
    if cfg!(target_arch = "wasm32") && url.websocket_url().is_none() {
        return Err(Error::Address(
            "a browser can't use binc+tcp://".to_string(),
        ));
    }
    Ok(url)
}

impl Repo {
    pub fn new() -> Repo {
        Repo::default()
    }

    /// Store documents of servers in this folder, so that they can be edited without a connection, and changes
    /// are not lost when the program ends before they have been sent. Affects those that are opened later.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn with_storage(self, folder: impl Into<PathBuf>) -> Repo {
        let folder = folder.into();
        lock(&self.shared).storage = Some(folder.clone());
        self.with_permissions(folder)
    }

    /// Store there which sources elsewhere may be opened, see `allow_source`. `with_storage` includes this.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_permissions(self, folder: impl Into<PathBuf>) -> Repo {
        let folder = folder.into();
        let mut shared = lock(&self.shared);
        shared.permissions = Permissions::load(&folder);
        shared.permissions_folder = Some(folder);
        drop(shared);
        self
    }

    /// Get tokens for servers from here, so that people can log in. Affects documents that are opened later.
    #[must_use]
    pub fn with_tokens(self, tokens: Arc<dyn Tokens>) -> Repo {
        let mut shared = lock(&self.shared);
        shared.access.tokens = Some(tokens);
        shared.access_changed();
        drop(shared);
        self
    }

    /// The token for servers, for documents that are opened later. As long as it is not empty, it is used instead
    /// of those from `with_tokens`.
    pub fn set_token(&self, token: &str) {
        let mut shared = lock(&self.shared);
        shared.access.fixed = token.to_string();
        shared.access_changed();
    }

    /// Connect again to a server, because somebody has logged in or out there. The path has no meaning.
    pub fn tokens_changed(&self, server: &str) -> Result<(), Error> {
        let server = parse_url(server)?.server();
        #[cfg_attr(target_arch = "wasm32", expect(unused_mut))]
        let mut shared = lock(&self.shared);
        #[cfg(not(target_arch = "wasm32"))]
        shared.lists.remove(&server.to_string());
        for remote in shared.remotes.iter().filter_map(Weak::upgrade) {
            if *remote.server() == server {
                remote.set_token(&shared.access.fixed);
                remote.tokens_changed();
            }
        }
        for folder in shared.folders.iter().filter_map(Weak::upgrade) {
            if folder.server.as_ref() == Some(&server) {
                folder.tokens_changed(&shared.access.fixed);
            }
        }
        Ok(())
    }

    fn local(&self, document: Document) -> State {
        State {
            document: Arc::new(document),
            selection: None,
            file: None,
            #[cfg(not(target_arch = "wasm32"))]
            reader: None,
            notice: None,
            is_changed: false,
            subscribers: Subscribers::default(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn reading(&self, file: ReadFile, document: Document) -> State {
        State {
            reader: Some(file),
            ..self.local(document)
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn open_to_read(&self, path: &Path) -> Result<DocHandle, Error> {
        self.open(path)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn shared(&self) -> &Arc<Mutex<Shared>> {
        &self.shared
    }

    /// The function also gets the folder where they are stored
    pub(crate) fn use_permissions<R>(
        &self,
        f: impl FnOnce(&mut Permissions, Option<&Path>) -> R,
    ) -> R {
        let shared = &mut *lock(&self.shared);
        f(
            &mut shared.permissions,
            shared.permissions_folder.as_deref(),
        )
    }

    pub(crate) fn handle(&self, inner: Inner) -> DocHandle {
        let repo = self.clone();
        DocHandle { repo, inner }
    }

    /// Make an empty document, which is not saved anywhere yet
    pub fn create(&self) -> DocHandle {
        let state = self.local(Document::default());
        self.handle(Inner::Local(Arc::new(Mutex::new(state))))
    }

    /// Open a document from the contents of a file, for example one that was uploaded to a web page. It is not
    /// saved anywhere yet. Look at `DocHandle::notice` afterwards.
    pub fn open_bytes(&self, bytes: &[u8]) -> Result<DocHandle, Error> {
        let (document, notice) = read(bytes)?;
        let state = State {
            notice,
            ..self.local(document)
        };
        Ok(self.handle(Inner::Local(Arc::new(Mutex::new(state)))))
    }

    /// Open a file, or a document on a server by its address, such as `binc://host/path`. If it is already open,
    /// this is another handle for the same document. Look at `DocHandle::notice` afterwards.
    ///
    /// A damaged file is opened as far as possible. A document from a server is empty until it has been
    /// received, unless there is a copy on this computer. Use `DocHandle::wait` or `subscribe` for that.
    pub fn open(&self, path: impl AsRef<Path>) -> Result<DocHandle, Error> {
        let path = path.as_ref();
        if let Some(url) = path.to_str().filter(|p| p.contains("://")) {
            return self.open_url(url);
        }
        let path = canonical(path)?;
        let mut shared = lock(&self.shared);
        if let Some(state) = shared.files.get(&path).and_then(Weak::upgrade) {
            return Ok(self.handle(Inner::Local(state)));
        }
        let (file, document, notice) = OpenFile::open(path.clone())?;
        let state = Arc::new(Mutex::new(State {
            file: Some(file),
            notice,
            ..self.local(document)
        }));
        shared.files.retain(|_, state| state.strong_count() > 0);
        shared.files.insert(path, Arc::downgrade(&state));
        Ok(self.handle(Inner::Local(state)))
    }

    fn open_url(&self, url: &str) -> Result<DocHandle, Error> {
        let url = parse_url(url)?;
        let mut shared = lock(&self.shared);
        // Its address can be another one than when it was opened
        let mut remotes = shared.remotes.iter().filter_map(Weak::upgrade);
        if let Some(remote) = remotes.find(|remote| remote.url() == url) {
            let status = remote.read(|s| s.status());
            if matches!(
                status,
                ServerStatus::Failed(_) | ServerStatus::LoginNeeded(_)
            ) {
                // The reason may have been the token, or that there was no document yet
                remote.set_token(&shared.access.fixed);
                remote.retry();
            }
            return Ok(self.handle(Inner::Remote(remote)));
        }
        let remote = Arc::new(Remote::open(
            url,
            shared.access.clone(),
            shared.storage.as_deref(),
        )?);
        shared.remotes.retain(|remote| remote.strong_count() > 0);
        shared.remotes.push(Arc::downgrade(&remote));
        Ok(self.handle(Inner::Remote(remote)))
    }

    /// The contents of a directory on a server. Waits for the answer.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn list(&self, url: &str) -> Result<Vec<Entry>, Error> {
        self.list_with(url, Details::NONE)
    }

    /// Like `list`, with details about what is there. The path is that of a directory on this computer or on a
    /// server, which doesn't tell what it doesn't know. The connection to the server is kept for some time.
    ///
    /// Hidden files are left out. The order is not defined for directories on this computer.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn list_with(&self, path: impl AsRef<Path>, details: Details) -> Result<Vec<Entry>, Error> {
        let path = path.as_ref();
        let Some(url) = path.to_str().filter(|p| p.contains("://")) else {
            let known = lock(&self.shared).summaries.clone();
            return Ok(directory::list(path, details, true, &known)?);
        };
        let url = parse_url(url)?;
        self.lists(&url)?.get(&url.path, details)
    }

    /// Hear about everything that changes in a directory (SP26), or also in those below it, on this computer or on a server.
    /// The paths of the entries begin after that of the directory, which doesn't have to exist yet. Doesn't wait:
    /// `FollowedFolder::entries` has what is there as soon as it is known.
    ///
    /// The connection to the server is open until the result is dropped, so follow a directory and everything below it rather
    /// than many of them. With `Details::LAST_CHANGE`, an application sees which documents somebody has changed, and who.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn follow(
        &self,
        path: impl AsRef<Path>,
        below: bool,
        details: Details,
    ) -> Result<FollowedFolder, Error> {
        let path = path.as_ref();
        if let Some(url) = path.to_str().filter(|p| p.contains("://")) {
            return self.follow_on_server(url, below, details);
        }
        let known = lock(&self.shared).summaries.clone();
        FollowedFolder::on_this_computer(path.to_path_buf(), move |path| match below {
            true => directory::list_below(path, details, &known),
            false => directory::list(path, details, true, &known),
        })
    }

    /// Hear about everything that changes in a directory of a server (SP26), or also in those below it.
    /// `FollowedFolder::entries` has what is there as soon as it is known.
    #[cfg(target_arch = "wasm32")]
    pub fn follow(
        &self,
        url: &str,
        below: bool,
        details: Details,
    ) -> Result<FollowedFolder, Error> {
        self.follow_on_server(url, below, details)
    }

    fn follow_on_server(
        &self,
        url: &str,
        below: bool,
        details: Details,
    ) -> Result<FollowedFolder, Error> {
        let folder = FollowedFolder::on_server(parse_url(url)?, below, details, self.access())?;
        let mut shared = lock(&self.shared);
        shared.folders.retain(|folder| folder.strong_count() > 0);
        shared.folders.push(Arc::downgrade(&folder.shared));
        Ok(folder)
    }

    /// The connection for the lists of a server
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn lists(&self, url: &DocumentUrl) -> Result<Lists, Error> {
        let mut shared = lock(&self.shared);
        let server = url.server().to_string();
        if let Some(lists) = shared.lists.get(&server) {
            return Ok(lists.clone());
        }
        let lists = Lists::new(url.clone(), shared.access.clone())?;
        shared.lists.insert(server, lists.clone());
        Ok(lists)
    }

    /// Give a document or a directory on a server another address there. Those who have it open keep it open. Fails if
    /// there is something at the new address. The id is that of the document, if it is known: then nothing happens if there
    /// is another one by now, and `Error::Moved` tells where this one is.
    ///
    /// Waits for the answer. If there is none, it can be tried again. The sources (SP17) of a document that gets into another
    /// directory should follow, see `DocHandle::correct_sources`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn move_to(&self, url: &str, id: Option<Uuid>, new_url: &str) -> Result<(), Error> {
        let (url, new_url) = (parse_url(url)?, parse_url(new_url)?);
        if url.server() != new_url.server() {
            return Err(remote::other_server());
        }
        let access = self.access();
        remote::block_on(remote::move_to(url, access, id, new_url.path))
    }

    /// Like `move_to`, for one document with this id. Its relative addresses of sources (SP17) are corrected afterwards. If
    /// only that fails, the document has still moved, and `Relocated` tells what went wrong.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn move_document(&self, url: &str, id: Uuid, new_url: &str) -> Result<Relocated, Error> {
        self.move_to(url, Some(id), new_url)?;
        let folder = |url: &str| -> Result<String, Error> {
            // Documents in the trash still have the addresses for the old place
            let path = parse_url(url)?.without_trash().path;
            Ok(path.rsplit_once('/').map_or("", |(f, _)| f).to_string())
        };
        if folder(url)? == folder(new_url)? {
            return Ok(Relocated::default());
        }
        let old = Location::Server {
            url: url.to_string(),
            status: ServerStatus::Live,
            pending: 0,
        };
        let correct = || {
            let doc = self.open(new_url)?;
            doc.wait(remote::PATIENCE)?;
            let count = doc.correct_sources(&old)?;
            doc.wait(remote::PATIENCE).map(|()| count)
        };
        Ok(match correct() {
            Ok(corrected) => Relocated {
                corrected,
                problem: None,
            },
            Err(e) => Relocated {
                corrected: 0,
                problem: Some(e),
            },
        })
    }

    /// Whether there is a copy of this document on this computer, see `with_storage`. Then it can be opened without a
    /// connection, and also if it isn't on the server any more.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn has_copy(&self, url: &str) -> bool {
        let storage = lock(&self.shared).storage.clone();
        let url = parse_url(url).ok();
        storage
            .zip(url)
            .is_some_and(|(folder, url)| Cache::exists(&folder, &url.to_string()))
    }

    /// `move_to` for browsers, where nothing can wait
    #[cfg(target_arch = "wasm32")]
    pub async fn move_to_async(
        &self,
        url: &str,
        id: Option<Uuid>,
        new_url: &str,
    ) -> Result<(), Error> {
        let (url, new_url) = (parse_url(url)?, parse_url(new_url)?);
        if url.server() != new_url.server() {
            return Err(remote::other_server());
        }
        remote::move_to(url, self.access(), id, new_url.path).await
    }

    /// Put a document or a directory of a server into the trash there, where it can still be opened and changed, see
    /// `trash` and `DocHandle::restore`. **What is in the trash already is removed for good,** and the address of the
    /// trash itself empties it. Otherwise like `move_to`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn delete(&self, url: &str, id: Option<Uuid>) -> Result<(), Error> {
        remote::block_on(remote::delete(parse_url(url)?, self.access(), id))
    }

    /// `delete` for browsers, where nothing can wait
    #[cfg(target_arch = "wasm32")]
    pub async fn delete_async(&self, url: &str, id: Option<Uuid>) -> Result<(), Error> {
        remote::delete(parse_url(url)?, self.access(), id).await
    }

    /// The contents of a directory on a server. This is `list` for browsers, where nothing can wait.
    #[cfg(target_arch = "wasm32")]
    pub async fn list_async(&self, url: &str) -> Result<Vec<Entry>, Error> {
        remote::list(parse_url(url)?, self.access()).await
    }

    fn access(&self) -> Access {
        lock(&self.shared).access.clone()
    }
}

impl Shared {
    /// Other tokens are used from now on
    fn access_changed(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.lists.clear();
    }
}

impl State {
    /// Change the document. It is only copied if there is a view of it.
    fn change<R>(&mut self, change: impl FnOnce(&mut Document) -> R) -> R {
        /// If the function panics, the nodes may not match the journal
        struct Guard<'a>(&'a mut Document, bool);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                if !self.1 {
                    self.0.recompute();
                }
            }
        }
        let mut guard = Guard(Arc::make_mut(&mut self.document), false);
        guard.0.set_selection(self.selection);
        let result = change(guard.0);
        self.selection = guard.0.selection();
        guard.1 = true;
        result
    }

    /// The contents for the file, with a checkpoint (SP12) if it is time for one
    fn encode_to_save(&mut self) -> Result<Vec<u8>, Error> {
        if self.is_changed && self.document.needs_checkpoint() {
            self.change(Document::add_checkpoint);
        }
        encode(&self.document)
    }

    fn changed(&mut self) {
        self.is_changed = true;
        self.subscribers.send(&Event::Changed);
    }

    fn saved(&mut self) {
        self.is_changed = false;
        self.notice = None;
        self.subscribers.send(&Event::Saved);
    }
}

fn encode(document: &Document) -> Result<Vec<u8>, Error> {
    let mut bytes = vec![];
    document.write(&mut bytes)?;
    Ok(bytes)
}

/// Copy the operations that are asked for, but not more
fn last(operations: &[Operation], count: usize) -> Vec<Operation> {
    operations[operations.len().saturating_sub(count)..].to_vec()
}

/// What an editor of texts draws, all from the same moment
#[derive(Clone, Default)]
pub struct Shown {
    pub view: View,
    /// See `DocHandle::selection`
    pub selection: Option<Selection>,
    /// See `DocHandle::people`
    pub people: Vec<Presence>,
}

impl DocHandle {
    /// What opened this document
    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    /// The document as it is now
    pub fn view(&self) -> View {
        View(match &self.inner {
            Inner::Local(state) => Source::Document(lock(state).document.clone()),
            Inner::Remote(remote) => Source::Nodes(remote.read(|s| s.replica().snapshot())),
        })
    }

    /// The document as it is now, with the cursors that belong to it. An editor of texts has to draw these, because with one
    /// call for each, others could change something in between, and the cursors would be in other places.
    pub fn shown(&self) -> Shown {
        match &self.inner {
            Inner::Local(state) => {
                let state = lock(state);
                Shown {
                    view: View(Source::Document(state.document.clone())),
                    selection: state
                        .selection
                        .and_then(|s| s.within(&state.document.nodes)),
                    people: vec![],
                }
            }
            Inner::Remote(remote) => remote.read(|state| {
                let replica = state.replica();
                let nodes = replica.snapshot();
                Shown {
                    selection: replica.selection().and_then(|s| s.within(&nodes)),
                    view: View(Source::Nodes(nodes)),
                    people: state.people(),
                }
            }),
        }
    }

    /// Make some edits as one transaction. If the function returns an error, nothing is changed.
    pub fn transact<R>(
        &self,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, Error> {
        self.transact_with(TransactionInfo::default(), edit)
    }

    /// Like `transact`, and stores who made the change, when, and why
    pub fn transact_with<R>(
        &self,
        info: TransactionInfo,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, Error> {
        let mut is_empty = info == TransactionInfo::default();
        let edit = |tx: &mut Transaction| {
            let result = edit(tx)?;
            is_empty &= tx.is_empty();
            Ok(result)
        };
        match &self.inner {
            Inner::Local(state) => {
                let mut state = lock(state);
                let result = state.change(|document| document.transact_with(info, edit))?;
                if !is_empty {
                    state.changed();
                }
                Ok(result)
            }
            Inner::Remote(remote) => {
                self.check_right()?;
                let result = remote.edit(|client, id| client.transact(id, info, edit))??;
                if !is_empty {
                    remote.subscribe(|s| s.send(&Event::Changed));
                }
                Ok(result)
            }
        }
    }

    /// Mark the document as it is now as a version that somebody may want to come back to. The message is its name, or
    /// empty if there is nothing special about it.
    ///
    /// An application that wants to keep every saved version calls this before it saves, if
    /// `has_changed_since_snapshot`. On a server, where nobody saves, it is something that a person does.
    ///
    /// Undo never removes a snapshot. The edits before it stay in the file, and undo adds others that reverse them.
    pub fn add_snapshot(&self, info: TransactionInfo) -> Result<(), Error> {
        match &self.inner {
            Inner::Local(state) => {
                let mut state = lock(state);
                state.change(|document| document.add_snapshot(info))?;
                state.changed();
            }
            Inner::Remote(remote) => {
                self.check_right()?;
                remote.edit(|client, id| client.add_snapshot(id, info))??;
                remote.subscribe(|s| s.send(&Event::Changed));
            }
        }
        Ok(())
    }

    /// Whether something has changed since the last snapshot. If there is none, whether there is anything at all.
    pub fn has_changed_since_snapshot(&self) -> bool {
        match &self.inner {
            Inner::Local(state) => lock(state).document.has_changed_since_snapshot(),
            Inner::Remote(remote) => remote.read(|s| s.replica().has_changed_since_snapshot()),
        }
    }

    /// Remove old history, so that the file gets smaller, and what was removed from the document is really gone. The
    /// document as it is now stays the same. Returns `None` if there is nothing to remove.
    ///
    /// It can't be undone, not even with `undo`, so ask the user first. Nothing is stored before the next `save`,
    /// which replaces the file. Not possible for a document on a server, which has to do this itself.
    pub fn compact(&self, keep: Keep) -> Result<Option<Removed>, Error> {
        let Inner::Local(state) = &self.inner else {
            return Err(Error::OnlyServer);
        };
        let mut state = lock(state);
        let old = &state.document;
        let revision = match keep {
            Keep::Since(time) => old.journal.revision_at(time),
            Keep::After(revision) => revision,
            Keep::Nothing => old.revision(),
        };
        let Some(new) = old.compact(revision)? else {
            return Ok(None);
        };
        let count = |document: &Document, from| {
            let entries = log(document, document.revision(), usize::MAX).into_iter();
            entries
                .filter(|e| e.range.as_ref().is_some_and(|r| r.start >= from))
                .count()
        };
        let kept = count(&new, new.journal.beginning());
        let removed = Removed {
            removed: count(old, old.journal.beginning()) - kept,
            kept,
            old_size: old.journal.file_length(),
            new_size: new.journal.file_length(),
        };
        state.document = Arc::new(new);
        state.changed();
        Ok(Some(removed))
    }

    pub fn can_undo(&self) -> bool {
        if !self.can_edit() {
            return false;
        }
        match &self.inner {
            Inner::Local(state) => lock(state).document.can_undo(),
            Inner::Remote(remote) => remote.read(|s| s.replica().can_undo()),
        }
    }

    pub fn can_redo(&self) -> bool {
        if !self.can_edit() {
            return false;
        }
        match &self.inner {
            Inner::Local(state) => lock(state).document.can_redo(),
            Inner::Remote(remote) => remote.read(|s| s.replica().can_redo()),
        }
    }

    /// Undo the last transaction. On a server, that is the last one that was made with this program.
    pub fn undo(&self) {
        if self.can_undo() {
            match &self.inner {
                Inner::Local(state) => {
                    let mut state = lock(state);
                    state.change(Document::undo);
                    state.changed();
                }
                Inner::Remote(remote) => {
                    let _ = remote.edit(|client, id| client.undo(id));
                    remote.subscribe(|s| s.send(&Event::Changed));
                }
            }
        }
    }

    pub fn redo(&self) {
        if self.can_redo() {
            match &self.inner {
                Inner::Local(state) => {
                    let mut state = lock(state);
                    state.change(Document::redo);
                    state.changed();
                }
                Inner::Remote(remote) => {
                    let _ = remote.edit(|client, id| client.redo(id));
                    remote.subscribe(|s| s.send(&Event::Changed));
                }
            }
        }
    }

    /// The last operations, at most `limit` of those that are done, and as many that are undone
    pub fn history(&self, limit: usize) -> History {
        match &self.inner {
            Inner::Local(state) => {
                let document = &lock(state).document;
                History {
                    done: last(document.journal.operations(), limit),
                    undone: document.undone().take(limit).cloned().collect(),
                }
            }
            Inner::Remote(remote) => remote.read(|state| {
                let replica = state.replica();
                let mut done = last(replica.confirmed().journal.operations(), limit);
                done.extend(replica.drafts().flat_map(|d| d.operations.iter().cloned()));
                History {
                    done: last(&done, limit),
                    undone: vec![],
                }
            }),
        }
    }

    /// The last transactions, at most `limit`, without those that were undone. The last one is the newest.
    pub fn log(&self, limit: usize) -> Vec<LogEntry> {
        match &self.inner {
            Inner::Local(state) => {
                let document = &lock(state).document;
                log(document, document.revision(), limit)
            }
            Inner::Remote(remote) => remote.read(|state| {
                let replica = state.replica();
                let mut entries = log(replica.confirmed(), replica.revision(), limit);
                entries.extend(replica.drafts().map(LogEntry::of_draft));
                entries.split_off(entries.len().saturating_sub(limit))
            }),
        }
    }

    /// All snapshots. The last one is the newest.
    pub fn snapshots(&self) -> Vec<LogEntry> {
        match &self.inner {
            Inner::Local(state) => snapshots(&lock(state).document),
            Inner::Remote(remote) => remote.read(|state| {
                let replica = state.replica();
                let mut entries = snapshots(replica.confirmed());
                let drafts = replica.drafts().filter(|draft| draft.is_snapshot);
                entries.extend(drafts.map(LogEntry::of_draft));
                entries
            }),
        }
    }

    /// All earlier states of the document. On a server, that is without the changes that it has not confirmed.
    /// This is a copy, and like a `View`, it should not be kept while the document is edited.
    pub fn timeline(&self) -> Timeline {
        Timeline::new(match &self.inner {
            Inner::Local(state) => lock(state).document.clone(),
            Inner::Remote(remote) => Arc::new(remote.read(|s| s.replica().confirmed().clone())),
        })
    }

    pub fn location(&self) -> Location {
        match &self.inner {
            Inner::Local(state) => {
                let state = lock(state);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(reader) = &state.reader {
                    return Location::File(reader.path.clone());
                }
                match &state.file {
                    Some(file) => Location::File(file.path.clone()),
                    None => Location::Memory,
                }
            }
            Inner::Remote(remote) => remote.read(|state| Location::Server {
                url: state.url().to_string(),
                status: state.status(),
                pending: state.replica().drafts().len(),
            }),
        }
    }

    /// What this person may do with the document on the server (SP27). `None` for files, and as long as the server has not told,
    /// which older ones never do. `Event::Right` tells when it changes. With `Right::None`, this person may not even read it any
    /// more. Then there is nothing new from the server, and `location` has the reason. When it is opened the next time, it isn't
    /// there for them.
    ///
    /// **An application that promises that something is private has to check that this is there,** because a server that
    /// doesn't know rights shows everything to everybody.
    pub fn right(&self) -> Option<Right> {
        match &self.inner {
            Inner::Local(_) => None,
            Inner::Remote(remote) => remote.read(|state| state.client.right(state.id)),
        }
    }

    /// Whether this person may change the document. Otherwise `transact` fails, and an application shouldn't let anybody start
    /// typing.
    pub fn can_edit(&self) -> bool {
        self.right().is_none_or(|right| right >= Right::Write)
    }

    fn check_right(&self) -> Result<(), Error> {
        match self.can_edit() {
            true => Ok(()),
            false => Err(Error::NoRight(
                "you may only read this document".to_string(),
            )),
        }
    }

    /// Whether somebody has put the document into the trash of the server. It still works, but can be removed for good at
    /// any time. So an application should say that, offer `restore`, and not let anybody start editing.
    pub fn is_in_trash(&self) -> bool {
        match &self.inner {
            Inner::Local(_) => false,
            Inner::Remote(remote) => is_in_trash(&remote.url().path),
        }
    }

    /// Whether the document was on the server, but isn't any more. This is the last copy, with the changes that have not been
    /// sent. The user can put it back with `restore`, save it with `save_as`, or give it up with `discard`.
    pub fn is_gone(&self) -> bool {
        match &self.inner {
            Inner::Local(_) => false,
            Inner::Remote(remote) => remote.read(|state| state.is_gone()),
        }
    }

    /// Put a document back that is in the trash, or gone, with its whole history. Without an address, that is where it was
    /// before. Fails if there is something else. Waits for the answer.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn restore(&self, url: Option<&str>) -> Result<(), Error> {
        let Inner::Remote(remote) = &self.inner else {
            return Ok(());
        };
        let to = url.map(parse_url).transpose()?;
        remote::block_on(remote::restore(remote, self.repo.access(), to))
    }

    /// `restore` for browsers, where nothing can wait
    #[cfg(target_arch = "wasm32")]
    pub async fn restore_async(&self, url: Option<&str>) -> Result<(), Error> {
        let Inner::Remote(remote) = &self.inner else {
            return Ok(());
        };
        let to = url.map(parse_url).transpose()?;
        remote::restore(remote, self.repo.access(), to).await
    }

    /// Give up a document that is gone, with the changes that have not been sent. Nothing is left of it on this computer.
    /// Does nothing if it isn't gone.
    pub fn discard(&self) {
        if let Inner::Remote(remote) = &self.inner
            && self.is_gone()
        {
            remote.discard();
        }
    }

    /// Something that the user should know about the file
    pub fn notice(&self) -> Option<Notice> {
        match &self.inner {
            Inner::Local(state) => lock(state).notice.clone(),
            Inner::Remote(remote) => remote.read(|state| state.notice.clone()),
        }
    }

    /// Whether there are changes that are not saved, or not on the server yet
    pub fn has_unsaved_changes(&self) -> bool {
        match &self.inner {
            Inner::Local(state) => lock(state).is_changed,
            Inner::Remote(remote) => remote.read(|state| state.replica().drafts().len() > 0),
        }
    }

    /// Whether `save` knows where to save. Otherwise use `save_as`. A document on a server doesn't need it.
    pub fn can_save(&self) -> bool {
        match &self.inner {
            Inner::Local(state) => lock(state).file.as_ref().is_some_and(OpenFile::can_write),
            Inner::Remote(_) => false,
        }
    }

    /// The contents of a file with this document. For a document on a server, that is a copy with its own id.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        match &self.inner {
            Inner::Local(state) => encode(&lock(state).document),
            Inner::Remote(remote) => encode(&copy(remote)?),
        }
    }

    /// Save to the file that the document is from. If this fails, the file is as it was.
    pub fn save(&self) -> Result<(), Error> {
        match &self.inner {
            Inner::Local(state) => {
                let mut state = lock(state);
                let bytes = state.encode_to_save()?;
                state.file.as_mut().ok_or(Error::NeedsPath)?.save(&bytes)?;
                state.saved();
                Ok(())
            }
            Inner::Remote(_) => Err(Error::NeedsPath),
        }
    }

    /// Save to another file, which replaces what was there, and continue with that one. This also works for
    /// the same file, whatever is in it now. A document from a server stays there, and the file is a copy.
    pub fn save_as(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = canonical(path.as_ref())?;
        let mut shared = lock(&self.repo.shared);
        let other = shared.files.get(&path).and_then(Weak::upgrade);
        let this = match &self.inner {
            Inner::Local(state) => {
                if other.is_some_and(|other| !Arc::ptr_eq(&other, state)) {
                    return Err(Error::InUse);
                }
                state
            }
            Inner::Remote(remote) => {
                if other.is_some() {
                    return Err(Error::InUse);
                }
                OpenFile::create(path, &encode(&copy(remote)?)?)?;
                return Ok(());
            }
        };
        let mut state = lock(this);
        let bytes = state.encode_to_save()?;
        match &mut state.file {
            Some(file) if file.path == path && file.can_write() => file.overwrite(&bytes)?,
            _ => {
                state.file = Some(OpenFile::create(path.clone(), &bytes)?);
                let files = &mut shared.files;
                files.retain(|_, s| s.strong_count() > 0 && s.as_ptr() != Arc::as_ptr(this));
                files.insert(path, Arc::downgrade(this));
            }
        }
        state.saved();
        Ok(())
    }

    /// Put a copy of the document on a server, at an address where there is none. Waits until it is there. This
    /// handle stays with the old document; use `Repo::open` for the new one.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn upload(&self, url: &str) -> Result<(), Error> {
        let document = self.document_to_upload()?;
        remote::block_on(remote::upload(
            parse_url(url)?,
            self.repo.access(),
            document,
        ))
    }

    /// Put a copy of the document on a server. This is `upload` for browsers, where nothing can wait.
    #[cfg(target_arch = "wasm32")]
    pub async fn upload_async(&self, url: &str) -> Result<(), Error> {
        let document = self.document_to_upload()?;
        remote::upload(parse_url(url)?, self.repo.access(), document).await
    }

    fn document_to_upload(&self) -> Result<Document, Error> {
        match &self.inner {
            Inner::Local(state) => {
                let mut state = lock(state);
                if state.document.id().is_none() {
                    // So that the upload can be repeated if the answer gets lost
                    state.change(Document::get_or_assign_id)?;
                    state.changed();
                }
                // Without what has been undone
                Ok(Document::read(&mut encode(&state.document)?.as_slice())?)
            }
            Inner::Remote(remote) => copy(remote),
        }
    }

    /// Wait until a document on a server has been received, and the server has confirmed all changes. Fails if
    /// there is no connection. Not needed in applications with a user interface, and not possible in browsers.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, limit: Duration) -> Result<(), Error> {
        match &self.inner {
            Inner::Local(_) => Ok(()),
            Inner::Remote(remote) => remote.wait(limit),
        }
    }

    /// The number of changes that were sent to the server without an answer, and of which nobody can tell whether it has
    /// them, because it has removed the history since then. They are shown as if it didn't. Nothing is sent before the
    /// user has decided: `send_again` or `discard_unclear`. There is an `Event::Unclear` when this happens.
    ///
    /// Only possible if the connection was lost, and nobody changed the document for a long time after that.
    pub fn unclear(&self) -> usize {
        match &self.inner {
            Inner::Local(_) => 0,
            Inner::Remote(remote) => remote.read(|state| state.replica().unclear()),
        }
    }

    /// Send the changes again that are unclear. If the server has them, they are in the document twice.
    pub fn send_again(&self) {
        if let Inner::Remote(remote) = &self.inner {
            let _ = remote.edit(|client, id| client.send_again(id));
        }
    }

    /// Give up the changes that are unclear. If the server doesn't have them, they are lost.
    pub fn discard_unclear(&self) {
        if let Inner::Remote(remote) = &self.inner {
            let _ = remote.edit(|client, id| client.discard_unclear(id));
        }
    }

    /// Try at once to connect to the server, or to open the document again.
    /// This uses the token from when it was opened. After `Repo::set_token`, use `Repo::open`.
    pub fn retry(&self) {
        if let Inner::Remote(remote) = &self.inner {
            remote.retry();
        }
    }

    /// Tell others who have the same document of a server open about this user: a name, and the nodes that are
    /// selected. They see it until the document is closed, and this is never stored. Call it whenever the
    /// selection changes.
    pub fn set_presence(&self, name: &str, nodes: &[NodeId]) {
        if let Inner::Remote(remote) = &self.inner {
            remote.set_presence(Presence {
                name: name.to_string(),
                nodes: nodes.to_vec(),
                // From `set_selection`
                selection: None,
            });
        }
    }

    /// What the user has selected in a text, or where the cursor is. It stays on the same characters while anybody changes
    /// the text, is behind what is typed here, and undo moves it to what was undone. In an edit, use
    /// `Transaction::selection`: others can change something at any time.
    pub fn selection(&self) -> Option<Selection> {
        match &self.inner {
            Inner::Local(state) => {
                let state = lock(state);
                state.selection?.within(&state.document.nodes)
            }
            Inner::Remote(remote) => remote.read(|state| {
                let replica = state.replica();
                replica.selection()?.within(replica.nodes())
            }),
        }
    }

    /// Others see it if they have called `set_presence`, and this handle as well
    pub fn set_selection(&self, selection: Option<Selection>) {
        match &self.inner {
            Inner::Local(state) => lock(state).selection = selection,
            Inner::Remote(remote) => remote.set_selection(selection),
        }
    }

    /// The names that belong to the user on the server, if somebody has logged in. Others see the first one, and it is the
    /// author of what the user does now. The others are from before. It can be another one than at the provider, because a name
    /// belongs to the first person who came with it. Empty for a document that is not on a server, and before the
    /// first connection.
    pub fn names(&self) -> Vec<String> {
        match &self.inner {
            Inner::Local(_) => vec![],
            Inner::Remote(remote) => remote.read(|state| state.names()),
        }
    }

    /// The others who have the document open and called `set_presence`. Empty if this handle never did, without a
    /// connection, and for a document that is not on a server. There is an `Event::People` when it changes.
    pub fn people(&self) -> Vec<Presence> {
        match &self.inner {
            Inner::Local(_) => vec![],
            Inner::Remote(remote) => remote.read(|state| state.people()),
        }
    }

    fn subscribers<R>(&self, f: impl FnOnce(&mut Subscribers) -> R) -> R {
        match &self.inner {
            Inner::Local(state) => f(&mut lock(state).subscribers),
            Inner::Remote(remote) => {
                let mut result = None;
                remote.subscribe(|s| result = Some(f(s)));
                result.expect("the function has been called")
            }
        }
    }

    /// Get an event for everything that happens to the document from now on
    pub fn subscribe(&self) -> Receiver<Event> {
        self.subscribers(Subscribers::subscribe)
    }

    /// Call a function after every event, possibly on another thread. It must be short and not use any handle.
    /// This is meant for waking up a user interface, which then looks at the events from `subscribe`.
    pub fn on_event(&self, callback: impl FnMut() + Send + 'static) {
        self.subscribers(|s| s.add_callback(Box::new(callback)));
    }
}

/// A separate document with the same contents
fn copy(remote: &Remote) -> Result<Document, Error> {
    let mut document = remote.read(|state| state.replica().to_document());
    if document.num_operations() == 0 {
        return Err(Error::NotReceived);
    }
    document.assign_new_id()?;
    Ok(document)
}
