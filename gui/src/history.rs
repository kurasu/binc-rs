use crate::app::{Application, GuiAction};
use binc::comments::CommentId;
use binc::diff::Difference;
use binc::node_id::NodeId;
use binc::operation::Operation;
use binc_repo::{LogEntry, View};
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

/// The name of a node, or its id if it has none
fn node_name(view: &View, id: NodeId) -> String {
    match view.get(id).and_then(|n| n.get_name()) {
        Some(name) => format!("“{name}”"),
        None if id.is_root() => "the root".to_string(),
        None => format!("node {id}"),
    }
}

/// What an operation did, in words. The view may not have the node any more.
fn describe_operation(view: &View, operation: &Operation) -> String {
    let node = |id: &NodeId| node_name(view, *id);
    let commented = |id: &CommentId| match view.nodes().comment(*id) {
        Some(comment) => node_name(view, comment.node),
        None => "a node".to_string(),
    };
    match operation {
        Operation::AddNode { id, .. } => format!("Added {}", node(id)),
        Operation::MoveNode { id, .. } => format!("Moved {}", node(id)),
        Operation::RemoveNode { id } => format!("Removed {}", node(id)),
        Operation::SetName { node, name } if name.is_empty() => {
            format!("Removed the name of node {node}")
        }
        Operation::SetName { node, name } => format!("Named node {node} “{name}”"),
        Operation::SetType { node: id, type_id } => {
            let kind = view.type_name(Some(*type_id).filter(|t| *t != 0));
            format!("Changed the type of {} to {kind}", node(id))
        }
        Operation::SetAttribute {
            node: id,
            attribute,
            ..
        }
        | Operation::SetArray {
            node: id,
            attribute,
            ..
        } => format!("Set {} of {}", view.attribute_name(*attribute), node(id)),
        Operation::UpdateArray {
            node: id,
            attribute,
            ..
        } => format!(
            "Changed a part of {} of {}",
            view.attribute_name(*attribute),
            node(id)
        ),
        Operation::SpliceArray {
            node: id,
            attribute,
            splice,
            ..
        } => {
            let what = match (splice.remove, splice.insert) {
                (0, _) => "Inserted elements in",
                (_, 0) => "Removed elements from",
                _ => "Replaced elements in",
            };
            let name = view.attribute_name(*attribute);
            format!("{what} {name} of {}", node(id))
        }
        Operation::RemoveAttribute {
            node: id,
            attribute,
        } => format!(
            "Removed {} from {}",
            view.attribute_name(*attribute),
            node(id)
        ),
        Operation::SetTag { node: id, tag } => {
            format!("Tagged {} as {}", node(id), view.tag_name(*tag))
        }
        Operation::RemoveTag { node: id, tag } => {
            format!("Removed the tag {} from {}", view.tag_name(*tag), node(id))
        }
        Operation::AddComment {
            node: id,
            parent,
            text,
            ..
        } => {
            let what = match parent {
                Some(_) => "Answered a comment",
                None => "Commented",
            };
            format!("{what} on {}: “{text}”", node(id))
        }
        Operation::SetCommentText { id, text, .. } => {
            format!("Changed a comment on {} to “{text}”", commented(id))
        }
        Operation::ResolveComment { id, is_resolved } => match is_resolved {
            true => format!("Resolved a comment on {}", commented(id)),
            false => format!("Reopened a comment on {}", commented(id)),
        },
        Operation::RemoveComment { id, is_removed } => match is_removed {
            true => format!("Removed a comment on {}", commented(id)),
            false => format!("Restored a comment on {}", commented(id)),
        },
        Operation::DefineTypeName { name, .. } => format!("Defined the type {name}"),
        Operation::DefineAttributeName { name, .. } => format!("Defined the attribute {name}"),
        Operation::DefineTagName { name, .. } => format!("Defined the tag {name}"),
        other => other.to_string(),
    }
}

