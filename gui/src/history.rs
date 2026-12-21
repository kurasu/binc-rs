use crate::app::GuiAction;
use binc_repo::View;
use eframe::egui::Ui;

pub struct History {
    pub show_history: bool,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub fn new() -> Self {
        Self {
            show_history: false,
        }
    }

    pub fn create_history(&self, ui: &mut Ui, view: &View, _on_action: &mut impl FnMut(GuiAction)) {
        let (done, undone) = view.operations().split_at(view.revision());

        if !undone.is_empty() {
            undone.iter().rev().take(30).for_each(|change| {
                ui.weak(change.to_string());
            });
            ui.separator();
        }

        done.iter().rev().take(100).for_each(|change| {
            ui.label(change.to_string());
        });
    }
}
