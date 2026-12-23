//! The comments on the selected node (SP14), and what is being written there

use crate::field::{Field, FieldEvent};
use crate::overlays::Parts;
use crate::services::now;
use crate::store::{Store, StoreEvent};
use crate::theme::Theme;
use crate::widgets::{Marked, field_box, heading, link};
use binc::comments::{Comment, CommentId};
use binc::node_id::NodeId;
use binc_repo::View;
use binc_view::changes::format_time;
use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, prelude::*, px};
use std::collections::HashMap;

/// What a text is written for
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    New(NodeId),
    Answer(CommentId),
    Edit(CommentId),
}

pub struct Comments {
    parts: Parts,
    field: Entity<Field>,
    /// Something else than a new comment on the selected node
    target: Option<Target>,
    /// Texts that were not sent yet. They stay when another node is selected.
    drafts: HashMap<Target, String>,
    /// What the field is for now
    shown: Option<Target>,
    shows_resolved: bool,
    _subscriptions: Vec<Subscription>,
}

/// The comments on a node in the order in which they are read, with how deep they are, and whether they are settled, by
/// themselves or by one that they answer
fn discussions(view: &View, node: NodeId) -> Vec<(usize, &Comment, bool)> {
    let mut resolved_at = None;
    let mut result = vec![];
    for (depth, comment) in view.nodes().discussions(node) {
        if resolved_at.is_some_and(|at| depth <= at) {
            resolved_at = None;
        }
        if comment.is_resolved && resolved_at.is_none() {
            resolved_at = Some(depth);
        }
        result.push((depth, comment, resolved_at.is_some()));
    }
    result
}

impl Comments {
    pub fn new(parts: Parts, window: &mut Window, cx: &mut Context<Self>) -> Comments {
        let field = cx.new(|cx| Field::new("Write a comment", window, cx).multiline());
        let subscriptions = vec![
            cx.observe(&parts.store, |this, _, cx| this.refresh(cx)),
            cx.subscribe(&parts.store, |this, _, event, cx| {
                match event {
                    StoreEvent::Opened => {
                        this.drafts.clear();
                        this.shown = None;
                        this.field.update(cx, |field, cx| field.set_text("", cx));
                    }
                    StoreEvent::Selected | StoreEvent::Moved => {}
                }
                this.target = None;
                this.refresh(cx);
            }),
            cx.subscribe(&field, |this, field, event, cx| match event {
                FieldEvent::Changed => {
                    let text = field.read(cx).text().to_string();
                    if let Some(target) = this.shown {
                        this.drafts.insert(target, text);
                    }
                    cx.notify();
                }
                FieldEvent::Finished => this.send(cx),
                FieldEvent::Escaped => this.set_target(None, cx),
                FieldEvent::Left => {}
            }),
        ];
        Comments {
            parts,
            field,
            target: None,
            drafts: HashMap::new(),
            shown: None,
            shows_resolved: false,
            _subscriptions: subscriptions,
        }
    }

