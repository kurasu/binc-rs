//! The comments on a node (SP14), and what is being written there

use crate::app::{Application, GuiAction};
use crate::uiext::UiExt;
use binc::comments::{Comment, CommentId};
use binc::node_id::NodeId;
use binc_repo::View;
use binc_view::changes::format_time;
use eframe::egui::{Id, RichText, TextEdit, Ui};
use std::collections::HashMap;

/// What a text is written for
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    New(NodeId),
    Answer(CommentId),
    Edit(CommentId),
}

/// Texts that were not sent yet. They stay when another node is selected.
#[derive(Debug, Default)]
pub struct Drafts(HashMap<Target, String>);

impl Drafts {
    /// New nodes and comments get their real ids when the server has confirmed them
    pub(crate) fn resolve(&mut self, view: &View) {
        let nodes = view.nodes();
        let resolve = |target| match target {
            Target::New(id) => Target::New(nodes.resolve(id)),
            Target::Answer(id) => Target::Answer(nodes.resolve_comment(id)),
            Target::Edit(id) => Target::Edit(nodes.resolve_comment(id)),
        };
        let drafts = self.0.drain().map(|(target, text)| (resolve(target), text));
        self.0 = drafts.collect();
    }

    pub(crate) fn get(&self, target: Target) -> Option<&str> {
        self.0.get(&target).map(String::as_str)
    }

    pub(crate) fn set(&mut self, target: Target, text: String) {
        self.0.insert(target, text);
    }

    pub(crate) fn remove(&mut self, target: Target) {
        self.0.remove(&target);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// The comments on a node in the order in which they are read, with how deep they are, and whether they are settled,
/// by themselves or by one that they answer
fn comments(view: &View, node: NodeId) -> Vec<(usize, &Comment, bool)> {
    let mut resolved_at = None;
    let mut result = vec![];
    for (depth, comment) in view.nodes().discussions(node) {
        if resolved_at.is_some_and(|at| depth <= at) {
            resolved_at = None;
        }
        if resolved_at.is_none() && comment.is_resolved {
            resolved_at = Some(depth);
        }
        result.push((depth, comment, resolved_at.is_some()));
    }
    result
}

/// A mark for a node with comments that are not settled
pub(crate) fn show_comment_count(ui: &mut Ui, app: &Application, node: NodeId) {
    let comments = comments(app.view(), node).into_iter();
    let count = comments.filter(|(_, c, is_resolved)| !is_resolved && !c.is_removed);
    match count.count() {
        0 => {}
        count => drop(ui.label(format!("💬{count}")).on_hover_text("Comments")),
    }
}

/// All comments on a node, and fields to write others
pub fn show_comments(
    ui: &mut Ui,
    app: &mut Application,
    node: NodeId,
    on_action: &mut impl FnMut(GuiAction),
) {
    let view = app.view().clone();
    let author = app.author();
    let comments = comments(&view, node);
    ui.strong("Comments");
    let mut show_resolved = false;
    if comments.iter().any(|(_, _, is_resolved)| *is_resolved) {
        let id = Id::new("show resolved comments");
        show_resolved = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        ui.checkbox(&mut show_resolved, "Show resolved");
        ui.data_mut(|d| d.insert_temp(id, show_resolved));
    }
    for (depth, comment, is_resolved) in comments {
        if is_resolved && !show_resolved {
            continue;
        }
        ui.push_id(comment.id.index(), |ui| {
            ui.horizontal(|ui| {
                // Deeper ones would have no space
                ui.add_space(depth.min(6) as f32 * 12.0);
                ui.vertical(|ui| show_comment(ui, app, comment, &author, on_action));
            });
        });
        ui.add_space(4.0);
    }
    let target = Target::New(node);
    show_draft(ui, app, target, "Add", on_action);
}

fn show_comment(
    ui: &mut Ui,
    app: &mut Application,
    comment: &Comment,
    author: &str,
    on_action: &mut impl FnMut(GuiAction),
) {
    let id = comment.id;
    if comment.is_removed {
        ui.weak("This comment was removed");
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong(match comment.author.as_str() {
            "" => "Someone",
            name => name,
        });
        if let Some(time) = format_time(comment.time) {
            ui.label(RichText::new(time).weak().small());
        }
        if comment.edited != 0 {
            let edited = ui.label(RichText::new("edited").weak().small());
            if let Some(time) = format_time(comment.edited) {
                edited.on_hover_text(time);
            }
        }
        if comment.is_resolved {
            ui.label(RichText::new("resolved").weak().small());
        }
    });
    if app.ui.drafts.get(Target::Edit(id)).is_some() {
        show_draft(ui, app, Target::Edit(id), "Save", on_action);
    } else {
        ui.label(&comment.text);
    }
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("Answer").clicked() {
            let target = Target::Answer(id);
            if app.ui.drafts.get(target).is_none() {
                app.ui.drafts.set(target, String::new());
            }
        }
        let is_resolved = !comment.is_resolved;
        let text = if is_resolved { "Resolve" } else { "Reopen" };
        if ui.small_button(text).clicked() {
            on_action(GuiAction::ResolveComment { id, is_resolved });
        }
        if comment.author == author {
            if ui.small_button("Edit").clicked() {
                app.ui.drafts.set(Target::Edit(id), comment.text.clone());
            }
            if ui.small_button("Remove").clicked() {
                on_action(GuiAction::RemoveComment { id });
            }
        }
    });
    if app.ui.drafts.get(Target::Answer(id)).is_some() {
        show_draft(ui, app, Target::Answer(id), "Answer", on_action);
    }
}

fn show_draft(
    ui: &mut Ui,
    app: &mut Application,
    target: Target,
    button: &str,
    on_action: &mut impl FnMut(GuiAction),
) {
    let mut text = app.ui.drafts.get(target).unwrap_or_default().to_string();
    let edit = TextEdit::multiline(&mut text).desired_rows(2);
    let edit = edit.id_salt(target).hint_text("Write a comment");
    if ui.add(edit.desired_width(f32::INFINITY)).changed() {
        app.ui.drafts.set(target, text.clone());
    }
    ui.horizontal(|ui| {
        if ui
            .button_with_enable(button, !text.trim().is_empty())
            .clicked()
        {
            on_action(GuiAction::SendComment { target });
        }
        if !matches!(target, Target::New(_)) && ui.button("Cancel").clicked() {
            app.ui.drafts.remove(target);
        }
    });
}
