#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release
#![allow(rustdoc::missing_crate_level_docs)]

use binc::node_id::NodeId;
use binc::node_store::Node;
use bincgui::app::{Application, GuiAction, create_toolbar};
use eframe::egui::{ComboBox, Ui};
use eframe::{App, CreationContext, Storage, egui};
use std::path::PathBuf;

/// Only a name for the kind of document (SP7), not something to load
const DOCUMENT_TYPE: &str = "https://github.com/kurasu/binc-rs#notes";

fn main() -> eframe::Result {
    env_logger::init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Notes",
        options,
        Box::new(|cc| Ok(NotesApp::new_or_from_storage(cc))),
    )
}

struct NotesApp {
    application: Application,
}

impl NotesApp {
    fn new_or_from_storage(cc: &CreationContext) -> Box<dyn App> {
        if let Some(storage) = cc.storage
            && let Some(path) = storage.get_string("document_path")
        {
            let mut app = NotesApp::new();
            app.application.open_path(PathBuf::from(path));
            return Box::new(app);
        }
        Box::new(NotesApp::new())
    }

    fn new() -> Self {
        let mut application = Application::empty()
            .with_storage("Notes")
            .with_document_type(DOCUMENT_TYPE);
        let list = application
            .doc()
            .transact(|tx| {
                let list = tx.add_node("list", NodeId::ROOT_NODE)?;
                tx.set_name(list, "My List")?;
                let task = tx.add_node("task", list)?;
                tx.set_name(task, "start")?;
                Ok(list)
            })
            .expect("the example is valid");

        application.refresh();
        application.ui.root = list;
        Self { application }
    }

    fn child_nodes(&self, ui: &mut Ui, node: &Node) {
        for n in &node.children {
            self.node(ui, self.get_node(*n));
        }
    }

    fn get_name(&self, id: NodeId) -> &str {
        self.get_node(id).get_name().unwrap_or("?")
    }

    fn get_node(&self, id: NodeId) -> &Node {
        self.application.get(id).expect("Node not found")
    }

    fn node(&self, ui: &mut Ui, node: &Node) {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.application.is_node_expanded(node.id), "");
                let label = match node.get_name() {
                    Some(name) => name.to_string(),
                    None => format!("ID{}", node.id),
                };
                ui.label(label);
            });

            /*if !node.children.is_empty() && self.application.is_node_expanded(node.id) {
                ui.indent(node.id, |ui| {
                    self.child_nodes(ui, node);
                });
            }*/
        });
    }

    fn get_lists(&self) -> Vec<NodeId> {
        // None if no list was ever added, and then nothing matches
        let list_type = self.application.view().nodes().type_names.get_index("list");

        let mut lists = self
            .application
            .get(NodeId::ROOT_NODE)
            .unwrap()
            .children
            .clone();

        lists.retain(|id| {
            let type_id = self.application.get(*id).expect("Must exist").type_id;
            type_id.is_some() && type_id == list_type
        });
        lists
    }

    fn perform_action(&mut self, action: GuiAction) {
        self.application.process_action(action)
    }
}

impl eframe::App for NotesApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let frame = egui::Frame::default()
            .inner_margin(8.0)
            .fill(ctx.style().visuals.panel_fill);
        egui::TopBottomPanel::top("toolbar")
            .frame(frame)
            .show(ctx, |ui| {
                create_toolbar(&mut self.application, ui, |_ui| {});
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            let _root = self.application.root();

            let f = egui::Frame::default()
                .inner_margin(16.0)
                .fill(ctx.style().visuals.panel_fill)
                .shadow(ctx.style().visuals.window_shadow)
                .stroke(ctx.style().visuals.widgets.noninteractive.bg_stroke);

            let lists = self.get_lists().clone();
            let root = self.application.ui.root;

            ui.vertical_centered(|ui| {
                f.show(ui, |ui| {
                    let label = self.get_name(root);
                    ComboBox::new("lists-combo", "")
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            for list in lists {
                                if ui
                                    .selectable_label(list == root, self.get_name(list))
                                    .clicked()
                                {
                                    self.perform_action(GuiAction::SetRootNode { node: list })
                                }
                            }
                            if ui.label("+ new list").clicked() {
                                // Create new list
                            }
                        });

                    self.child_nodes(ui, self.get_node(root));
                })
            });
        });
    }

    fn save(&mut self, storage: &mut dyn Storage) {
        if let Some(address) = self.application.address() {
            storage.set_string("document_path", address);
        }
    }
}
