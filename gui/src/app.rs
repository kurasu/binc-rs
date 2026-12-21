use crate::importer::{IMPORTERS, Import, Importer};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::operation::{Operation, TransactionInfo};
use binc_repo::{DocHandle, Error, Event, Location, Repo, ServerStatus, View};
use eframe::egui;
use eframe::egui::{Id, Modal, TextEdit, Ui};
use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{SystemTime, UNIX_EPOCH};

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
    Commit {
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
}

#[derive(Debug)]
pub struct UiState {
    pub root: NodeId,
    pub selected_node: Option<NodeId>,
    pub selected_node_name: String,
    expanded_nodes: HashSet<NodeId>,
    pub is_editing: bool,
    address: String,
    token: String,
    show_connect_dialog: bool,
    /// What the user should know, until it is closed
    messages: Vec<String>,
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
            show_connect_dialog: false,
            messages: vec![],
        }
    }
}

pub struct Application {
    repo: Repo,
    doc: DocHandle,
    /// The document as it is shown now. See `edit_document`.
    view: View,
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

    /// Open the document at the address in the dialog, after putting the current one there if `upload` is set
    fn connect(&mut self, upload: bool) -> Result<(), Error> {
        self.repo.set_token(&self.ui.token);
        let url = self.ui.address.trim().to_string();
        if upload {
            self.doc.upload(&url)?;
        }
        self.open(url)
    }

    /// Show changes that were not made through `edit_document`
    pub fn refresh(&mut self) {
        self.view = self.doc.view();
        self.check_nodes();
    }

