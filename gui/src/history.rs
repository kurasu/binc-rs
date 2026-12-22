use crate::app::{Application, GuiAction};
use binc_view::changes::{Kind, describe_difference, describe_entry};
use eframe::egui::{Color32, RichText, ScrollArea, Slider, TextStyle, Ui};

pub struct History {
    pub show_history: bool,
    only_snapshots: bool,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

fn color(kind: Kind) -> Color32 {
    match kind {
        Kind::Added => Color32::from_rgb(40, 150, 70),
        Kind::Removed => Color32::from_rgb(200, 60, 50),
        Kind::Changed => Color32::from_rgb(190, 130, 20),
    }
}

impl History {
    pub fn new() -> Self {
        Self {
            show_history: false,
            only_snapshots: false,
        }
    }

    /// The transactions, and what one of them changed. Clicking one shows the document as it was after it.
    pub fn create_history(
        &mut self,
        ui: &mut Ui,
        app: &mut Application,
        on_action: &mut impl FnMut(GuiAction),
    ) {
        let height = ui.text_style_height(&TextStyle::Body);
        if app.past().is_some() {
            Self::create_past(ui, app, on_action);
            ui.separator();
        }
        ui.checkbox(&mut self.only_snapshots, "Only snapshots");
        let log = match (app.past(), self.only_snapshots) {
            (Some(past), false) => &past.log,
            (Some(past), true) => &past.snapshots,
            (None, false) => app.log(),
            (None, true) => app.snapshots(),
        };
        let revision = app.past().map(|past| past.revision);
        ui.columns(if revision.is_some() { 2 } else { 1 }, |columns| {
            ScrollArea::vertical()
                .id_salt("log")
                .auto_shrink(false)
                .show_rows(&mut columns[0], height + 4.0, log.len(), |ui, rows| {
                    for entry in log.iter().rev().skip(rows.start).take(rows.len()) {
                        let end = entry.range.as_ref().map(|range| range.end);
                        let is_shown = end.is_some() && end == revision;
                        let mut text = RichText::new(describe_entry(app.view(), entry));
                        if entry.is_snapshot {
                            text = text.strong();
                        }
                        if entry.is_beginning {
                            text = text.weak();
                        }
                        if ui.selectable_label(is_shown, text).clicked()
                            && let Some(revision) = end
                        {
                            on_action(GuiAction::ShowRevision { revision });
                        }
                    }
                });
            if let (Some(past), Some(ui)) = (app.past(), columns.get_mut(1)) {
                let (old, new) = match past.compare_with_now {
                    true => (app.view(), &past.other),
                    false => (&past.other, app.view()),
                };
                if past.differences.is_empty() {
                    ui.weak("No differences");
                }
                ScrollArea::vertical()
                    .id_salt("differences")
                    .auto_shrink(false)
                    .show_rows(ui, height + 4.0, past.differences.len(), |ui, rows| {
                        for (id, difference) in &past.differences[rows] {
                            let (text, kind) = describe_difference(old, new, *id, difference);
                            let text = text.replace(['\n', '\r'], " ");
                            let text = RichText::new(text).color(color(kind));
                            if ui.selectable_label(false, text).clicked() {
                                on_action(GuiAction::SelectNode { node: *id });
                            }
                        }
                    });
            }
        });
    }

    /// The controls while an earlier state is shown
    fn create_past(ui: &mut Ui, app: &mut Application, on_action: &mut impl FnMut(GuiAction)) {
        let Some(past) = app.past() else {
            return;
        };
        let (revision, last) = (past.revision, past.last_revision());
        let mut compare_with_now = past.compare_with_now;
        let mut position = past
            .log
            .partition_point(|e| e.range.as_ref().is_some_and(|range| range.end <= revision));
        let count = past.log.len();
        let changes = match past.is_snapshot() {
            true => "Changes since the snapshot before it",
            false => "Changes in this transaction",
        };
        ui.horizontal(|ui| {
            if ui.button("Back to now").clicked() {
                on_action(GuiAction::ShowNow);
            }
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("This is how it was at revision {revision} of {last}. It can't be edited."),
            );
        });
        ui.horizontal(|ui| {
            let slider = ui.add(Slider::new(&mut position, 0..=count).show_value(false));
            if slider.changed()
                && let Some(past) = app.past()
            {
                let entry = position.checked_sub(1).and_then(|i| past.log.get(i));
                let range = entry.and_then(|e| e.range.as_ref());
                let revision = range.map_or(0, |range| range.end);
                on_action(GuiAction::ShowRevision { revision });
            }
            ui.radio_value(&mut compare_with_now, false, changes);
            ui.radio_value(&mut compare_with_now, true, "Changes since then");
        });
        if app
            .past()
            .is_some_and(|p| p.compare_with_now != compare_with_now)
        {
            app.compare_with_now(compare_with_now);
        }
    }
}
