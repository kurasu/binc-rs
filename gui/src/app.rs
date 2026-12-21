use crate::importer::{IMPORTERS, Import, Importer};
use crate::persistent_client::PersistentClient;
use binc::document::Document;
use binc::error::{Error, Problem};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::operation::{Operation, TransactionInfo};
use binc::repair::repair;
use eframe::egui;
use eframe::egui::{Id, Modal, Ui};
use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    host_address: String,
    show_connect_dialog: bool,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            root: NodeId::ROOT_NODE,
            selected_node: None,
            selected_node_name: String::new(),
            expanded_nodes: HashSet::new(),
            is_editing: false,
            host_address: "".to_string(),
            show_connect_dialog: false,
        }
    }
}

pub struct Application {
    pub document: Document,
    pub ui: UiState,
    pub document_path: Option<PathBuf>,
    client: Option<PersistentClient>,
    last_update: SystemTime,
}

impl Application {
    pub fn root(&self) -> &Node {
        self.document
            .nodes
            .get(self.ui.root)
            .expect("Root node should exist")
    }

    pub fn new_with_document(document: Document) -> Application {
        let mut application = Application::new();
        application.set_document(document);
        application
    }

    pub(crate) fn connect_to_url(&mut self, url: &str) {
        let result = PersistentClient::connect_to_document(url);
        if let Ok((client, document)) = result {
            self.set_document(document);
            self.client = Some(client);
        } else if let Err(error) = result {
            let text = format!("Failed to connect to host\n\n{}", error);
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Error")
                .set_description(text)
                .show();
        }
    }

    /// Exchange changes with the server every few seconds, if there is one
    pub(crate) fn sync(&mut self) {
        let now = SystemTime::now();
        let elapsed = now.duration_since(self.last_update).unwrap();

        if elapsed.as_secs() < 5 {
            return;
        }

        if let Some(client) = &mut self.client {
            let result = client.sync(&mut self.document);

            if let Err(error) = result {
                log::error!("Failed to sync with the server\n\n{}", error);
            }
            self.check_nodes();
        }

        self.last_update = now;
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
        self.document.nodes.get(self.ui.selected_node?)
    }
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

impl Application {
    pub fn new() -> Application {
        Application {
            document: new_document(),
            ui: UiState::default(),
            document_path: None,
            client: None,
            last_update: SystemTime::now(),
        }
    }

    pub fn set_document(&mut self, document: Document) {
        self.document = document;
        self.document_path = None;
        self.client = None;
        self.ui.root = NodeId::ROOT_NODE;
        self.select_node(None);
    }

    /// Open a file, and show an error if that fails
    pub fn open_path(&mut self, path: PathBuf) {
        match load_document(&path) {
            Ok(opened) => {
                self.set_document(opened.document);
                if let Some(message) = &opened.message {
                    show_warning(message);
                }
                if opened.can_overwrite {
                    self.document_path = Some(path);
                }
            }
            Err(error) => show_error::<()>(Err(error), "Failed to open document"),
        }
    }

    /// Save to a known path, or ask for one
    fn save(&mut self, path: Option<PathBuf>) {
        match save_document(&mut self.document, path) {
            Ok(Some(path)) => self.document_path = Some(path),
            Ok(None) => {}
            Err(error) => show_error::<()>(Err(error), "Failed to save document"),
        }
    }

    pub fn select_node(&mut self, node_id: Option<NodeId>) {
        self.ui.selected_node = node_id.filter(|id| self.node_exists(*id));
        let name = self
            .ui
            .selected_node
            .and_then(|id| self.document.string_attribute(id, "name"));
        self.ui.selected_node_name = name.unwrap_or("").to_string();
    }

    fn edit(&mut self, operation: Operation) {
        let result = self.document.apply(operation);
        show_error(result, "The change was not possible");
        self.check_nodes();
    }

    pub fn undo(&mut self) {
        self.document.undo();
        self.check_nodes();
    }

    pub fn redo(&mut self) {
        self.document.redo();
        self.check_nodes();
    }

    /// Nodes that the UI refers to may be gone after a change
    fn check_nodes(&mut self) {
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
        self.edit(Operation::AddNode {
            id: self.document.nodes.next_node_id(),
            node_type: 0,
            parent: *parent_id,
            index_in_parent: insertion_index,
        });
    }

    /// `insertion_index` is a gap between the current children, such as where a node was dropped.
    /// The operation wants the final position, which is one less if the node leaves an earlier place
    /// in the same parent.
    pub fn move_node(&mut self, node_id: &NodeId, new_parent_id: &NodeId, insertion_index: usize) {
        let siblings = self.get(*new_parent_id).map(|parent| &parent.children);
        let old_index = siblings.and_then(|s| s.iter().position(|id| id == node_id));
        let index_in_new_parent = match old_index {
            Some(old_index) if old_index < insertion_index => insertion_index - 1,
            _ => insertion_index,
        };
        self.edit(Operation::MoveNode {
            id: *node_id,
            new_parent: *new_parent_id,
            index_in_new_parent,
        });
    }

    pub fn remove_node(&mut self, node_id: &NodeId) {
        self.edit(Operation::RemoveNode { id: *node_id });
        self.select_node(None);
    }

    fn node_exists(&self, id: NodeId) -> bool {
        self.document.nodes.exists(id)
    }

    pub fn get_author() -> String {
        whoami::username()
    }

    pub fn commit(&mut self, message: &str) {
        if !message.is_empty() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let result = self.document.add_label(TransactionInfo {
                author: Self::get_author(),
                message: message.to_string(),
                time: now.map_or(0, |t| t.as_millis() as u64),
                id: None,
            });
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
        self.document.nodes.get(node_id)
    }