/// Days since 1970 as year, month and day
fn date(days: i64) -> (i64, i64, i64) {
    // From "chrono-Compatible Low-Level Date Algorithms" by Howard Hinnant
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// `None` if the time was not stored
pub(crate) fn format_time(milliseconds: u64) -> Option<String> {
    let seconds = i64::try_from(milliseconds / 1000).ok().filter(|s| *s > 0)?;
    let (year, month, day) = date(seconds / 86_400);
    let (hour, minute) = (seconds / 3600 % 24, seconds / 60 % 60);
    Some(format!(
        "{year}-{month:02}-{day:02} {hour:02}:{minute:02} UTC"
    ))
}

fn describe_entry(view: &View, entry: &LogEntry) -> String {
    let mut text = match &entry.range {
        Some(range) => format!("{}  ", range.end),
        None => "not sent yet  ".to_string(),
    };
    text.extend(format_time(entry.info.time).map(|t| t + "  "));
    if !entry.info.author.is_empty() {
        text += &format!("{}:  ", entry.info.author);
    }
    if entry.is_snapshot {
        text += "Snapshot";
        if !entry.info.message.is_empty() {
            text += &format!(" “{}”", entry.info.message);
        }
    } else if !entry.info.message.is_empty() {
        text += &entry.info.message;
    } else if let Some(first) = &entry.first {
        text += &describe_operation(view, first);
        if entry.count > 1 {
            text += &format!(", and {} more", entry.count - 1);
        }
    }
    // A row of the list has one line
    let is_long = text.chars().count() > 200;
    let line: String = text.replace(['\n', '\r'], " ").chars().take(200).collect();
    if is_long { line + "…" } else { line }
}

fn describe_difference(
    old: &View,
    new: &View,
    id: NodeId,
    difference: &Difference,
) -> (String, Color32) {
    const ADDED: Color32 = Color32::from_rgb(40, 150, 70);
    const REMOVED: Color32 = Color32::from_rgb(200, 60, 50);
    const CHANGED: Color32 = Color32::from_rgb(190, 130, 20);
    let node = node_name(new, id);
    let value = |value: Option<String>| value.unwrap_or("nothing".to_string());
    match difference {
        Difference::Added => (format!("+ {node}"), ADDED),
        Difference::Removed => (format!("- {}", node_name(old, id)), REMOVED),
        Difference::Moved => (format!("{node} moved"), CHANGED),
        Difference::Name { old, new } => {
            let (old, new) = (value(old.clone()), value(new.clone()));
            (format!("node {id}, name: {old} ➡ {new}"), CHANGED)
        }
        Difference::Type { old: o, new: n } => {
            let text = format!(
                "{node}, type: {} ➡ {}",
                old.type_name(*o),
                new.type_name(*n)
            );
            (text, CHANGED)
        }
        Difference::Attribute { id, old, new: n } => {
            let name = new.attribute_name(*id);
            let (o, n) = (old.as_ref(), n.as_ref());
            let (o, n) = (
                value(o.map(ToString::to_string)),
                value(n.map(ToString::to_string)),
            );
            // Arrays and images are described by their size
            let text = match o == n {
                true => format!("{node}, {name}: {n}, with other contents"),
                false => format!("{node}, {name}: {o} ➡ {n}"),
            };
            (text, CHANGED)
        }
        Difference::Tag { id, is_set } => {
            let sign = if *is_set { "+" } else { "-" };
            (format!("{node}, tag: {sign}{}", new.tag_name(*id)), CHANGED)
        }
        Difference::Comment { old, new } => match (old, new) {
            (None, Some(c)) => (format!("+ {node}, comment: {}", c.text), ADDED),
            (Some(c), None) => (format!("- {node}, comment: {}", c.text), REMOVED),
            (Some(old), Some(new)) if old.text != new.text => {
                let text = format!("{node}, comment: {} ➡ {}", old.text, new.text);
                (text, CHANGED)
            }
            (_, new) => {
                let is_resolved = new.as_ref().is_some_and(|c| c.is_resolved);
                let state = if is_resolved { "resolved" } else { "open" };
                let text = new.as_ref().map_or("", |c| &c.text);
                (format!("{node}, comment: {text} ({state})"), CHANGED)
            }
        },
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
                            let (text, color) = describe_difference(old, new, *id, difference);
                            let text = text.replace(['\n', '\r'], " ");
                            let text = RichText::new(text).color(color);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        for (milliseconds, expected) in [
            (1, None),
            (1000, Some("1970-01-01 00:00 UTC")),
            (951_782_400_000, Some("2000-02-29 00:00 UTC")),
            (1_798_761_599_000, Some("2026-12-31 23:59 UTC")),
            (4_107_542_400_000, Some("2100-03-01 00:00 UTC")),
        ] {
            assert_eq!(format_time(milliseconds).as_deref(), expected);
        }
        assert!(format_time(u64::MAX).is_some());
    }
}
