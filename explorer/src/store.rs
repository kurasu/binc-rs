//! The document of a window, and what is shown of it. Nothing here draws.

use crate::places::Place;
use crate::reasons::{in_words, of_error};
use crate::services::{Services, now};
use binc::document::Document;
use binc::node_id::NodeId;
use binc::operation::TransactionInfo;
use binc::source::{Reference, Source};
use binc::transaction::Transaction;
use binc_repo::{
    DocHandle, Error, Event, Location, LogEntry, LoginInfo, Presence, ServerStatus, View,
};
use binc_repo::{DocumentUrl, SourceHandle};
use binc_view::past::Past;
use binc_view::search::{Query, find};
use binc_view::tree::{Row, ancestors, visible_rows};
use binc_view::xml::add_xml;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui::{AppContext, Context, EventEmitter, Task};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use uuid::Uuid;

pub const ROOT: NodeId = NodeId::ROOT_NODE;

/// Older transactions are only shown together with an earlier state
const MOST_LOGGED: usize = 5000;

/// Searching in more nodes than this happens in the background, although an edit at the same time then copies them
const SEARCHED_AT_ONCE: usize = 20_000;
/// Undo takes 3 ms for as many nodes
const STEPPED_AT_ONCE: usize = 10_000;

pub struct Store {
    pub services: Services,
    doc: Option<DocHandle>,
    /// The document as it is now
    view: View,
    known: Known,
    /// The place that is being opened or saved, and the task that does it
    busy: Option<(String, Task<()>)>,
    /// What could not be opened, and why
    pub failed: Option<(Place, String)>,
    /// What the user should know. They stay until somebody closes them.
    pub messages: Vec<String>,
    events: Option<Receiver<Event>>,

    selected: NodeId,
    /// The nodes above the selected one, the nearest first. If it disappears, one of them takes its place.
    above: Vec<NodeId>,
    expanded: HashSet<NodeId>,
    rows: Vec<Row>,

    past: Option<Earlier>,
    pub search: Search,
    sources: Vec<LinkedSource>,
    login: Option<LoginAttempt>,
    /// The address for a document that is uploaded after the login
    waiting_upload: Option<String>,
    /// While another thread does undo or redo: what was asked for since then, where true is redo
    waiting_steps: Option<Vec<bool>>,
    /// Go to this node once the document has been received
    wanted: Option<NodeId>,
}

pub const ONLY_FOR_READING: &str = "You may only read this document.";

/// What is asked for in every frame. Another thread can use the document for a while, such as to save it, and the window
/// must not wait for that.
struct Known {
    location: Location,
    has_unsaved_changes: bool,
    can_save: bool,
    can_undo: bool,
    can_redo: bool,
    unclear: usize,
    people: Vec<Presence>,
    /// This person may only read it (SP27)
    is_only_for_reading: bool,
    /// Another thread changes the document, so it can't be edited now
    is_locked: bool,
}

impl Default for Known {
    fn default() -> Known {
        Known {
            location: Location::Memory,
            has_unsaved_changes: false,
            can_save: false,
            can_undo: false,
            can_redo: false,
            unclear: 0,
            people: vec![],
            is_only_for_reading: false,
            is_locked: false,
        }
    }
}

/// An earlier state, which is shown instead of the document
pub struct Earlier {
    /// Another thread has it while it looks for a state
    pub past: Option<Past>,
    view: View,
    /// What was asked for while the other thread was busy
    next: Option<(usize, bool)>,
    _task: Option<Task<()>>,
}

#[derive(Default)]
pub struct Search {
    pub text: String,
    pub found: Vec<NodeId>,
    task: Option<Task<()>>,
}

/// Another document to which references lead (SP17)
pub struct LinkedSource {
    pub id: usize,
    pub source: Source,
    /// The path or address, for the question whether it may be opened
    pub place: String,
    handle: Option<SourceHandle>,
    pub state: SourceState,
}

#[derive(Clone)]
pub enum SourceState {
    Open(View),
    Opening,
    /// Whoever has it can see that it is opened, so the user has to allow it
    Elsewhere {
        was_refused: bool,
    },
    LoginNeeded(Box<LoginInfo>),
    Failed(String),
}

