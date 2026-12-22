use crate::comments::{Drafts, Target};
use crate::files::{self, Picked, Tasks};
use crate::importer::{IMPORTERS, Import, Importer};
use crate::login::{LoginState, login_dialog};
use binc::comments::CommentId;
use binc::diff::Difference;
use binc::document::Document;
use binc::error::InvalidOperation;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::operation::{Operation, TransactionInfo};
use binc_repo::{
    DocHandle, Error, Event, Location, LogEntry, Presence, Repo, ServerStatus, Timeline, View,
};
use eframe::egui;
use eframe::egui::{Id, Modal, TextEdit, Ui};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use web_time::{SystemTime, UNIX_EPOCH};

use crate::uiext::UiExt;

pub enum GuiAction {
    Undo,
    Redo,
    SelectNode {
        node: NodeId,
    },
    AddNode {
        parent: NodeId,
        index: usize,
    },
    MoveNode {
        node: NodeId,
        new_parent: NodeId,
        index_in_new_parent: usize,
    },
    RemoveNode {
        node: NodeId,
    },
    WrappedChange {
        change: Operation,
    },
    SetNodeExpanded {
        node: NodeId,
        expanded: bool,
    },
    ToggleSelectedNodeExpanded,
    /// Commit pending changes
    AddSnapshot {
        message: String,
    },
    SelectPreviousInTree,
    SelectNextInTree,
    SelectPreviousSibling,
    SelectNextSibling,
    SelectParent,
    SelectFirstChild,
    SetRootNode {
        node: NodeId,
    },
    ToggleEditing,
    /// Add or change a comment, with the text that was written for it
    SendComment {
        target: Target,
    },
    ResolveComment {
        id: CommentId,
        is_resolved: bool,
    },
    RemoveComment {
        id: CommentId,
    },
    /// Show the document as it was at a revision
    ShowRevision {
        revision: usize,
    },
    /// Go back from an earlier revision
    ShowNow,
}

#[derive(Debug)]
pub struct UiState {
    pub root: NodeId,
    pub selected_node: Option<NodeId>,
    pub selected_node_name: String,
    expanded_nodes: HashSet<NodeId>,
    pub is_editing: bool,
    pub(crate) address: String,
    pub(crate) token: String,
    /// What others see on documents of servers
    pub user_name: String,
    show_connect_dialog: bool,
    /// Comments that are being written
    pub(crate) drafts: Drafts,
    /// What the user should know, until it is closed
    pub(crate) messages: Vec<String>,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            root: NodeId::ROOT_NODE,
            selected_node: None,
            selected_node_name: String::new(),
            expanded_nodes: HashSet::new(),
            is_editing: false,
            address: "binc://localhost/".to_string(),
            token: String::new(),
            user_name: Application::get_author(),
            show_connect_dialog: false,
            drafts: Drafts::default(),
            messages: vec![],
        }
    }
}

/// An earlier state of the document, which is shown instead of the current one
pub struct Past {
    timeline: Timeline,
    pub log: Vec<LogEntry>,
    pub snapshots: Vec<LogEntry>,
    pub revision: usize,
    /// Show what has changed since then, instead of what the last transaction before it changed.
    /// For a snapshot, that is everything since the snapshot before it.
    pub compare_with_now: bool,
    pub differences: Vec<(NodeId, Difference)>,
    /// The state that `differences` belong to, besides the one that is shown
    pub other: View,
}

impl Past {
    fn show(&mut self, revision: usize, compare_with_now: bool) -> View {
        let mut ranges = self.log.iter().filter_map(|e| e.range.as_ref());
        let mut start = ranges.rfind(|r| r.end <= revision).map_or(0, |r| r.start);
        self.revision = revision;
        if self.is_snapshot() {
            let ends = self.snapshots.iter().filter_map(|e| e.range.as_ref());
            let mut ends = ends.map(|range| range.end);
            start = ends.rfind(|end| *end < revision).unwrap_or(0);
        }
        self.compare_with_now = compare_with_now;
        let (old, new, other) = match compare_with_now {
            true => (revision, self.timeline.revision(), self.timeline.revision()),
            false => (start, revision, start),
        };
        self.differences = self.timeline.compare(old, new);
        self.other = self.timeline.view_at(other);
        self.timeline.view_at(revision)
    }

    /// Whether the state that is shown is that of a snapshot
    pub fn is_snapshot(&self) -> bool {
        let mut ranges = self.snapshots.iter().filter_map(|e| e.range.as_ref());
        ranges.any(|range| range.end == self.revision)
    }

    pub fn last_revision(&self) -> usize {
        self.timeline.revision()
    }
}

/// How many transactions are listed
const LOG_LENGTH: usize = 1000;

pub struct Application {
    pub(crate) repo: Repo,
    pub(crate) login: LoginState,
    doc: DocHandle,
    /// The document as it is shown, see `edit_document` and `past`
    view: View,
    past: Option<Past>,
    log: Vec<LogEntry>,
    snapshots: Vec<LogEntry>,
    /// The others who have the document open
    people: Vec<Presence>,
    /// What they have been told about this user
    told: Option<(String, Option<NodeId>)>,
    pub(crate) tasks: Tasks,
    /// The type of the documents that this application makes (SP7), and whether the document was compared with it
    document_type: Option<&'static str>,
    is_type_checked: bool,
    events: Receiver<Event>,
    /// Whether the document can wake up the user interface
    is_connected: bool,
    pub ui: UiState,
}

impl Application {
    pub fn root(&self) -> &Node {
        self.get(self.ui.root).expect("Root node should exist")
    }

