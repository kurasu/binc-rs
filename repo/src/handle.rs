use crate::file::{OpenFile, canonical};
#[cfg(not(target_arch = "wasm32"))]
use crate::old_server::OldServer;
use crate::{Error, Notice, View};
use binc::document::Document;
use binc::operation::TransactionInfo;
use binc::transaction::Transaction;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

/// Gives access to documents. A program usually has one.
#[derive(Clone, Default)]
pub struct Repo {
    /// The documents in files that are open now, by canonical path
    files: Arc<Mutex<HashMap<PathBuf, Weak<Mutex<State>>>>>,
}

/// A document that is open. Copies of a handle are for the same document.
///
/// All methods return at once, except those that use a file or a server. Don't call any inside of
/// [`DocHandle::transact`]: use the transaction there.
#[derive(Clone)]
pub struct DocHandle {
    repo: Repo,
    state: Arc<Mutex<State>>,
}

struct State {
    document: Arc<Document>,
    place: Place,
    notice: Option<Notice>,
    is_changed: bool,
    subscribers: Vec<Sender<Event>>,
}

enum Place {
    Memory,
    File(OpenFile),
    #[cfg(not(target_arch = "wasm32"))]
    OldServer(Box<OldServer>),
}

/// Where a document is stored
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// Nowhere yet
    Memory,
    File(PathBuf),
    /// The address, and why the last exchange of changes failed, if it did
    Server {
        address: String,
        problem: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The document has changed, through any handle or by others
    Changed,
    Saved,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // After a panic in the function of a transaction, the document is as it was before. See `State::change`.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Repo {
    pub fn new() -> Repo {
        Repo::default()
    }

    fn handle(&self, document: Document, place: Place, notice: Option<Notice>) -> DocHandle {
        let state = State {
            document: Arc::new(document),
            place,
            notice,
            is_changed: false,
            subscribers: vec![],
        };
        DocHandle {
            repo: self.clone(),
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// Make an empty document, which is not saved anywhere yet
    pub fn create(&self) -> DocHandle {
        self.handle(Document::default(), Place::Memory, None)
    }

    /// Open a file. If it is already open, this is another handle for the same document. Look at
    /// `DocHandle::notice` afterwards, because a damaged file is opened as far as possible.
    pub fn open(&self, path: impl AsRef<Path>) -> Result<DocHandle, Error> {
        let path = path.as_ref();
        let is_url = |p: &str| p.starts_with("binc://") || p.starts_with("bincs://");
        if path.to_str().is_some_and(is_url) {
            return Err(Error::ServerNotSupported);
        }
        let path = canonical(path)?;
        let mut files = lock(&self.files);
        if let Some(state) = files.get(&path).and_then(Weak::upgrade) {
            let repo = self.clone();
            return Ok(DocHandle { repo, state });
        }
        let (file, document, notice) = OpenFile::open(path.clone())?;
        let handle = self.handle(document, Place::File(file), notice);
        files.retain(|_, state| state.strong_count() > 0);
        files.insert(path, Arc::downgrade(&handle.state));
        Ok(handle)
    }

    /// Open a document on a server with the old protocol, by an address of the form `host:port/path`. The
    /// application has to call `DocHandle::poll` regularly.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_old_server(&self, address: &str) -> Result<DocHandle, Error> {
        let (server, document) = OldServer::open(address)?;
        Ok(self.handle(document, Place::OldServer(Box::new(server)), None))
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
        let result = change(guard.0);
        guard.1 = true;
        result
    }

    fn changed(&mut self) {
        self.is_changed = true;
        self.send(Event::Changed);
    }

    fn saved(&mut self) {
        self.is_changed = false;
        self.notice = None;
        self.send(Event::Saved);
    }

    fn send(&mut self, event: Event) {
        self.subscribers.retain(|s| s.send(event).is_ok());
    }

    fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![];
        self.document.write(&mut bytes)?;
        Ok(bytes)
    }
}

impl DocHandle {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// The document as it is now
    pub fn view(&self) -> View {
        let document = self.state().document.clone();
        View { document }
    }

