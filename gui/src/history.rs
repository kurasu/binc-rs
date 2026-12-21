use crate::app::GuiAction;
use binc_repo::DocHandle;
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

    pub fn create_history(
        &self,
        ui: &mut Ui,
        doc: &DocHandle,
        _on_action: &mut impl FnMut(GuiAction),
    ) {
        let binc_repo::History { done, undone } = doc.history(100);

        if !undone.is_empty() {
            undone.iter().take(30).rev().for_each(|change| {
                ui.weak(change.to_string());
            });
            ui.separator();
        }

        done.iter().rev().for_each(|change| {
            ui.label(change.to_string());
        });
    }
}