    pub fn doc(&self) -> &DocHandle {
        &self.doc
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// The earlier state that is shown, if it is not the current one
    pub fn past(&self) -> Option<&Past> {
        self.past.as_ref()
    }

    /// The last transactions
    pub fn log(&self) -> &[LogEntry] {
        &self.log
    }

    /// The versions that somebody has marked, or that were saved
    pub fn snapshots(&self) -> &[LogEntry] {
        &self.snapshots
    }

    pub fn people(&self) -> &[Presence] {
        &self.people
    }

    /// The others who have selected a node
    pub fn people_at(&self, node: NodeId) -> impl Iterator<Item = &Presence> {
        self.people.iter().filter(move |p| p.nodes.contains(&node))
    }

    /// Open the document at the address in the dialog, after putting the current one there if `upload` is set
    #[cfg(not(target_arch = "wasm32"))]
    fn connect(&mut self, _ctx: &egui::Context, upload: bool) -> Result<(), Error> {
        self.repo.set_token(&self.ui.token);
        let url = self.ui.address.trim().to_string();
        if upload {
            self.doc.upload(&url)?;
        }
        self.open(url)
    }

    #[cfg(target_arch = "wasm32")]
    fn connect(&mut self, ctx: &egui::Context, upload: bool) -> Result<(), Error> {
        self.repo.set_token(&self.ui.token);
        let url = self.ui.address.trim().to_string();
        if !upload {
            return self.open(url);
        }
        let doc = self.doc.clone();
        self.tasks.spawn(ctx, async move {
            let result = doc.upload_async(&url).await;
            Some(Box::new(move |app: &mut Application| {
                let result = result.and_then(|()| app.open(url));
                app.report_connect(result, true);
                Ok(())
            }) as _)
        });
        Ok(())
    }

    pub(crate) fn connect_or_report(&mut self, ctx: &egui::Context, upload: bool) {
        let result = self.connect(ctx, upload);
        self.report_connect(result, upload);
    }

    /// Opening a document never needs a login at once. That shows later, in its status.
    fn report_connect(&mut self, result: Result<(), Error>, upload: bool) {
        match result {
            Err(Error::LoginNeeded(info)) => {
                let url = self.ui.address.trim().to_string();
                self.login.ask(url, *info, upload);
            }
            result => {
                self.report(result, "The document can't be opened");
            }
        }
    }

    /// Show changes that were not made through `edit_document`
    pub fn refresh(&mut self) {
        // The past doesn't change
        if self.past.is_none() {
            self.view = self.doc.view();
            self.check_nodes();
            self.check_type();
        }
        self.log = self.doc.log(LOG_LENGTH);
        self.snapshots = self.doc.snapshots();
    }

    /// Tell the user about an error, if there is one
    pub fn report<T>(&mut self, result: Result<T, Error>, description: &str) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.ui.messages.push(format!("{description}: {error}"));
                None
            }
        }
    }

    /// Show the document as it was at a revision
    pub fn show_revision(&mut self, revision: usize) {
        let past = self.past.get_or_insert_with(|| {
            // An edit would copy the document as long as this exists, but there are none now
            let timeline = self.doc.timeline();
            Past {
                log: timeline.log(),
                snapshots: timeline.snapshots(),
                timeline,
                revision: 0,
                compare_with_now: false,
                differences: vec![],
                other: View::default(),
            }
        });
        self.view = past.show(revision, past.compare_with_now);
        self.check_nodes();
    }

    pub fn compare_with_now(&mut self, compare_with_now: bool) {
        if let Some(past) = &mut self.past {
            self.view = past.show(past.revision, compare_with_now);
        }
    }

    pub fn show_now(&mut self) {
        self.past = None;
        self.refresh();
    }

    /// All changes go through here, because the document would be copied if the old view was kept
    pub(crate) fn edit_document<R>(&mut self, edit: impl FnOnce(&DocHandle) -> R) -> R {
        self.view = View::default();
        let result = edit(&self.doc);
        self.refresh();
        result
    }

    /// Show what others changed, and what happened to the document
    fn update(&mut self, ctx: &egui::Context) {
        if !self.is_connected {
            let ctx = ctx.clone();
            self.doc.on_event(move || ctx.request_repaint());
            self.is_connected = true;
        }
        for task in self.tasks.finished() {
            let result = task(self);
            self.report(result, "That didn't work");
        }
        let events: Vec<Event> = self.events.try_iter().collect();
        if events.contains(&Event::Changed) {
            self.refresh();
        }
        if events.contains(&Event::People) {
            self.people = self.doc.people();
        }
        let selected = self.ui.selected_node.map(|id| self.view.resolve(id));
        let now = (self.ui.user_name.clone(), selected);
        if self.told.as_ref() != Some(&now) {
            self.doc.set_presence(&now.0, now.1.as_slice());
            self.told = Some(now);
        }
        for event in events {
            if let Event::Rejected { reason } = event {
                let text = format!("One of your changes was not possible any more: {reason}");
                self.ui.messages.push(text);
            }
        }
    }
}

impl Application {
    pub fn process_action(&mut self, action: GuiAction) {
        match action {
            GuiAction::SelectNode { node } => self.select_node(Some(node)),
            GuiAction::AddNode { parent, index } => self.add_child(&parent, index),
            GuiAction::MoveNode {
                node,
                new_parent,
                index_in_new_parent,
            } => self.move_node(&node, &new_parent, index_in_new_parent),
            GuiAction::RemoveNode { node } => self.remove_node(&node),
            GuiAction::AddSnapshot { message } => self.add_snapshot(&message),
            GuiAction::WrappedChange { change } => self.edit(change),
            GuiAction::Undo => self.undo(),
            GuiAction::Redo => self.redo(),
            GuiAction::SelectPreviousInTree => self.select_previous_in_tree(),
            GuiAction::SelectNextInTree => self.select_next_in_tree(),
            GuiAction::SelectPreviousSibling => self.select_previous_sibling(),
            GuiAction::SelectNextSibling => self.select_next_sibling(),
            GuiAction::SelectParent => self.select_parent(),
            GuiAction::SelectFirstChild => self.select_first_child(),
            GuiAction::SetNodeExpanded { node, expanded } => self.set_node_expanded(node, expanded),
            GuiAction::ToggleSelectedNodeExpanded => self.toggle_selected_node_expanded(),
            GuiAction::ToggleEditing => self.toggle_editing(),
            GuiAction::SetRootNode { node } => self.ui.root = node,
            GuiAction::SendComment { target } => self.send_comment(target),
            GuiAction::ResolveComment { id, is_resolved } => {
                self.edit(Operation::ResolveComment { id, is_resolved });
            }
            GuiAction::RemoveComment { id } => self.edit(Operation::RemoveComment {
                id,
                is_removed: true,
            }),
            GuiAction::ShowRevision { revision } => self.show_revision(revision),
            GuiAction::ShowNow => self.show_now(),
        }
    }
}

impl Application {
    pub fn get_selected_node(&self) -> Option<&Node> {
        self.get(self.ui.selected_node?)
    }
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

impl Application {
    /// With an example document
    pub fn new() -> Application {
        let mut application = Self::empty();
        application.new_document();
        application
    }