    fn store<'a>(&self, cx: &'a gpui::App) -> &'a Store {
        self.parts.store.read(cx)
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    /// New nodes and comments get their real ids when the server has confirmed them
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let view = self.store(cx).shown().clone();
        let nodes = view.nodes();
        let resolve = |target| match target {
            Target::New(id) => Target::New(nodes.resolve(id)),
            Target::Answer(id) => Target::Answer(nodes.resolve_comment(id)),
            Target::Edit(id) => Target::Edit(nodes.resolve_comment(id)),
        };
        let drafts = self
            .drafts
            .drain()
            .map(|(target, text)| (resolve(target), text));
        self.drafts = drafts.collect();
        self.target = self.target.map(resolve);
        self.shown = self.shown.map(resolve);
        self.show_draft(cx);
        cx.notify();
    }

    fn set_target(&mut self, target: Option<Target>, cx: &mut Context<Self>) {
        self.target = target;
        self.show_draft(cx);
        cx.notify();
    }

    /// Put the text into the field that was written for what is shown
    fn show_draft(&mut self, cx: &mut Context<Self>) {
        let store = self.store(cx);
        let target = self.target.unwrap_or(Target::New(store.selected()));
        if self.shown == Some(target) {
            return;
        }
        let text = match (self.drafts.get(&target), target) {
            (Some(text), _) => text.clone(),
            (None, Target::Edit(id)) => {
                let comment = store.shown().nodes().comment(id);
                comment.map_or(String::new(), |c| c.text.clone())
            }
            _ => String::new(),
        };
        self.shown = Some(target);
        self.field.update(cx, |field, cx| field.set_text(&text, cx));
    }

    /// The text stays if it can't be sent
    fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().trim().to_string();
        let Some(target) = self.shown.filter(|_| !text.is_empty()) else {
            return;
        };
        let sent = self.parts.store.update(cx, |store, cx| {
            let author = store.name();
            let parent = match target {
                Target::Answer(id) => Some(id),
                _ => None,
            };
            let node = match parent {
                Some(id) => store.shown().nodes().comment(id).map(|c| c.node),
                None => Some(store.selected()),
            };
            store.try_edit(cx, |tx| match (target, node) {
                (Target::Edit(id), _) => tx.set_comment_text(id, now(), &text),
                (_, Some(node)) => tx
                    .add_comment(node, parent, now(), &author, &text)
                    .map(|_| ()),
                (_, None) => Ok(()),
            })
        });
        if sent.is_some() {
            self.drafts.remove(&target);
            (self.shown, self.target) = (None, None);
            self.show_draft(cx);
        }
        cx.notify();
    }

    fn comment(
        &self,
        (depth, comment, is_settled): (usize, &Comment, bool),
        is_editable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let id = comment.id;
        let element_id = |what: &str| SharedString::from(format!("{what} {id}"));
        if comment.is_removed {
            return div()
                .pl(px(14. * depth.min(8) as f32))
                .text_color(theme.muted)
                .italic()
                .child("Removed")
                .into_any_element();
        }
        let author = match comment.author.as_str() {
            "" => "Somebody",
            author => author,
        };
        let time = format_time(comment.time).unwrap_or_default();
        let edited = (comment.edited > 0).then_some(", edited");
        let resolved = comment.is_resolved.then_some(", resolved");
        let details = format!(
            "{time}{}{}",
            edited.unwrap_or_default(),
            resolved.unwrap_or_default()
        );
        let is_own = comment.author == self.store(cx).name();
        let small = |name: &'static str, cx: &mut Context<Self>| {
            let selector = format!("{name} {id}");
            link(element_id(name), name, cx).text_xs().mark(|| selector)
        };
        let mut buttons = vec![];
        if is_editable {
            let is_resolved = comment.is_resolved;
            buttons.push(
                small("Answer", cx).on_click(cx.listener(move |this, _, window, cx| {
                    this.set_target(Some(Target::Answer(id)), cx);
                    this.focus(window, cx);
                })),
            );
            let name = if is_resolved { "Reopen" } else { "Resolve" };
            buttons.push(small(name, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.parts.store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| tx.resolve_comment(id, !is_resolved));
                });
            })));
            if is_own {
                buttons.push(small("Edit", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.set_target(Some(Target::Edit(id)), cx);
                        this.focus(window, cx);
                    },
                )));
                buttons.push(
                    small("Remove", cx).on_click(cx.listener(move |this, _, _, cx| {
                        this.parts.store.update(cx, |store, cx| {
                            store.try_edit(cx, |tx| tx.remove_comment(id));
                        });
                    })),
                );
            }
        }
        div()
            .pl(px(14. * depth.min(8) as f32))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_baseline()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.person(author))
                            .child(author.to_string()),
                    )
                    .child(div().text_xs().text_color(theme.muted).child(details)),
            )
            .child(
                div()
                    .when(is_settled, |text| text.text_color(theme.muted))
                    .child(comment.text.clone()),
            )
            .child(div().flex().gap_3().children(buttons))
            .into_any_element()
    }
}

impl Render for Comments {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let store = self.store(cx);
        let (view, node) = (store.shown().clone(), store.selected());
        let is_editable = store.is_editable();
        let all = discussions(&view, node);
        let count = all.iter().filter(|(_, c, _)| !c.is_removed).count();
        let settled = all.iter().filter(|(_, _, is_settled)| *is_settled).count();
        let shown = all
            .into_iter()
            .filter(|(_, _, is_settled)| self.shows_resolved || !is_settled);
        let shown: Vec<_> = shown.take(300).collect();
        let comments: Vec<_> = shown
            .into_iter()
            .map(|c| self.comment(c, is_editable, cx))
            .collect();
        let toggle = (settled > 0).then(|| {
            let text = match self.shows_resolved {
                true => "Hide resolved ones".to_string(),
                false => format!("Show {settled} resolved"),
            };
            link("resolved", text, cx)
                .text_xs()
                .mark(|| "resolved".to_string())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shows_resolved = !this.shows_resolved;
                    cx.notify();
                }))
                .into_any_element()
        });
        let title = match count {
            0 => "Comments".to_string(),
            n => format!("Comments ({n})"),
        };
        let has_text = !self.field.read(cx).text().trim().is_empty();
        let action = match self.shown {
            Some(Target::Answer(id)) => {
                let comment = view.nodes().comment(id);
                let author = comment.map_or("", |c| c.author.as_str());
                Some(format!("Answer to {author}"))
            }
            Some(Target::Edit(_)) => Some("Edit your comment".to_string()),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading(title, toggle, cx))
            .children(comments)
            .when(is_editable, |list| {
                list.children(action.map(|text| {
                    div()
                        .flex()
                        .gap_2()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(text)
                        .child(
                            link("cancel comment", "Cancel", cx)
                                .on_click(cx.listener(|this, _, _, cx| this.set_target(None, cx))),
                        )
                }))
                .child(field_box(&self.field, window, cx).mark(|| "comment".to_string()))
                .when(has_text, |list| {
                    list.child(
                        div().flex().child(
                            crate::widgets::text_button("send comment", "Send", cx)
                                .mark(|| "send comment".to_string())
                                .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                        ),
                    )
                })
            })
    }
}