    /// All changes go through here, because the document would be copied if the old view was kept
    fn edit_document<R>(&mut self, edit: impl FnOnce(&DocHandle) -> R) -> R {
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
        let events: Vec<Event> = self.events.try_iter().collect();
        if events.contains(&Event::Changed) {
            self.refresh();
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
            GuiAction::Commit { message } => self.commit(&message),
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
        let repo = Repo::new();
        let doc = repo.create();
        Application {
            repo,
            view: doc.view(),
            events: doc.subscribe(),
            is_connected: false,
            doc,
            ui: UiState::default(),
        }
    }

    /// Keep documents of servers in the folder of the application, for working without a connection
    #[must_use]
    pub fn with_storage(mut self, name: &str) -> Application {
        if let Some(folder) = eframe::storage_dir(name) {
            self.repo = self.repo.with_storage(folder.join("documents"));
        }
        self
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
        self.doc = doc;
        self.ui.root = NodeId::ROOT_NODE;
        self.ui.expanded_nodes.clear();
        self.select_node(None);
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
    }

    /// Open a file or a document on a server, and show an error if that fails
    pub fn open_path(&mut self, path: PathBuf) {
        let result = self.open(&path);
        show_error(result, "Failed to open document");
    }

    fn open(&mut self, path: impl AsRef<Path>) -> Result<(), Error> {
        let doc = self.repo.open(path)?;
        if let Some(notice) = doc.notice() {
            self.ui.messages.push(notice.to_string());
        }
        self.set_document(doc);
        Ok(())
    }

    /// Save to the file that the document is from, or ask for one
    fn save(&mut self, ask: bool) {
        let result = if ask || !self.doc.can_save() {
            let path = rfd::FileDialog::new()
                .add_filter("BINC files", &["binc"])
                .save_file();
            match path {
                Some(path) => self.doc.save_as(path),
                None => return,
            }
        } else {
            self.doc.save()
        };
        show_error(result, "Failed to save document");
    }

    fn import(&mut self, importer: &Importer) -> Result<(), Error> {
        let extensions = importer.file_extensions();
        let path = rfd::FileDialog::new()
            .add_filter(importer.get_name(), &extensions)
            .pick_file();
        if let Some(path) = path {
            let doc = self.repo.create();
            importer.import(&mut File::open(path)?, &doc)?;
            self.set_document(doc);
        }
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
        let result = self.edit_document(|doc| doc.transact(|tx| tx.apply(operation)));
        show_error(result, "The change was not possible");
    }

    pub fn undo(&mut self) {
        self.edit_document(DocHandle::undo);
    }

    pub fn redo(&mut self) {
        self.edit_document(DocHandle::redo);
    }

    /// Nodes that the UI refers to may be gone after a change
    fn check_nodes(&mut self) {
        // A new node gets its real id when the server has confirmed it
        let view = &self.view;
        self.ui.selected_node = self.ui.selected_node.map(|id| view.resolve(id));
        self.ui.root = view.resolve(self.ui.root);
        let expanded = self.ui.expanded_nodes.drain();
        self.ui.expanded_nodes = expanded.map(|id| view.resolve(id)).collect();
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
        let add =
            |doc: &DocHandle| doc.transact(|tx| tx.insert_node("", *parent_id, insertion_index));
        let result = self.edit_document(add);
        show_error(result, "The change was not possible");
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
        self.edit(Operation::RemoveNode { id: *node_id });
        self.select_node(None);
    }

    fn node_exists(&self, id: NodeId) -> bool {
        self.view.nodes().exists(id)
    }

    pub fn get_author() -> String {
        whoami::username()
    }

    pub fn commit(&mut self, message: &str) {
        if !message.is_empty() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let info = TransactionInfo {
                author: Self::get_author(),
                message: message.to_string(),
                time: now.map_or(0, |t| t.as_millis() as u64),
                id: None,
            };
            let result = self.edit_document(|doc| doc.transact_with(info, |_| Ok(())));
            show_error(result, "Failed to commit");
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

pub fn create_toolbar(app: &mut Application, ui: &mut Ui, extra: impl FnOnce(&mut Ui)) {
    app.update(ui.ctx());

    ui.horizontal(|ui| {
        let is_on_server = matches!(app.doc.location(), Location::Server { .. });
        ui.menu_button("File", |ui| {
            if ui.button("New").clicked() {
                app.new_document();
            }
            if ui.button("Open…").clicked() {
                let path = rfd::FileDialog::new()
                    .add_filter("BINC files", &["binc"])
                    .pick_file();
                if let Some(path) = path {
                    app.open_path(path);
                }
            }
            if ui.button("Connect…").clicked() {
                app.ui.show_connect_dialog = true;
            }

            if ui.button_with_enable("Save", !is_on_server).clicked() {
                app.save(false);
            }
            if ui.button("Save as…").clicked() {
                app.save(true);
            }

            ui.separator();

            ui.menu_button("Import…", |ui| {
                for importer in IMPORTERS {
                    if ui.button(importer.get_name()).clicked() {
                        let result = app.import(&importer);
                        show_error(result, "Failed to import document");
                    }
                }
            });
        });

        ui.separator();

        if ui.button_with_enable("↺", app.doc.can_undo()).clicked() {
            app.undo();
        }

        if ui.button_with_enable("↻", app.doc.can_redo()).clicked() {
            app.redo();
        }

        ui.separator();

        if ui.button("Commit").clicked() {
            app.commit("");
        }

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

    if app.ui.show_connect_dialog {
        connect_dialog(app, ui);
    }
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
        .on_hover_text("Leave this empty if the server doesn't need one");
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let open = ui.button("Open").clicked();
            let upload = ui
                .button("Upload this document")
                .on_hover_text("Put a copy of the current document at this address, and open it")
                .clicked();
            if open || upload {
                match app.connect(upload) {
                    Ok(()) => app.ui.show_connect_dialog = false,
                    Err(error) => show_error::<()>(Err(error), "Failed to open the document"),
                }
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

pub fn show_error<T>(result: Result<T, Error>, description: &str) {
    if let Err(error) = result {
        let text = format!("{}\n\n{}", description, error);
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Error")
            .set_description(text)
            .show();
    }
}

/// Where the document is, and a dot if it has unsaved changes
fn document_status(app: &Application, ui: &mut Ui) {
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
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    create_toolbar(app, ui, |_| {});
                    crate::history::History::new().create_history(ui, app.doc(), &mut |_| {});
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

        let mut first = Application::new();
        first.ui.address = format!("binc://{}/a.binc", server.address);
        first.connect(true).unwrap();
        let mut second = Application::new();
        second.ui.address = first.ui.address.clone();
        second.connect(false).unwrap();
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
        wait(&first);

        let start = std::time::Instant::now();
        while !draw(&mut second).contains("1: New") {
            assert!(start.elapsed().as_secs() < 20);
        }
        let text = draw(&mut second);
        assert!(!text.contains("Offline") && !text.contains('•'), "{text}");
        drop(server);
        while !draw(&mut second).contains("Offline") {
            assert!(start.elapsed().as_secs() < 20);
        }
        second.remove_node(&NodeId::new(1));
        assert!(draw(&mut second).contains("Offline, 1 changes to send"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