    pub fn empty() -> Application {
        let login = LoginState::new();
        let repo = Repo::new().with_tokens(Arc::new(login.logins.clone()));
        let doc = repo.create();
        Application {
            repo,
            login,
            view: doc.view(),
            past: None,
            log: vec![],
            snapshots: vec![],
            people: vec![],
            told: None,
            tasks: Tasks::default(),
            document_type: None,
            is_type_checked: false,
            events: doc.subscribe(),
            is_connected: false,
            doc,
            ui: UiState::default(),
        }
    }

    /// Keep documents of servers in the folder of the application, for working without a connection
    #[must_use]
    pub fn with_storage(self, name: &str) -> Application {
        #[cfg(target_arch = "wasm32")]
        let _ = name;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(folder) = eframe::storage_dir(name) {
            let repo = self.repo.clone().with_storage(folder.join("documents"));
            return Application { repo, ..self };
        }
        self
    }

    /// Give new documents a type, and tell the user when a document has another one
    #[must_use]
    pub fn with_document_type(mut self, document_type: &'static str) -> Application {
        self.document_type = Some(document_type);
        self.set_type();
        self.refresh();
        self
    }

    /// Give a document that was just made here its type
    fn set_type(&self) {
        if let Some(kind) = self.document_type {
            let set = |tx: &mut binc::transaction::Transaction| {
                tx.set_string(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE, kind)
            };
            self.doc
                .transact(set)
                .expect("a new document can be edited");
        }
    }

    /// The type may only be known some time after a document on a server was opened
    fn check_type(&mut self) {
        if let (Some(expected), false) = (self.document_type, self.is_type_checked)
            && let Some(kind) = self.view.document_type()
        {
            self.is_type_checked = true;
            if kind != expected {
                let text = format!(
                    "This document was made for something else ({kind}). Editing it here may damage it."
                );
                self.ui.messages.push(text);
            }
        }
    }

    /// What `open_path` needs to open the document again, if it is stored somewhere
    pub fn address(&self) -> Option<String> {
        match self.doc.location() {
            Location::Memory => None,
            Location::File(path) => Some(path.to_string_lossy().into_owned()),
            Location::Server { url, .. } => Some(url),
        }
    }

    pub fn set_document(&mut self, doc: DocHandle) {
        self.events = doc.subscribe();
        self.is_connected = false;
        self.view = doc.view();
        self.log = doc.log(LOG_LENGTH);
        self.snapshots = doc.snapshots();
        self.people = doc.people();
        self.told = None;
        self.past = None;
        self.doc = doc;
        self.ui.root = NodeId::ROOT_NODE;
        self.ui.expanded_nodes.clear();
        self.ui.drafts.clear();
        self.select_node(None);
        self.is_type_checked = false;
        self.check_type();
    }

    fn new_document(&mut self) {
        let doc = self.repo.create();
        doc.transact(|tx| {
            for name in ["First", "Second", "Third"] {
                let node = tx.add_node("", NodeId::ROOT_NODE)?;
                tx.set_name(node, name)?;
            }
            Ok(())
        })
        .expect("the example is valid");
        self.set_document(doc);
        self.set_type();
        self.refresh();
    }

    /// Open a file or a document on a server, and show an error if that fails
    pub fn open_path(&mut self, path: PathBuf) {
        let result = self.open(&path);
        self.report(result, "The document can't be opened");
    }

    fn open(&mut self, path: impl AsRef<Path>) -> Result<(), Error> {
        let doc = self.repo.open(path)?;
        self.show_opened(doc);
        Ok(())
    }

    fn open_picked(&mut self, picked: Picked) -> Result<(), Error> {
        match picked {
            Picked::Path(path) => self.open(path),
            Picked::Bytes(bytes) => {
                let doc = self.repo.open_bytes(&bytes)?;
                self.show_opened(doc);
                Ok(())
            }
        }
    }

    fn show_opened(&mut self, doc: DocHandle) {
        if let Some(notice) = doc.notice() {
            self.ui.messages.push(notice.to_string());
        }
        self.set_document(doc);
    }

    /// Save to the file that the document is from, or ask for one
    fn save(&mut self, ctx: &egui::Context) {
        if self.doc.can_save() {
            self.add_snapshot_to_save();
            let result = self.doc.save();
            self.report(result, "The document can't be saved");
        } else {
            files::save_as(self, ctx);
        }
    }

    fn import(&mut self, importer: &Importer, picked: Picked) -> Result<(), Error> {
        let bytes = match picked {
            Picked::Path(path) => std::fs::read(path)?,
            Picked::Bytes(bytes) => bytes,
        };
        let doc = self.repo.create();
        importer.import(&mut bytes.as_slice(), &doc)?;
        self.set_document(doc);
        self.set_type();
        self.refresh();
        Ok(())
    }

    pub fn select_node(&mut self, node_id: Option<NodeId>) {
        self.ui.selected_node = node_id.filter(|id| self.node_exists(*id));
        let name = self
            .ui
            .selected_node
            .and_then(|id| self.view.string_attribute(id, "name"));
        self.ui.selected_node_name = name.unwrap_or("").to_string();
    }

    fn edit(&mut self, operation: Operation) {
        if self.past.is_none() {
            let result = self.edit_document(|doc| doc.transact(|tx| tx.apply(operation)));
            self.report(result, "The change was not possible");
        }
    }

    pub fn undo(&mut self) {
        if self.past.is_none() {
            self.edit_document(DocHandle::undo);
        }
    }

    pub fn redo(&mut self) {
        if self.past.is_none() {
            self.edit_document(DocHandle::redo);
        }
    }

    /// Nodes that the UI refers to may be gone after a change
    fn check_nodes(&mut self) {
        // A new node gets its real id when the server has confirmed it
        let view = &self.view;
        self.ui.selected_node = self.ui.selected_node.map(|id| view.resolve(id));
        self.ui.root = view.resolve(self.ui.root);
        let expanded = self.ui.expanded_nodes.drain();
        self.ui.expanded_nodes = expanded.map(|id| view.resolve(id)).collect();
        self.ui.drafts.resolve(view);
        if self
            .ui
            .selected_node
            .is_some_and(|id| !self.node_exists(id))
        {
            self.select_node(None);
        }
        if !self.node_exists(self.ui.root) {
            self.ui.root = NodeId::ROOT_NODE;
        }
    }