/// A page for logging in is open in the browser
pub struct LoginAttempt {
    pub server: String,
    /// The address of the page, once it is known
    pub page: Option<String>,
    is_cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for LoginAttempt {
    fn drop(&mut self) {
        self.is_cancelled.store(true, Ordering::Relaxed);
    }
}

pub enum StoreEvent {
    /// There is another document in this window
    Opened,
    /// Something on a server was moved or deleted, or a document has another address
    Moved,
    /// Another node is selected. What was typed for the one before has to be stored first.
    Selected,
}

impl EventEmitter<StoreEvent> for Store {}

/// The state of a document on a server
pub struct Status {
    pub text: String,
    /// What the system says, for those who can use it
    pub detail: Option<String>,
    pub server: ServerStatus,
}

/// Run something in the user interface when there is news in another thread
pub fn on_news<T: 'static>(
    cx: &mut Context<T>,
    react: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> impl FnMut() + Send + 'static {
    let (sender, mut receiver) = mpsc::unbounded();
    cx.spawn(async move |this, cx| {
        while receiver.next().await.is_some() {
            // Several at once are one change for the user
            while receiver.try_recv().is_ok() {}
            if this.update(cx, |this, cx| react(this, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
    move || {
        let _ = sender.unbounded_send(());
    }
}

impl Earlier {
    pub fn view(&self) -> &View {
        &self.view
    }
}

impl Store {
    pub fn new(services: Services) -> Store {
        Store {
            services,
            doc: None,
            view: View::default(),
            known: Known::default(),
            busy: None,
            failed: None,
            messages: vec![],
            events: None,
            selected: ROOT,
            above: vec![],
            expanded: HashSet::from([ROOT]),
            rows: vec![],
            past: None,
            search: Search::default(),
            sources: vec![],
            login: None,
            waiting_upload: None,
            waiting_steps: None,
            wanted: None,
        }
    }

    pub fn doc(&self) -> Option<&DocHandle> {
        self.doc.as_ref()
    }

    /// What is shown: the document, or an earlier state of it
    pub fn shown(&self) -> &View {
        self.past.as_ref().map_or(&self.view, |p| &p.view)
    }

    fn learn(&mut self) {
        self.known = self.doc.as_ref().map_or(Known::default(), |doc| Known {
            location: doc.location(),
            has_unsaved_changes: doc.has_unsaved_changes(),
            can_save: doc.can_save(),
            can_undo: doc.can_undo(),
            can_redo: doc.can_redo(),
            unclear: doc.unclear(),
            people: doc.people(),
            is_only_for_reading: !doc.can_edit(),
            is_locked: false,
        });
    }

    pub fn location(&self) -> &Location {
        &self.known.location
    }

    pub fn place(&self) -> Option<Place> {
        match self.location() {
            Location::Memory => None,
            Location::File(path) => Some(Place::Local(path.clone())),
            Location::Server { url, .. } => Some(Place::Server(url.clone())),
        }
    }

    /// The address if the document is on a server
    pub fn server(&self) -> Option<String> {
        match self.location() {
            Location::Server { url, .. } => Some(url.clone()),
            _ => None,
        }
    }

    pub fn title(&self) -> String {
        match (&self.doc, self.place()) {
            (None, _) => "Binc Explorer".to_string(),
            (Some(_), None) => "New document".to_string(),
            (Some(_), Some(place)) => place.name(),
        }
    }

    pub fn has_unsaved_changes(&self) -> bool {
        !matches!(self.known.location, Location::Server { .. }) && self.known.has_unsaved_changes
    }

    /// Whether closing the window would lose something that somebody has made
    pub fn would_lose_changes(&self) -> bool {
        // A new document that nobody has touched isn't worth a question
        let is_touched = self.known.location != Location::Memory || self.known.can_undo;
        self.has_unsaved_changes() && is_touched
    }

    /// Whether another document can take the place of this one
    pub fn is_unused(&self) -> bool {
        self.busy.is_none()
            && (self.doc.is_none() || self.place().is_none() && !self.would_lose_changes())
    }

    /// What is going on in the background
    pub fn busy(&self) -> Option<&str> {
        self.busy.as_ref().map(|(text, _)| text.as_str())
    }

    pub fn is_editable(&self) -> bool {
        self.refusal().is_none()
    }

    pub fn is_only_for_reading(&self) -> bool {
        self.known.is_only_for_reading
    }

    /// Why nothing can be changed now
    pub fn refusal(&self) -> Option<&'static str> {
        match self.location() {
            _ if self.doc.is_none() => Some("No document is open."),
            _ if self.known.is_locked => Some("The document is changing. Wait a moment."),
            _ if self.past.is_some() => Some("This is an earlier state, which can't be changed."),
            Location::Server { status, .. }
                if *status != ServerStatus::Live && is_blank(&self.view) =>
            {
                Some("The document has not been received yet.")
            }
            _ if self.known.is_only_for_reading => Some(ONLY_FOR_READING),
            _ if !self.view.can_edit() => Some(
                "The document has changes that this version doesn't know, so it can only be read.",
            ),
            _ => None,
        }
    }

    pub fn tell(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.messages.last() != Some(&text) {
            self.messages.push(text);
        }
        cx.notify();
    }

    // Opening and saving

    /// A new document in this window
    pub fn create(&mut self, cx: &mut Context<Self>) {
        let doc = self.services.repo.create();
        // With the id, other documents can refer to the nodes in it
        let id = Uuid::new_v4();
        let result = doc.transact(|tx| tx.set_attribute(ROOT, Document::ID_ATTRIBUTE, id));
        // Undo would take the id away, so this is where the document begins
        let doc = result
            .and_then(|()| doc.to_bytes())
            .and_then(|bytes| self.services.repo.open_bytes(&bytes));
        match doc {
            Ok(doc) => self.set_document(doc, cx),
            Err(e) => self.tell(e.to_string(), cx),
        }
    }

    /// Reading a large file takes a while, so this happens in the background
    pub fn open(&mut self, place: Place, node: Option<NodeId>, cx: &mut Context<Self>) {
        let (repo, recent) = (self.services.repo.clone(), self.services.recent.clone());
        let opened = place.clone();
        let opening = cx.background_spawn(async move {
            let doc = repo.open(opened.to_string())?;
            // It is only a convenience, so nobody has to know if it doesn't work
            if !opened.is_deleted() {
                let _ = recent.add(&opened);
            }
            Ok(doc)
        });
        self.failed = None;
        let text = format!("Opening {}…", place.name());
        let task = cx.spawn(async move |this, cx| {
            let result: Result<DocHandle, Error> = opening.await;
            let _ = this.update(cx, |store, cx| {
                store.busy = None;
                match result {
                    Ok(doc) => {
                        store.set_document(doc, cx);
                        store.follow(Some(place), cx);
                        store.go_to_wanted(node, cx);
                    }
                    Err(e) => {
                        let reason = of_error(&place.to_string(), &e);
                        store.failed = Some((place, reason));
                    }
                }
                cx.notify();
            });
        });
        self.busy = Some((text, task));
        cx.notify();
    }

    pub fn set_document(&mut self, doc: DocHandle, cx: &mut Context<Self>) {
        let old = std::mem::replace(self, Store::new(self.services.clone()));
        self.messages = old.messages;
        self.search.text = old.search.text;
        self.events = Some(doc.subscribe());
        doc.on_event(on_news(cx, Store::on_events));
        if let Some(notice) = doc.notice() {
            self.messages.push(notice.to_string());
        }
        self.doc = Some(doc);
        self.refresh(cx);
        self.tell_others();
        cx.emit(StoreEvent::Opened);
        cx.notify();
    }

    /// Show no document any more
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        let messages = std::mem::take(&mut self.messages);
        *self = Store::new(self.services.clone());
        self.messages = messages;
        cx.emit(StoreEvent::Opened);
        cx.notify();
    }

    fn go_to_wanted(&mut self, node: Option<NodeId>, cx: &mut Context<Self>) {
        self.wanted = node.or(self.wanted);
        if let Some(id) = self.wanted.filter(|id| self.view.nodes().exists(*id)) {
            self.wanted = None;
            self.select(id, cx);
        }
    }

    /// Returns false if the document needs a new file first
    pub fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(doc) = self.doc.clone() else {
            return true;
        };
        if self.server().is_some() {
            self.tell("The server saves every change at once.", cx);
            return true;
        }
        if !self.known.can_save {
            return false;
        }
        self.save_with(cx, move || doc.save());
        true
    }

    pub fn save_as(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc.clone() {
            let recent = self.services.recent.clone();
            self.save_with(cx, move || {
                doc.save_as(&path)?;
                let _ = recent.add(&Place::Local(path));
                Ok(())
            });
        }
    }

    /// Mark the version if something has changed, and write it. The view is dropped first, or the document would be
    /// copied.
    fn save_with(
        &mut self,
        cx: &mut Context<Self>,
        save: impl FnOnce() -> Result<(), Error> + Send + 'static,
    ) {
        if let Some(doc) = self.doc.clone().filter(|_| self.is_editable())
            && doc.has_changed_since_snapshot()
        {
            self.view = View::default();
            let info = self.info("");
            if let Err(e) = doc.add_snapshot(info) {
                self.tell(e.to_string(), cx);
            }
            self.refresh(cx);
        }
        let saving = cx.background_spawn(async move { save() });
        let task = cx.spawn(async move |this, cx| {
            let result = saving.await;
            let _ = this.update(cx, |store, cx| {
                store.busy = None;
                store.learn();
                if let Err(e) = result {
                    store.tell(format!("The document can't be saved: {e}"), cx);
                }
                cx.notify();
            });
        });
        self.busy = Some(("Saving…".to_string(), task));
        cx.notify();
    }

    /// Put a copy on a server, and use that one from now on
    pub fn upload(&mut self, url: String, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let address = url.clone();
        let uploading = cx.background_spawn(async move { doc.upload(&address) });
        let place = Place::Server(url);
        let task = cx.spawn(async move |this, cx| {
            let result = uploading.await;
            let _ = this.update(cx, |store, cx| {
                store.busy = None;
                match result {
                    Ok(()) => store.open(place, None, cx),
                    Err(Error::LoginNeeded(info)) => {
                        let url = place.to_string();
                        store.waiting_upload = Some(url.clone());
                        store.log_in(url, *info, cx);
                    }
                    Err(e) => {
                        let reason = of_error(&place.to_string(), &e);
                        store.tell(format!("The document can't be uploaded: {reason}"), cx);
                    }
                }
                cx.notify();
            });
        });
        self.busy = Some(("Uploading…".to_string(), task));
        cx.notify();
    }

    /// Add the contents of an XML file to the selected node. A large one takes a while.
    pub fn import(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if let Some(reason) = self.refusal() {
            return self.tell(reason, cx);
        }
        let (Some(doc), target) = (self.doc.clone(), self.selected) else {
            return;
        };
        let name = path.display().to_string();
        self.view = View::default();
        self.rows.clear();
        self.known.is_locked = true;
        let importing = cx.background_spawn(async move {
            let file = std::fs::File::open(path)?;
            doc.transact(|tx| add_xml(tx, std::io::BufReader::new(file), target))
        });
        let task = cx.spawn(async move |this, cx| {
            let result = importing.await;
            let _ = this.update(cx, |store, cx| {
                store.busy = None;
                store.refresh(cx);
                match result {
                    Ok(()) => store.set_expanded(target, true, cx),
                    Err(e) => store.tell(format!("{name} can't be imported: {e}"), cx),
                }
                cx.notify();
            });
        });
        self.busy = Some(("Importing…".to_string(), task));
        cx.notify();
    }

    pub fn add_snapshot(&mut self, name: &str, cx: &mut Context<Self>) {
        if let (Some(doc), true) = (self.doc.clone(), self.is_editable()) {
            self.view = View::default();
            let result = doc.add_snapshot(self.info(name));
            self.refresh(cx);
            if let Err(e) = result {
                self.tell(e.to_string(), cx);
            }
            cx.notify();
        }
    }

    fn info(&self, message: &str) -> TransactionInfo {
        TransactionInfo {
            id: None,
            time: now(),
            author: self.name(),
            message: message.to_string(),
        }
    }

    /// The name of whoever sits here
    pub fn name(&self) -> String {
        self.services.name_on(self.server().as_deref())
    }

    // Changes

    fn on_events(&mut self, cx: &mut Context<Self>) {
        let events: Vec<_> = self.events.iter().flat_map(|e| e.try_iter()).collect();
        for event in &events {
            if let Event::Rejected { reason } = event {
                let text = format!("One of your changes was not possible any more: {reason}");
                self.tell(text, cx);
            }
        }
        // Changes of local documents are only made here, and are shown already
        if self.known.is_locked {
            // Everything is shown when the other thread is ready
        } else if self.server().is_some() {
            let old = self.place();
            self.refresh(cx);
            self.follow(old, cx);
            self.go_to_wanted(None, cx);
            self.tell_others();
        } else {
            self.learn();
        }
        cx.notify();
    }

    /// Show the document as it is now
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_values();
        // New nodes get other ids when a server has received them
        let nodes = self.view.nodes();
        self.expanded = self.expanded.iter().map(|id| nodes.resolve(*id)).collect();
        self.search.found = (self.search.found.iter())
            .map(|id| nodes.resolve(*id))
            .collect();
        if self.past.is_none() {
            let (selected, exists) = (self.selected, |id: &NodeId| nodes.exists(*id));
            let now = nodes.resolve(selected);
            let above = self.above.iter().map(|id| nodes.resolve(*id));
            let candidates = std::iter::once(now).chain(above).chain([ROOT]);
            self.selected = candidates.into_iter().find(exists).unwrap_or(ROOT);
            self.above = ancestors(&self.view, self.selected).collect();
            if self.selected != now {
                cx.emit(StoreEvent::Selected);
                self.tell_others();
            }
            self.make_rows();
        }
        self.refresh_sources(cx);
    }

    fn refresh_values(&mut self) {
        self.view = self.doc.as_ref().map(DocHandle::view).unwrap_or_default();
        self.learn();
    }

    fn make_rows(&mut self) {
        let view = self.past.as_ref().map_or(&self.view, |p| &p.view);
        self.rows = visible_rows(view, |row| self.expanded.contains(&row.id), usize::MAX);
    }

    /// All changes go through here, because the document would be copied if the old view was kept
    pub fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, String> {
        self.edit_with(cx, true, edit)
    }

    /// The same for changes that leave all nodes where they are. Then the rows stay as well, which matters while
    /// somebody types in a large document.
    pub fn edit_values<R>(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, String> {
        self.edit_with(cx, false, edit)
    }

    fn edit_with<R>(
        &mut self,
        cx: &mut Context<Self>,
        moves_nodes: bool,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Result<R, String> {
        if let Some(reason) = self.refusal() {
            return Err(reason.to_string());
        }
        let doc = self.doc.clone().ok_or("No document is open.")?;
        self.view = View::default();
        let result = doc.transact(edit).map_err(|e| e.to_string());
        match moves_nodes || self.server().is_some() {
            true => self.refresh(cx),
            false => self.refresh_values(),
        }
        cx.notify();
        result
    }

    /// Tell the user if a change isn't possible
    pub fn try_edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Transaction) -> Result<R, binc::error::Error>,
    ) -> Option<R> {
        match self.edit(cx, edit) {
            Ok(result) => Some(result),
            Err(e) => {
                self.tell(e, cx);
                None
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        self.is_editable() && self.known.can_undo
    }

    pub fn can_redo(&self) -> bool {
        self.is_editable() && self.known.can_redo
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.go_through_history(false, cx);
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.go_through_history(true, cx);
    }

    /// For a file, everything from the start is done again, which takes a while if that is much
    fn go_through_history(&mut self, is_redo: bool, cx: &mut Context<Self>) {
        if let Some(steps) = &mut self.waiting_steps {
            steps.push(is_redo);
            return;
        }
        let is_possible = if is_redo {
            self.can_redo()
        } else {
            self.can_undo()
        };
        let Some(doc) = self.doc.clone().filter(|_| is_possible) else {
            return;
        };
        let action = if is_redo {
            DocHandle::redo
        } else {
            DocHandle::undo
        };
        if self.server().is_some() || self.view.nodes().len() <= STEPPED_AT_ONCE {
            return self.change_all(action, cx);
        }
        self.known.is_locked = true;
        self.waiting_steps = Some(vec![]);
        let stepping = cx.background_spawn(async move { action(&doc) });
        let task = cx.spawn(async move |this, cx| {
            stepping.await;
            let _ = this.update(cx, |store, cx| {
                store.busy = None;
                store.refresh(cx);
                for is_redo in store.waiting_steps.take().unwrap_or_default() {
                    store.go_through_history(is_redo, cx);
                }
                cx.notify();
            });
        });
        let text = if is_redo { "Redoing…" } else { "Undoing…" };
        self.busy = Some((text.to_string(), task));
        cx.notify();
    }

    fn change_all(&mut self, action: impl FnOnce(&DocHandle), cx: &mut Context<Self>) {
        if let Some(doc) = self.doc.clone() {
            self.view = View::default();
            action(&doc);
            self.refresh(cx);
            cx.notify();
        }
    }

    // What is shown

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn selected(&self) -> NodeId {
        self.selected
    }

    pub fn selected_row(&self) -> Option<usize> {
        self.rows.iter().position(|row| row.id == self.selected)
    }

    pub fn is_expanded(&self, id: NodeId) -> bool {
        self.expanded.contains(&id)
    }

    /// Select a node, and expand those above it
    pub fn select(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let id = self.shown().resolve(id);
        if !self.shown().nodes().exists(id) {
            return;
        }
        let above: Vec<_> = ancestors(self.shown(), id).collect();
        let mut has_expanded = false;
        for id in &above {
            has_expanded |= self.expanded.insert(*id);
        }
        self.above = above;
        if has_expanded {
            self.make_rows();
        }
        if self.selected != id {
            self.selected = id;
            self.tell_others();
            cx.emit(StoreEvent::Selected);
        }
        cx.notify();
    }

    pub fn set_expanded(&mut self, id: NodeId, is_expanded: bool, cx: &mut Context<Self>) {
        let has_changed = match is_expanded {
            true => self.expanded.insert(id),
            false => self.expanded.remove(&id),
        };
        if !has_changed {
            return;
        }
        // The selected node may be out of sight now
        if !is_expanded && self.above.contains(&id) {
            self.select_shown(id, cx);
        }
        self.make_rows();
        cx.notify();
    }

    fn select_shown(&mut self, id: NodeId, cx: &mut Context<Self>) {
        self.selected = id;
        self.above = ancestors(self.shown(), id).collect();
        self.tell_others();
        cx.emit(StoreEvent::Selected);
    }

    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        let nodes = self.shown().nodes().nodes();
        let parents = nodes.filter(|n| !n.children.is_empty()).map(|n| n.id);
        self.expanded = parents.collect();
        self.make_rows();
        cx.notify();
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded = HashSet::from([ROOT]);
        // Something that is still visible
        let top = self.above.iter().rev().nth(1).copied();
        if let Some(id) = top {
            self.select_shown(id, cx);
        }
        self.make_rows();
        cx.notify();
    }

    /// Look for words everywhere, and select the next node that has them
    pub fn search(&mut self, text: &str, cx: &mut Context<Self>) {
        let query = Query::new(text);
        self.search = Search {
            text: text.to_string(),
            ..Search::default()
        };
        if self.shown().nodes().len() <= SEARCHED_AT_ONCE || query.is_empty() {
            let (found, before) = find(self.shown(), &query, self.selected);
            self.set_found(found, before, cx);
        } else {
            let (view, at) = (self.shown().clone(), self.selected);
            let finding = cx.background_spawn(async move { find(&view, &query, at) });
            self.search.task = Some(cx.spawn(async move |this, cx| {
                let (found, before) = finding.await;
                let _ = this.update(cx, |store, cx| store.set_found(found, before, cx));
            }));
        }
        cx.notify();
    }

    pub fn is_searching(&self) -> bool {
        self.search.task.is_some()
    }

    fn set_found(&mut self, found: Vec<NodeId>, before: usize, cx: &mut Context<Self>) {
        self.search.task = None;
        let next = found.get(before).or(found.first()).copied();
        self.search.found = found;
        if let Some(id) = next {
            self.select(id, cx);
        }
        cx.notify();
    }

    pub fn next_match(&mut self, step: isize, cx: &mut Context<Self>) {
        let found = &self.search.found;
        let count = found.len() as isize;
        if count == 0 {
            return;
        }
        let at = found.iter().position(|id| *id == self.selected);
        let next = match at {
            Some(at) => (at as isize + step).rem_euclid(count),
            None if step < 0 => count - 1,
            None => 0,
        };
        self.select(found[next as usize], cx);
    }

    // Earlier states

    /// The transactions and snapshots, the oldest first
    pub fn log(&self) -> Vec<LogEntry> {
        match &self.past {
            Some(Earlier {
                past: Some(past), ..
            }) => past.log.clone(),
            _ if self.known.is_locked => vec![],
            _ => self.doc.as_ref().map_or(vec![], |doc| doc.log(MOST_LOGGED)),
        }
    }

    pub fn earlier(&self) -> Option<&Earlier> {
        self.past.as_ref()
    }

    /// Show the document as it was. The first time, everything up to now has to be replayed, which takes a while.
    pub fn show_revision(&mut self, revision: usize, with_now: bool, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let past = match &mut self.past {
            Some(earlier) => match earlier.past.take() {
                Some(past) => Some(past),
                None => {
                    earlier.next = Some((revision, with_now));
                    return;
                }
            },
            None => None,
        };
        let finding = cx.background_spawn(async move {
            let mut past = past.unwrap_or_else(|| Past::new(doc.timeline()));
            let view = past.show(revision, with_now);
            (past, view)
        });
        let task = cx.spawn(async move |this, cx| {
            let (past, view) = finding.await;
            let _ = this.update(cx, |store, cx| store.set_past(past, view, cx));
        });
        match &mut self.past {
            Some(earlier) => earlier._task = Some(task),
            None => {
                self.past = Some(Earlier {
                    past: None,
                    view: self.view.clone(),
                    next: None,
                    _task: Some(task),
                });
            }
        }
        cx.notify();
    }

    fn set_past(&mut self, past: Past, view: View, cx: &mut Context<Self>) {
        let Some(earlier) = &mut self.past else {
            return;
        };
        (earlier.past, earlier.view) = (Some(past), view);
        let next = earlier.next.take();
        if !earlier.view.nodes().exists(self.selected) {
            let above = self.above.iter();
            let mut above = above.filter(|id| earlier.view.nodes().exists(**id));
            let nearest = above.next().copied().unwrap_or(ROOT);
            self.select_shown(nearest, cx);
        }
        self.make_rows();
        if let Some((revision, with_now)) = next {
            self.show_revision(revision, with_now, cx);
        }
        cx.notify();
    }

    pub fn back_to_now(&mut self, cx: &mut Context<Self>) {
        if self.past.take().is_some() {
            self.refresh(cx);
            cx.emit(StoreEvent::Selected);
            cx.notify();
        }
    }

    // Servers

    pub fn status(&self) -> Option<Status> {
        let Location::Server {
            url,
            status,
            pending,
        } = self.location()
        else {
            return None;
        };
        let (pending, status) = (*pending, status.clone());
        let unsent = match pending {
            0 => String::new(),
            1 => " One change is not sent yet.".to_string(),
            n => format!(" {n} changes are not sent yet."),
        };
        let text = match &status {
            ServerStatus::Opening => format!("Opening…{unsent}"),
            ServerStatus::Live => String::new(),
            ServerStatus::Offline(reason) => in_words(url, reason) + &unsent,
            ServerStatus::Failed(_) if self.is_gone() => {
                "Somebody has removed this document from the server for good. What you see is your copy, with everything \
                 that you did."
                    .to_string()
            }
            ServerStatus::Failed(reason) => format!("The document can't be opened: {reason}"),
            ServerStatus::LoginNeeded(info) => login_question(url, info) + &unsent,
        };
        let detail = match &status {
            ServerStatus::Offline(reason) => Some(reason.clone()),
            _ => None,
        };
        Some(Status {
            text,
            detail,
            server: status,
        })
    }

    /// The number of changes of which nobody knows whether the server has them (SP11)
    pub fn unclear(&self) -> usize {
        self.known.unclear
    }

    pub fn resolve_unclear(&mut self, send_again: bool, cx: &mut Context<Self>) {
        self.change_all(
            |doc| match send_again {
                true => doc.send_again(),
                false => doc.discard_unclear(),
            },
            cx,
        );
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.doc.iter().for_each(DocHandle::retry);
        cx.notify();
    }

    /// The others who have the document open, and where they are
    pub fn people(&self) -> &[Presence] {
        &self.known.people
    }

    fn tell_others(&self) {
        if let Some(doc) = self.doc.as_ref().filter(|_| self.server().is_some()) {
            doc.set_presence(&self.name(), &[self.selected]);
        }
    }

    /// The page is opened in the browser. It waits for the user there, so this needs a thread.
    pub fn log_in(&mut self, server: String, info: LoginInfo, cx: &mut Context<Self>) {
        let (logins, is_cancelled) = (self.services.logins.clone(), Arc::<AtomicBool>::default());
        let opens_browser = self.services.opens_browser;
        let cancel = is_cancelled.clone();
        let (page_sender, page) = oneshot::channel();
        let (sender, receiver) = oneshot::channel();
        let url = server.clone();
        std::thread::spawn(move || {
            let log_in = || {
                let login = logins.start_browser(&url, &info)?;
                let _ = page_sender.send(login.url().to_string());
                // The address of the page is shown as well, for when there is no browser
                if opens_browser {
                    let _ = login.open();
                }
                login.finish(&cancel)
            };
            let _ = sender.send(log_in());
        });
        let url = server.clone();
        let task = cx.spawn(async move |this, cx| {
            if let Ok(page) = page.await {
                let _ = this.update(cx, |store, cx| {
                    if let Some(login) = &mut store.login {
                        login.page = Some(page);
                    }
                    cx.notify();
                });
            }
            let result = receiver.await;
            let _ = this.update(cx, |store, cx| {
                store.login = None;
                let waiting = store.waiting_upload.take();
                let is_logged_in = matches!(result, Ok(Ok(_)));
                if let Ok(Err(e)) = result {
                    store.tell(e.to_string(), cx);
                }
                store.tokens_changed(&url, cx);
                if let Some(url) = waiting.filter(|_| is_logged_in) {
                    store.upload(url, cx);
                }
            });
        });
        self.login = Some(LoginAttempt {
            server,
            page: None,
            is_cancelled,
            _task: task,
        });
        cx.notify();
    }

    fn tokens_changed(&mut self, server: &str, cx: &mut Context<Self>) {
        if let Err(e) = self.services.repo.tokens_changed(server) {
            self.tell(e.to_string(), cx);
        }
        self.tell_others();
        cx.notify();
    }

    pub fn login(&self) -> Option<&LoginAttempt> {
        self.login.as_ref()
    }

    pub fn cancel_login(&mut self, cx: &mut Context<Self>) {
        self.login = None;
        self.waiting_upload = None;
        cx.notify();
    }

    /// Who is logged in at the server of this document
    pub fn login_name(&self) -> Option<String> {
        self.services.logins.name(&self.server()?)
    }

    pub fn log_out(&mut self, cx: &mut Context<Self>) {
        if let Some(server) = self.server() {
            if let Err(e) = self.services.logins.log_out(&server) {
                self.tell(e.to_string(), cx);
            }
            self.tokens_changed(&server, cx);
        }
    }

    // Other documents

    pub fn sources(&self) -> &[LinkedSource] {
        &self.sources
    }

    fn refresh_sources(&mut self, cx: &mut Context<Self>) {
        let mut old = std::mem::take(&mut self.sources);
        let now = self.view.nodes().sources();
        let now: Vec<_> = now.map(|(id, source)| (id, source.clone())).collect();
        for (id, source) in now {
            let known = old.iter().position(|o| o.source == source);
            self.sources.push(match known {
                Some(index) => LinkedSource {
                    id,
                    ..old.swap_remove(index)
                },
                None => self.open_source(id, source, cx),
            });
        }
    }

    fn open_source(&self, id: usize, source: Source, cx: &mut Context<Self>) -> LinkedSource {
        let doc = self.doc.as_ref();
        let place = doc.and_then(|doc| doc.source_place(id).ok());
        let place = place.map_or(source.address.clone(), |p| p.target.to_string());
        let (handle, state) = match doc.map(|doc| doc.open_source(id)) {
            Some(Ok(handle)) => {
                handle.on_event(on_news(cx, |store: &mut Store, cx| {
                    store.sources.iter_mut().for_each(LinkedSource::refresh);
                    cx.notify();
                }));
                (Some(handle), SourceState::Opening)
            }
            Some(Err(Error::SourceElsewhere { was_refused, .. })) => {
                (None, SourceState::Elsewhere { was_refused })
            }
            Some(Err(e)) => (None, SourceState::Failed(of_error(&place, &e))),
            None => (None, SourceState::Opening),
        };
        let mut source = LinkedSource {
            id,
            source,
            place,
            handle,
            state,
        };
        source.refresh();
        source
    }

    pub fn retry_source(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(index) = self.sources.iter().position(|s| s.id == id) {
            match &self.sources[index].handle {
                Some(handle) => handle.retry(),
                None => {
                    let source = self.sources[index].source.clone();
                    self.sources[index] = self.open_source(id, source, cx);
                }
            }
            cx.notify();
        }
    }

    /// The answer to the question about a source that is elsewhere, which is stored on this computer
    pub fn allow_source(&mut self, id: usize, is_allowed: bool, cx: &mut Context<Self>) {
        let source = self.sources.iter().find(|s| s.id == id);
        if let Some(place) = source.map(|s| s.place.clone()) {
            if let Err(e) = self.services.repo.allow_source(&place, is_allowed) {
                self.tell(e.to_string(), cx);
            }
            self.retry_source(id, cx);
        }
    }

    /// The document that a reference leads to, if it is open
    pub fn view_of(&self, reference: &Reference) -> Option<&View> {
        let Some(id) = reference.source else {
            return Some(self.shown());
        };
        match &self.sources.iter().find(|s| s.id == id)?.state {
            SourceState::Open(view) => Some(view),
            _ => None,
        }
    }

    /// The name of the node now, or else the one in the reference
    pub fn name_of(&self, reference: &Reference) -> String {
        let node = self.view_of(reference).and_then(|v| v.get(reference.node));
        let name = node.and_then(|n| n.get_name()).filter(|n| !n.is_empty());
        name.unwrap_or(&reference.name).to_string()
    }
}

impl LinkedSource {
    fn refresh(&mut self) {
        let Some(handle) = &self.handle else {
            return;
        };
        self.state = match handle.view() {
            Ok(view) if is_blank(&view) => match handle.location() {
                Location::Server { status, .. } => match status {
                    ServerStatus::Opening | ServerStatus::Live => SourceState::Opening,
                    ServerStatus::Offline(reason) => {
                        SourceState::Failed(in_words(&self.place, &reason))
                    }
                    ServerStatus::Failed(reason) => SourceState::Failed(reason),
                    ServerStatus::LoginNeeded(info) => SourceState::LoginNeeded(info),
                },
                _ => SourceState::Opening,
            },
            Ok(view) => SourceState::Open(view),
            Err(Error::LoginNeeded(info)) => SourceState::LoginNeeded(info),
            Err(Error::NotReceived) => match handle.location() {
                Location::Server {
                    status: ServerStatus::Offline(reason),
                    ..
                } => SourceState::Failed(in_words(&self.place, &reason)),
                Location::Server {
                    status: ServerStatus::Failed(reason),
                    ..
                } => SourceState::Failed(reason),
                Location::Server {
                    status: ServerStatus::LoginNeeded(info),
                    ..
                } => SourceState::LoginNeeded(info),
                _ => SourceState::Opening,
            },
            Err(e) => SourceState::Failed(of_error(&self.place, &e)),
        };
    }
}

/// Whether there is nothing at all, as before a document was received
fn is_blank(view: &View) -> bool {
    view.nodes().is_empty() && view.nodes().attribute_names.is_empty()
}

pub fn login_question(url: &str, info: &LoginInfo) -> String {
    let host = DocumentUrl::parse(url).map_or(url.to_string(), |u| u.host);
    let issuer = &info.issuer;
    format!("{host} wants you to log in at {issuer}. Only go on if you know both.")
}