    pub fn toggle_editing(&mut self) {
        self.ui.is_editing = !self.ui.is_editing;
    }
}

pub fn create_toolbar(app: &mut Application, ui: &mut Ui, extra: impl FnOnce(&mut Ui)) {
    // HACK, find a better place for a timer
    app.sync();
    if app.client.is_some() {
        // Without this, nothing is sent or received while the user does nothing
        ui.ctx().request_repaint_after(Duration::from_secs(5));
    }

    ui.horizontal(|ui| {
        ui.menu_button("File", |ui| {
            if ui.button("New").clicked() {
                app.set_document(new_document());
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

            if ui
                .button_with_enable("Save", can_save(&app.document))
                .clicked()
            {
                app.save(app.document_path.clone());
            }
            if ui.button("Save as…").clicked() {
                app.save(None);
            }

            ui.separator();

            ui.menu_button("Import…", |ui| {
                for importer in IMPORTERS {
                    if ui.button(importer.get_name()).clicked() {
                        let result = import_document_from_file(&importer);
                        if let Ok(Some(result)) = result {
                            app.set_document(result);
                        } else {
                            show_error(result, "Failed to import document");
                        }
                    }
                }
            });
        });

        ui.separator();

        if ui
            .button_with_enable("↺", app.document.can_undo())
            .clicked()
        {
            app.undo();
        }

        if ui
            .button_with_enable("↻", app.document.can_redo())
            .clicked()
        {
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
    });

    if app.ui.show_connect_dialog {
        Modal::new(Id::new("Connect")).show(ui.ctx(), |ui| {
            ui.set_width(200.0);
            ui.heading("Connect to host");

            ui.text_edit_singleline(&mut app.ui.host_address)
                .on_hover_text("Host address");
            ui.add_space(8.0);
            if ui.button("Connect").clicked() {
                let url = app.ui.host_address.clone();
                app.connect_to_url(&url);
                app.ui.show_connect_dialog = false;
            }
        });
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

fn show_warning(text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Warning")
        .set_description(text)
        .show();
}

/// A document from a file that may have had problems
struct Opened {
    document: Document,
    /// What the user should know about the file
    message: Option<String>,
    /// False if saving over the file could lose something
    can_overwrite: bool,
}

fn load_document(path: &Path) -> Result<Opened, Error> {
    let loaded = Document::load(&mut File::open(path)?)?;
    let Some(problem) = loaded.problem else {
        return Ok(Opened {
            document: loaded.document,
            message: None,
            can_overwrite: true,
        });
    };

    if matches!(problem, Problem::Invalid { .. })
        && let Ok(repaired) = repair(&mut File::open(path)?)
    {
        let message = "This file is from an earlier version and has been converted. Save it as a new \
            file to keep the conversion.";
        return Ok(Opened {
            document: repaired.document,
            message: Some(message.to_string()),
            can_overwrite: false,
        });
    }

    let is_torn = problem == Problem::Torn;
    let message = match is_torn {
        true => {
            "The last change in this file was not completely saved and has been left out.".into()
        }
        false => format!(
            "This file has a problem: {problem}.\n\nYou see as much of it as could be read. Saving asks \
            for a new file, so that nothing is lost."
        ),
    };
    Ok(Opened {
        document: loaded.document,
        message: Some(message),
        can_overwrite: is_torn,
    })
}

pub fn import_document_from_file(importer: &Importer) -> Result<Option<Document>, Error> {
    let extensions = importer.file_extensions();
    let path = rfd::FileDialog::new()
        .add_filter(importer.get_name(), &extensions)
        .pick_file();

    if let Some(path) = path {
        let mut file = File::open(path)?;
        return Ok(Some(importer.import(&mut file)?));
    }

    Ok(None)
}

pub fn can_save(document: &Document) -> bool {
    document.num_operations() > 0
}

pub fn save_document(
    document: &mut Document,
    known_path: Option<PathBuf>,
) -> Result<Option<PathBuf>, Error> {
    if let Some(path) = known_path {
        let mut file = File::create(path.clone())?;
        document.write(&mut file)?;
        return Ok(Some(path));
    }

    let path = rfd::FileDialog::new()
        .add_filter("BINC files", &["binc"])
        .save_file();

    if let Some(path) = path {
        let mut file = File::create(path.clone())?;
        document.write(&mut file)?;
        return Ok(Some(path));
    }
    Ok(None)
}

pub fn new_document() -> Document {
    let mut document = Document::default();
    document
        .transact(|tx| {
            for name in ["First", "Second", "Third"] {
                let node = tx.add_node("", NodeId::ROOT_NODE)?;
                tx.set_name(node, name)?;
            }
            Ok(())
        })
        .expect("the example is valid");
    document
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::node_id::NodeId;

    /// 1 and 2 in the root, and 3 in 1
    fn setup_app() -> Application {
        let mut document = Document::default();
        document
            .transact(|tx| {
                let first = tx.add_node("", NodeId::ROOT_NODE)?;
                tx.add_node("", NodeId::ROOT_NODE)?;
                tx.add_node("", first)
            })
            .unwrap();
        Application::new_with_document(document)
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
            assert_eq!(app.document.find_roots(), &expected.map(NodeId::new));
        }
    }

    #[test]
    fn selecting_does_not_change_the_document() {
        let mut app = setup_app();
        let before = app.document.num_operations();
        app.select_node(Some(NodeId::new(1)));
        assert_eq!(app.document.num_operations(), before);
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
}