    pub fn add_child(&mut self, parent_id: &NodeId, insertion_index: usize) {
        if self.past.is_some() {
            return;
        }
        let add =
            |doc: &DocHandle| doc.transact(|tx| tx.insert_node("", *parent_id, insertion_index));
        let result = self.edit_document(add);
        self.report(result, "The change was not possible");
    }

    /// `insertion_index` is a gap between the current children, such as where a node was dropped.
    /// The operation wants the final position, which is one less if the node leaves an earlier place
    /// in the same parent.
    pub fn move_node(&mut self, node_id: &NodeId, new_parent_id: &NodeId, insertion_index: usize) {
        let node_id = self.view.resolve(*node_id);
        let siblings = self.get(*new_parent_id).map(|parent| &parent.children);
        let old_index = siblings.and_then(|s| s.iter().position(|id| *id == node_id));
        let index_in_new_parent = match old_index {
            Some(old_index) if old_index < insertion_index => insertion_index - 1,
            _ => insertion_index,
        };
        self.edit(Operation::MoveNode {
            id: node_id,
            new_parent: *new_parent_id,
            index_in_new_parent,
        });
    }

    pub fn remove_node(&mut self, node_id: &NodeId) {
        if self.past.is_none() {
            self.edit(Operation::RemoveNode { id: *node_id });
            self.select_node(None);
        }
    }

    /// Who comments are from. A server uses the name of somebody who has logged in.
    pub fn author(&self) -> String {
        let name = match self.doc.location() {
            Location::Server { url, .. } => self.login.logins.name(&url),
            _ => None,
        };
        name.unwrap_or_else(|| self.ui.user_name.clone())
    }

    /// The text stays where it was written if this is not possible
    fn send_comment(&mut self, target: Target) {
        let Some(text) = self.ui.drafts.get(target).filter(|_| self.past.is_none()) else {
            return;
        };
        let (text, author, time) = (text.trim().to_string(), self.author(), now());
        let result = self.edit_document(|doc| {
            doc.transact(|tx| {
                let (node, parent) = match target {
                    Target::Edit(id) => return tx.set_comment_text(id, time, &text),
                    Target::New(node) => (node, None),
                    Target::Answer(id) => {
                        let comment = tx.nodes().comment(id);
                        let not_found = InvalidOperation::CommentNotFound(id);
                        (comment.ok_or(not_found)?.node, Some(id))
                    }
                };
                tx.add_comment(node, parent, time, &author, &text)?;
                Ok(())
            })
        });
        if self.report(result, "The comment can't be sent").is_some() {
            self.ui.drafts.remove(target);
        }
    }

    fn node_exists(&self, id: NodeId) -> bool {
        self.view.nodes().exists(id)
    }

    pub fn get_author() -> String {
        #[cfg(target_arch = "wasm32")]
        return String::new();
        #[cfg(not(target_arch = "wasm32"))]
        whoami::username()
    }

    /// Every version that is saved stays available
    pub(crate) fn add_snapshot_to_save(&mut self) {
        let is_on_server = matches!(self.doc.location(), Location::Server { .. });
        let is_editable = self.view.nodes().is_complete();
        if !is_on_server && is_editable && self.doc.has_changed_since_snapshot() {
            self.add_snapshot("");
        }
    }

    /// Mark the document as it is now as a version to come back to
    pub fn add_snapshot(&mut self, message: &str) {
        if self.past.is_none() {
            let info = TransactionInfo {
                author: self.ui.user_name.clone(),
                message: message.to_string(),
                time: now(),
                id: None,
            };
            let result = self.edit_document(|doc| doc.add_snapshot(info));
            self.report(result, "The snapshot can't be added");
        }
    }

    /// The parent of a node, and the index in it
    fn get_position(&self, node_id: NodeId) -> Option<(&Node, usize)> {
        let parent = self.get(self.get(node_id)?.parent?)?;
        let index = parent.children.iter().position(|x| *x == node_id)?;
        Some((parent, index))
    }

    pub fn get_previous_sibling(&self, node_id: NodeId) -> Option<NodeId> {
        let (parent, index) = self.get_position(node_id)?;
        Some(parent.children[index.checked_sub(1)?])
    }

    pub fn get_next_sibling(&self, node_id: NodeId) -> Option<NodeId> {
        let (parent, index) = self.get_position(node_id)?;
        parent.children.get(index + 1).copied()
    }

    /// Select another node, based on the one that is selected now
    fn select_relative(&mut self, find: impl Fn(&Self, NodeId) -> Option<NodeId>) {
        if let Some(next) = self.ui.selected_node.and_then(|id| find(self, id)) {
            self.select_node(Some(next));
        }
    }

    pub fn select_next_in_tree(&mut self) {
        self.select_relative(Self::get_next_in_tree);
    }

    pub fn select_next_sibling(&mut self) {
        self.select_relative(Self::get_next_sibling);
    }

    fn get_next_in_tree(&self, node_id: NodeId) -> Option<NodeId> {
        if self.is_node_expanded(node_id)
            && let Some(child) = self.get_first_child(node_id)
        {
            return Some(child);
        }
        self.get_next_tail(node_id)
    }

    fn get_next_tail(&self, node_id: NodeId) -> Option<NodeId> {
        self.get_next_sibling(node_id)
            .or_else(|| self.get_next_tail(self.get_parent(node_id)?))
    }

    pub fn is_node_expanded(&self, node: NodeId) -> bool {
        node.is_root() || self.ui.expanded_nodes.contains(&node)
    }

    pub fn select_previous_sibling(&mut self) {
        self.select_relative(Self::get_previous_sibling);
    }

    pub fn select_previous_in_tree(&mut self) {
        self.select_relative(Self::get_previous_in_tree);
    }

    pub fn get_previous_in_tree(&self, node_id: NodeId) -> Option<NodeId> {
        match self.get_previous_sibling(node_id) {
            Some(sibling) if self.is_node_expanded(sibling) => {
                self.get_last_child(sibling).or(Some(sibling))
            }
            Some(sibling) => Some(sibling),
            None => self.get_parent(node_id),
        }
    }

    pub fn get_parent(&self, node_id: NodeId) -> Option<NodeId> {
        self.get(node_id)?.parent
    }

    pub fn select_parent(&mut self) {
        self.select_relative(Self::get_parent);
    }

    pub fn select_first_child(&mut self) {
        self.select_relative(Self::get_first_child);
    }

    pub fn get_first_child(&self, node_id: NodeId) -> Option<NodeId> {
        self.get(node_id)?.children.first().copied()
    }