    /// Make some edits as one transaction. If the function returns an error, nothing is changed.
    pub fn transact<R>(
        &self,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, Error> {
        self.transact_with(TransactionInfo::default(), edit)
    }

    /// Like `transact`, and stores who made the change, when, and why. Without any edits, this labels the
    /// current state.
    pub fn transact_with<R>(
        &self,
        info: TransactionInfo,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, Error> {
        let mut state = self.state();
        let mut is_empty = info == TransactionInfo::default();
        let result = state.change(|document| {
            document.transact_with(info, |tx| {
                let result = edit(tx)?;
                is_empty &= tx.is_empty();
                Ok(result)
            })
        })?;
        if !is_empty {
            state.changed();
        }
        Ok(result)
    }

    pub fn can_undo(&self) -> bool {
        self.state().document.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.state().document.can_redo()
    }

    pub fn undo(&self) {
        let mut state = self.state();
        if state.document.can_undo() {
            state.change(Document::undo);
            state.changed();
        }
    }

    pub fn redo(&self) {
        let mut state = self.state();
        if state.document.can_redo() {
            state.change(Document::redo);
            state.changed();
        }
    }

    pub fn location(&self) -> Location {
        match &self.state().place {
            Place::Memory => Location::Memory,
            Place::File(file) => Location::File(file.path.clone()),
            #[cfg(not(target_arch = "wasm32"))]
            Place::OldServer(server) => Location::Server {
                address: server.address.clone(),
                problem: server.problem.clone(),
            },
        }
    }

    /// Something that the user should know about the file
    pub fn notice(&self) -> Option<Notice> {
        self.state().notice.clone()
    }

    /// Whether there are changes that are not saved, or not on the server yet
    pub fn has_unsaved_changes(&self) -> bool {
        let state = self.state();
        match &state.place {
            #[cfg(not(target_arch = "wasm32"))]
            Place::OldServer(server) => server.has_unsent(&state.document),
            _ => state.is_changed,
        }
    }

    /// Whether `save` knows where to save. Otherwise use `save_as`.
    pub fn can_save(&self) -> bool {
        matches!(&self.state().place, Place::File(file) if file.can_write())
    }

    /// Save to the file that the document is from. If this fails, the file is as it was.
    pub fn save(&self) -> Result<(), Error> {
        let mut state = self.state();
        let bytes = state.encode()?;
        let Place::File(file) = &mut state.place else {
            return Err(Error::NeedsPath);
        };
        file.save(&bytes)?;
        state.saved();
        Ok(())
    }

    /// Save to another file, which replaces what was there, and continue with that one. This also works for
    /// the same file, whatever is in it now. A document from a server stays there, and the file is a copy.
    pub fn save_as(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = canonical(path.as_ref())?;
        let mut files = lock(&self.repo.files);
        let other = files.get(&path).and_then(Weak::upgrade);
        if other.is_some_and(|other| !Arc::ptr_eq(&other, &self.state)) {
            return Err(Error::InUse);
        }
        let mut state = self.state();
        let bytes = state.encode()?;
        match &mut state.place {
            Place::File(file) if file.path == path && file.can_write() => file.overwrite(&bytes)?,
            Place::Memory | Place::File(_) => {
                state.place = Place::File(OpenFile::create(path.clone(), &bytes)?);
                files.retain(|_, s| s.strong_count() > 0 && s.as_ptr() != Arc::as_ptr(&self.state));
                files.insert(path, Arc::downgrade(&self.state));
            }
            #[cfg(not(target_arch = "wasm32"))]
            Place::OldServer(_) => {
                OpenFile::create(path, &bytes)?;
                return Ok(());
            }
        }
        state.saved();
        Ok(())
    }

    /// Get an event for everything that happens to the document from now on
    pub fn subscribe(&self) -> Receiver<Event> {
        let (sender, receiver) = channel();
        self.state().subscribers.push(sender);
        receiver
    }

    /// Exchange changes with a server of the old protocol, if it is time. Returns when to call this again, or
    /// `None` if that is not needed.
    pub fn poll(&self) -> Option<Duration> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut state = self.state();
            let State {
                place: Place::OldServer(server),
                document,
                ..
            } = &mut *state
            else {
                return None;
            };
            if server.time_left().is_none() && server.sync(Arc::make_mut(document)) {
                state.send(Event::Changed);
            }
            match &state.place {
                Place::OldServer(server) => server.time_left().or(Some(Duration::ZERO)),
                _ => None,
            }
        }
        #[cfg(target_arch = "wasm32")]
        None
    }
}