    pub fn get_last_child(&self, node_id: NodeId) -> Option<NodeId> {
        self.get(node_id)?.children.last().copied()
    }

    pub fn toggle_selected_node_expanded(&mut self) {
        if let Some(selected_node) = self.ui.selected_node {
            let is_expanded = self.ui.expanded_nodes.contains(&selected_node);
            self.set_node_expanded(selected_node, !is_expanded);
        }
    }

    pub fn set_node_expanded(&mut self, node: NodeId, expanded: bool) {
        if expanded {
            self.ui.expanded_nodes.insert(node);
        } else {
            self.ui.expanded_nodes.remove(&node);
        }
    }

    pub fn get(&self, node_id: NodeId) -> Option<&Node> {
        self.view.get(node_id)
    }

    pub fn toggle_editing(&mut self) {
        self.ui.is_editing = !self.ui.is_editing;
    }
}

/// Milliseconds since 1970-01-01 UTC
fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as u64)
}

pub fn create_toolbar(app: &mut Application, ui: &mut Ui, extra: impl FnOnce(&mut Ui)) {
    app.update(ui.ctx());

    ui.horizontal(|ui| {
        let is_now = app.past.is_none();
        let is_on_server = matches!(app.doc.location(), Location::Server { .. });
        ui.menu_button("File", |ui| {
            if ui.button("New").clicked() {
                app.new_document();
                ui.close_menu();
            }
            if ui.button("Open…").clicked() {
                files::pick(
                    app,
                    ui.ctx(),
                    "BINC files",
                    &["binc"],
                    Application::open_picked,
                );
                ui.close_menu();
            }
            if ui.button("Connect…").clicked() {
                app.ui.show_connect_dialog = true;
                ui.close_menu();
            }
            if let Location::Server { url, .. } = app.doc.location()
                && let Some(name) = app.login.logins.name(&url)
                && ui.button(format!("Log out {name}")).clicked()
            {
                app.log_out(&url);
                ui.close_menu();
            }

            let save_as = if cfg!(target_arch = "wasm32") {
                "Download"
            } else {
                if ui.button_with_enable("Save", !is_on_server).clicked() {
                    app.save(ui.ctx());
                    ui.close_menu();
                }
                "Save as…"
            };
            if ui.button(save_as).clicked() {
                files::save_as(app, ui.ctx());
                ui.close_menu();
            }

            ui.separator();

            ui.menu_button("Import…", |ui| {
                for importer in IMPORTERS {
                    if ui.button(importer.get_name()).clicked() {
                        let name = importer.get_name();
                        let extensions = importer.file_extensions();
                        files::pick(app, ui.ctx(), name, &extensions, move |app, picked| {
                            app.import(&importer, picked)
                        });
                        ui.close_menu();
                    }
                }
            });
        });

        ui.separator();

        if ui
            .button_with_enable("↺", is_now && app.doc.can_undo())
            .clicked()
        {
            app.undo();
        }

        if ui
            .button_with_enable("↻", is_now && app.doc.can_redo())
            .clicked()
        {
            app.redo();
        }

        ui.separator();

        ui.menu_button("Snapshot", |ui| {
            ui.label("Mark the document as it is now, to find this version in the history");
            let id = ui.id().with("snapshot");
            let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            ui.text_edit_singleline(&mut text);
            if ui
                .button_with_enable("Add", is_now && !text.is_empty())
                .clicked()
            {
                app.add_snapshot(&text);
                text.clear();
                ui.close_menu();
            }
            ui.data_mut(|d| d.insert_temp(id, text));
        });

        ui.spacing();

        if ui.button("🔅").clicked() {
            if ui.visuals().dark_mode {
                ui.ctx().set_visuals(egui::Visuals::light());
            } else {
                ui.ctx().set_visuals(egui::Visuals::dark());
            }
        }

        extra(ui);
        document_status(app, ui);
        for person in &app.people {
            ui.colored_label(person_color(person), "👤")
                .on_hover_text(person_name(person));
        }
    });

    let mut closed = None;
    for (i, message) in app.ui.messages.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            if ui.button("✖").clicked() {
                closed = Some(i);
            }
            ui.colored_label(ui.visuals().warn_fg_color, message);
        });
    }
    if let Some(i) = closed {
        app.ui.messages.remove(i);
    }

    let unclear = app.doc.unclear();
    if unclear > 0 {
        match ask_about_unclear(ui, unclear) {
            Some(true) => app.edit_document(DocHandle::send_again),
            Some(false) => app.edit_document(DocHandle::discard_unclear),
            None => {}
        }
    }

    if app.ui.show_connect_dialog {
        connect_dialog(app, ui);
    }
    login_dialog(app, ui.ctx());
}

/// Returns whether to send the changes again, once the user has decided
fn ask_about_unclear(ui: &mut Ui, count: usize) -> Option<bool> {
    let what = match count {
        1 => "a change was".to_string(),
        _ => format!("{count} changes were"),
    };
    let text = format!(
        "The connection was lost while {what} sent, and the server has removed old history since then. So it is not \
         known whether it has what you did. If something is in the document twice now, discard yours."
    );
    let mut result = None;
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(ui.visuals().warn_fg_color, text);
        if ui.button("Send again").clicked() {
            result = Some(true);
        }
        if ui.button("Discard").clicked() {
            result = Some(false);
        }
    });
    result
}

fn connect_dialog(app: &mut Application, ui: &mut Ui) {
    let modal = Modal::new(Id::new("Connect")).show(ui.ctx(), |ui| {
        ui.set_width(320.0);
        ui.heading("Document on a server");
        ui.label("Address");
        ui.add(TextEdit::singleline(&mut app.ui.address).desired_width(f32::INFINITY))
            .on_hover_text("Such as binc://host/folder/name.binc");
        ui.label("Token");
        ui.add(
            TextEdit::singleline(&mut app.ui.token)
                .password(true)
                .desired_width(f32::INFINITY),
        )
        .on_hover_text("Leave this empty if the server doesn't need one, or if you log in there");
        ui.label("Your name");
        ui.add(TextEdit::singleline(&mut app.ui.user_name).desired_width(f32::INFINITY))
            .on_hover_text("Others who have the document open see it, unless you log in there");
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let open = ui.button("Open").clicked();
            let upload = ui
                .button("Upload this document")
                .on_hover_text("Put a copy of the current document at this address, and open it")
                .clicked();
            if open || upload {
                // Any error is shown above the document
                app.ui.show_connect_dialog = false;
                app.connect_or_report(ui.ctx(), upload);
            }
            if ui.button("Cancel").clicked() {
                app.ui.show_connect_dialog = false;
            }
        });
    });
    if modal.should_close() {
        app.ui.show_connect_dialog = false;
    }
}

pub fn person_name(person: &Presence) -> &str {
    match person.name.as_str() {
        "" => "Someone",
        name => name,
    }
}

/// A color for each person, which is the same everywhere
pub fn person_color(person: &Presence) -> egui::Color32 {
    let hash = person.name.bytes().fold(7u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte.into())
    });
    egui::ecolor::Hsva::new((hash % 360) as f32 / 360.0, 0.7, 0.8, 1.0).into()
}

/// Where the document is, and a dot if it has unsaved changes
fn document_status(app: &mut Application, ui: &mut Ui) {
    let (text, status) = match app.doc.location() {
        Location::Memory => ("Not saved".to_string(), None),
        Location::File(path) => {
            let name = path.file_name().unwrap_or(path.as_os_str());
            (name.to_string_lossy().into_owned(), None)
        }
        Location::Server {
            url,
            status,
            pending,
        } => (url, Some((status, pending))),
    };
    let dot = match app.doc.has_unsaved_changes() {
        true => " •",
        false => "",
    };
    let address = text.clone();
    ui.weak(format!("{text}{dot}"));
    let Some((status, pending)) = status else {
        return;
    };
    let (text, reason) = match status {
        ServerStatus::Live => return,
        ServerStatus::Opening => {
            ui.weak("Opening…");
            return;
        }
        ServerStatus::Offline(reason) if pending > 0 => {
            (format!("Offline, {pending} changes to send"), reason)
        }
        ServerStatus::Offline(reason) => ("Offline".to_string(), reason),
        ServerStatus::Failed(reason) => (format!("Can't be opened: {reason}"), reason),
        ServerStatus::LoginNeeded(info) => {
            let text = match pending {
                0 => "You are not logged in".to_string(),
                _ => format!("You are not logged in, {pending} changes to send"),
            };
            ui.colored_label(ui.visuals().warn_fg_color, text);
            if ui.button("Log in…").clicked() {
                app.login.ask(address, *info, false);
            }
            return;
        }
    };
    ui.colored_label(ui.visuals().warn_fg_color, text)
        .on_hover_text(reason);
    if ui.button("Try again").clicked() {
        app.doc.retry();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::node_id::NodeId;
    use binc_repo::Keep;

    /// 1 and 2 in the root, and 3 in 1
    fn setup_app() -> Application {
        let mut app = Application::empty();
        app.doc
            .transact(|tx| {
                let first = tx.add_node("", NodeId::ROOT_NODE)?;
                tx.add_node("", NodeId::ROOT_NODE)?;
                tx.add_node("", first)
            })
            .unwrap();
        app.refresh();
        app
    }

    #[test]
    fn test_move_to_gap() {
        // Dropping node 1 in each gap between the children 1, 2, 3
        for (gap, expected) in [
            (0, [1, 2, 3]),
            (1, [1, 2, 3]),
            (2, [2, 1, 3]),
            (3, [2, 3, 1]),
        ] {
            let mut app = Application::new(); // has three nodes
            app.move_node(&NodeId::new(1), &NodeId::ROOT_NODE, gap);
            assert_eq!(&app.view.root().children, &expected.map(NodeId::new));
        }
    }

    /// The text on the screen after drawing the toolbar, history, tree and columns without a window
    fn draw(app: &mut Application) -> String {
        fn collect(shape: &egui::Shape, text: &mut String) {
            match shape {
                egui::Shape::Text(t) => {
                    text.push_str(t.galley.text());
                    text.push('\n');
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, text)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut text = String::new();
        // Some widgets only appear in the second frame
        for _ in 0..2 {
            let size = egui::vec2(1600.0, 1200.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
                    create_toolbar(app, ui, |_| {});
                });
                egui::TopBottomPanel::bottom("history")
                    .exact_height(400.0)
                    .show(ctx, |ui| {
                        crate::history::History::new().create_history(ui, app, &mut |_| {});
                    });
                egui::SidePanel::right("comments").show(ctx, |ui| {
                    if let Some(node) = app.ui.selected_node {
                        crate::comments::show_comments(ui, app, node, &mut |_| {});
                    }
                });
                egui::CentralPanel::default().show(ctx, |ui| {
                    crate::tree::NodeTree::new().create_tree(ui, app, &mut |_| {});
                    crate::column::Columns::new().create_columns(ui, app, &mut |_| {});
                });
            });
            text.clear();
            output
                .shapes
                .iter()
                .for_each(|s| collect(&s.shape, &mut text));
        }
        text
    }

    #[test]
    fn shows_the_document() {
        let folder = std::env::temp_dir().join(format!("binc-gui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut app = Application::new();
        let text = draw(&mut app);
        assert!(
            text.contains("0: First") && text.contains("Not saved •"),
            "{text}"
        );

        app.doc.save_as(folder.join("a.binc")).unwrap();
        let text = draw(&mut app);
        assert!(text.contains("a.binc") && !text.contains('•'), "{text}");

        // Not through the application, so only the event tells that something changed
        app.doc
            .clone()
            .transact(|tx| tx.set_name(NodeId::new(1), "Renamed"))
            .unwrap();
        let text = draw(&mut app);
        assert!(
            text.contains("0: Renamed") && text.contains("a.binc •"),
            "{text}"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn document_types() {
        let mut app = Application::new().with_document_type("urn:a");
        assert_eq!(app.view.document_type(), Some("urn:a"));
        app.new_document();
        assert_eq!(app.view.document_type(), Some("urn:a"));
        assert!(app.ui.messages.is_empty());

        let other = |kind: Option<&str>| {
            let doc = Repo::new().create();
            let set = |tx: &mut binc::transaction::Transaction| match kind {
                Some(kind) => tx.set_string(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE, kind),
                None => Ok(()),
            };
            doc.transact(set).unwrap();
            doc
        };
        app.set_document(other(None));
        assert_eq!(app.view.document_type(), None);
        assert!(app.ui.messages.is_empty());
        app.set_document(other(Some("urn:b")));
        app.refresh();
        assert_eq!(app.ui.messages.len(), 1);
        // The explorer is for all of them
        let mut explorer = Application::new();
        assert_eq!(explorer.view.document_type(), None);
        explorer.set_document(other(Some("urn:b")));
        assert!(explorer.ui.messages.is_empty());
    }

    #[test]
    fn symbols_are_in_the_font() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let font = egui::TextStyle::Body.resolve(&ctx.style());
        assert!(ctx.fonts(|f| f.has_glyphs(&font, "➡👤💬↺↻•…“”×")));
    }

    #[test]
    fn unclear_changes_are_asked_about() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0));
        let frame = |events: Vec<egui::Event>| {
            let mut answer = None;
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| answer = ask_about_unclear(ui, 2));
            });
            (answer, output.shapes)
        };
        for (label, expected) in [("Send again", true), ("Discard", false)] {
            let (answer, _) = frame(vec![]);
            assert_eq!(answer, None);
            let (_, shapes) = frame(vec![]);
            let button = shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            });
            let button = button.unwrap();
            assert!(screen.contains_rect(button), "{button:?}");
            let click = |pressed| egui::Event::PointerButton {
                pos: button.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![egui::Event::PointerMoved(button.center())]);
            frame(vec![click(true)]);
            assert_eq!(frame(vec![click(false)]).0, Some(expected));
        }
    }

    #[test]
    fn removed_history_is_one_entry() {
        let mut app = setup_app();
        let name = "kept".to_string();
        let end = app.log().last().and_then(|entry| entry.range.clone());
        app.edit(Operation::SetName {
            node: NodeId::new(1),
            name,
        });
        let keep = Keep::After(end.unwrap().end);
        let result = app.edit_document(|doc| doc.compact(keep)).unwrap();
        assert!(result.is_some());
        let text = draw(&mut app);
        assert!(text.contains("Earlier history was removed"), "{text}");
        assert!(text.contains("Named node 1 “kept”"), "{text}");
        assert_eq!(app.log().len(), 2);
    }

    #[test]
    fn earlier_states_can_be_seen_but_not_edited() {
        let mut app = setup_app();
        let rename = |app: &mut Application, name: &str| {
            app.edit(Operation::SetName {
                node: NodeId::new(1),
                name: name.to_string(),
            });
        };
        rename(&mut app, "before");
        app.add_snapshot("a version");
        rename(&mut app, "after");
        app.remove_node(&NodeId::new(2));
        let text = draw(&mut app);
        assert!(
            text.contains("Snapshot “a version”") && text.contains("Removed node 2"),
            "{text}"
        );
        assert!(!text.contains("Back to now"), "{text}");

        let named = app.log()[1].range.clone().unwrap().end;
        app.process_action(GuiAction::ShowRevision { revision: named });
        let text = draw(&mut app);
        assert!(
            text.contains("0: before") && text.contains("1: ID2"),
            "{text}"
        );
        assert!(text.contains("name: nothing ➡ before"), "{text}");
        assert!(text.contains("Changes in this transaction"), "{text}");
        assert!(!text.contains("+ node 2"), "{text}");
        // For a snapshot, everything since the one before it
        let revision = app.snapshots()[0].range.clone().unwrap().end;
        app.process_action(GuiAction::ShowRevision { revision });
        let text = draw(&mut app);
        assert!(
            text.contains("+ node 2") && text.contains("Changes since the snapshot before it"),
            "{text}"
        );
        app.compare_with_now(true);
        let text = draw(&mut app);
        assert!(text.contains("name: before ➡ after"), "{text}");
        assert!(
            text.contains("- node 2") && text.contains("Back to now"),
            "{text}"
        );

        let count = app.doc.history(usize::MAX).done.len();
        rename(&mut app, "never");
        app.undo();
        app.add_child(&NodeId::ROOT_NODE, 0);
        app.move_node(&NodeId::new(1), &NodeId::ROOT_NODE, 2);
        app.remove_node(&NodeId::new(1));
        app.add_snapshot("never");
        assert_eq!(app.doc.history(usize::MAX).done.len(), count);
        // Others can go on, and that is not shown yet
        let doc = app.doc.clone();
        doc.transact(|tx| tx.set_name(NodeId::new(1), "later"))
            .unwrap();
        assert!(draw(&mut app).contains("0: before"));

        app.process_action(GuiAction::ShowRevision { revision: 0 });
        assert!(app.view.root().children.is_empty());
        draw(&mut app);
        app.process_action(GuiAction::ShowNow);
        let text = draw(&mut app);
        assert!(
            text.contains("0: later") && !text.contains("Back to now"),
            "{text}"
        );
    }

    #[test]
    fn comments() {
        let mut app = setup_app();
        app.ui.user_name = "ann".to_string();
        let node = NodeId::new(1);
        app.select_node(Some(node));
        let send = |app: &mut Application, target, text: &str| {
            app.ui.drafts.set(target, text.to_string());
            app.process_action(GuiAction::SendComment { target });
            assert_eq!(app.ui.drafts.get(target), None);
        };
        send(&mut app, Target::New(node), " Milk?\n");
        let first = CommentId::new(1);
        send(&mut app, Target::Answer(first), "Oat");
        app.ui.user_name = "bob".to_string();
        send(&mut app, Target::Answer(CommentId::new(2)), "Good");
        send(&mut app, Target::Edit(first), "Milk or tea?");
        let text = draw(&mut app);
        for expected in ["Milk or tea?", "edited", "Oat", "Good", "💬3"] {
            assert!(text.contains(expected), "no {expected} in {text}");
        }
        // Only one of them is from this user
        assert_eq!(text.matches("Edit\n").count(), 1, "{text}");
        assert!(text.contains("Commented on node 1: “Milk?”"), "{text}");

        app.process_action(GuiAction::RemoveComment {
            id: CommentId::new(2),
        });
        let text = draw(&mut app);
        assert!(
            text.contains("This comment was removed") && text.contains("💬2"),
            "{text}"
        );
        // The answers are settled as well
        app.process_action(GuiAction::ResolveComment {
            id: first,
            is_resolved: true,
        });
        let text = draw(&mut app);
        assert!(
            text.contains("Show resolved") && !text.contains("Good\n") && !text.contains('💬'),
            "{text}"
        );
        app.undo();
        assert!(draw(&mut app).contains("Good\n"));

        // An earlier state can't be changed, and a text that can't be sent is not lost
        app.show_revision(app.log()[0].range.clone().unwrap().end);
        let target = Target::New(node);
        app.ui.drafts.set(target, "later".to_string());
        app.process_action(GuiAction::SendComment { target });
        app.show_now();
        assert_eq!(app.view.nodes().comments().count(), 3);
        app.remove_node(&node);
        app.process_action(GuiAction::SendComment { target });
        assert_eq!(app.ui.messages.len(), 1);
        assert_eq!(app.ui.drafts.get(target), Some("later"));
        draw(&mut app);
        app.set_document(Repo::new().create());
        assert_eq!(app.ui.drafts.get(target), None);
    }

    #[test]
    fn saving_adds_a_snapshot_if_something_has_changed() {
        let mut app = setup_app();
        let folder = std::env::temp_dir().join(format!("binc-gui-save-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        app.doc.save_as(folder.join("a.binc")).unwrap();
        let ctx = egui::Context::default();
        app.save(&ctx);
        app.save(&ctx);
        app.refresh();
        assert_eq!(app.snapshots().len(), 1);
        app.undo();
        app.save(&ctx);
        app.refresh();
        assert_eq!(app.snapshots().len(), 2);
        assert!(app.doc.can_redo() && !app.doc.has_unsaved_changes());
        assert!(app.ui.messages.is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn selecting_does_not_change_the_document() {
        let mut app = setup_app();
        let before = app.doc.history(usize::MAX).done.len();
        app.select_node(Some(NodeId::new(1)));
        assert_eq!(app.doc.history(usize::MAX).done.len(), before);
    }

    #[test]
    fn undo_clears_the_selection_of_a_node_that_is_gone() {
        let mut app = setup_app();
        app.add_child(&NodeId::ROOT_NODE, 0);
        app.select_node(Some(NodeId::new(4)));
        app.undo();
        assert_eq!(app.ui.selected_node, None);
    }

    #[test]
    fn test_select_next() {
        let mut app = setup_app();
        app.select_node(Some(NodeId::ROOT_NODE));
        app.select_next_in_tree();
        assert_eq!(app.ui.selected_node, Some(NodeId::new(1)));
    }

    #[test]
    fn test_select_previous() {
        let mut app = setup_app();
        app.select_node(Some(NodeId::new(2)));
        app.select_previous_in_tree();
        assert_eq!(app.ui.selected_node, Some(NodeId::new(1)));
    }

    #[test]
    fn test_select_parent() {
        let mut app = setup_app();
        app.select_node(Some(NodeId::new(1)));
        app.select_parent();
        assert_eq!(app.ui.selected_node, Some(NodeId::ROOT_NODE));
        app.select_node(Some(NodeId::new(3)));
        app.select_parent();
        assert_eq!(app.ui.selected_node, Some(NodeId::new(1)));
    }

    #[test]
    fn test_select_first_child() {
        let mut app = setup_app();
        app.select_node(Some(NodeId::ROOT_NODE));
        app.select_first_child();
        assert_eq!(app.ui.selected_node, Some(NodeId::new(1)));
    }

    #[test]
    fn test_select_impossible() {
        let mut app = setup_app();
        let ids = vec![
            None,
            Some(NodeId::ROOT_NODE),
            Some(NodeId::new(1)),
            Some(NodeId::new(2)),
            Some(NodeId::new(3)),
        ];

        for id in ids {
            app.select_node(id);
            app.select_previous_in_tree();
            app.select_node(id);
            app.select_next_in_tree();
            app.select_node(id);
            app.select_parent();
            app.select_node(id);
            app.select_first_child();
        }
    }

    #[test]
    fn two_applications_edit_one_document() {
        let folder = std::env::temp_dir().join(format!("binc-gui-server-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let address = ([127, 0, 0, 1], 0).into();
        let server = binc_server::start(binc_server::Config::new(&folder, address)).unwrap();

        let ctx = egui::Context::default();
        let mut first = Application::new();
        first.ui.address = format!("binc://{}/a.binc", server.address);
        first.connect(&ctx, true).unwrap();
        let mut second = Application::new();
        second.ui.address = first.ui.address.clone();
        second.connect(&ctx, false).unwrap();
        let wait = |app: &Application| app.doc.wait(std::time::Duration::from_secs(20)).unwrap();
        wait(&first);
        wait(&second);
        assert!(draw(&mut second).contains("2: Third"));

        // The id of the new node is temporary at first, but it stays selected
        first.add_child(&NodeId::ROOT_NODE, 0);
        let new = first.get_first_child(NodeId::ROOT_NODE).unwrap();
        first.select_node(Some(new));
        wait(&first);
        draw(&mut first);
        assert_eq!(first.ui.selected_node, Some(NodeId::new(4)));
        first.edit(Operation::SetName {
            node: new,
            name: "New".to_string(),
        });
        first.move_node(&new, &NodeId::ROOT_NODE, 2);
        // What is written for a new comment stays there when that gets its real id
        let target = Target::New(new);
        first.ui.drafts.set(target, "A question".to_string());
        first.send_comment(target);
        let nodes = first.view.nodes();
        let comment = nodes.comments_on(new).next().unwrap().id;
        assert_ne!(comment, CommentId::new(1));
        let target = Target::Answer(comment);
        first.ui.drafts.set(target, "An answer".to_string());
        wait(&first);
        first.refresh();
        let target = Target::Answer(CommentId::new(1));
        assert_eq!(first.ui.drafts.get(target), Some("An answer"));
        first.send_comment(target);
        wait(&first);

        let start = std::time::Instant::now();
        while !draw(&mut second).contains("1: New") {
            assert!(start.elapsed().as_secs() < 20);
        }
        while !draw(&mut second).contains("💬2") {
            assert!(start.elapsed().as_secs() < 20);
        }
        let text = draw(&mut second);
        assert!(!text.contains("Offline") && !text.contains('•'), "{text}");

        // One mark in the toolbar and one in the tree. The columns have no space for this node here.
        first.ui.user_name = "ann".to_string();
        while draw(&mut second).matches('👤').count() != 2 || second.people()[0].name != "ann" {
            draw(&mut first);
            assert!(start.elapsed().as_secs() < 20);
        }
        assert_eq!(second.people_at(NodeId::new(4)).count(), 1);
        drop(server);
        while !draw(&mut second).contains("Offline") {
            assert!(start.elapsed().as_secs() < 20);
        }
        second.remove_node(&NodeId::new(1));
        assert!(draw(&mut second).contains("Offline, 1 changes to send"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
