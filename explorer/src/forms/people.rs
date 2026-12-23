//! Those who take part in something, `binc.participant`

use super::{choice_of_text, form};
use crate::conventions::{PARTICIPANT, reference};
use crate::icons::Icon;
use crate::inspector::{Inspector, remove_button, row};
use crate::references::{Wanted, pick, reference_editor, reference_link};
use crate::theme::Theme;
use crate::tree::node_title;
use crate::widgets::{Marked, heading, icon, text_button};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::View;
use gpui::{AnyElement, Context, Window, div, prelude::*};
use std::rc::Rc;

const REPLIES: [(&str, &str); 3] = [
    ("accepted", "Accepted"),
    ("declined", "Declined"),
    ("tentative", "Maybe"),
];

/// The participants of a task or an event, with a button for more
pub fn participants(
    inspector: &Inspector,
    view: &View,
    id: NodeId,
    participants: &[NodeId],
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let theme = cx.global::<Theme>().clone();
    let parts = inspector.parts.clone();
    let is_editable = inspector.store(cx).is_editable();
    let add = text_button("add participant", "Add person", cx)
        .mark(|| "add participant".to_string())
        .on_click(
            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                let store = this.parts.store.clone();
                let add = move |reference: binc::source::Reference,
                                _: &mut Window,
                                cx: &mut gpui::App| {
                    store.update(cx, |store, cx| {
                        store.try_edit(cx, |tx| {
                            let new = tx.add_node(PARTICIPANT, id)?;
                            tx.set_name(new, &reference.name)?;
                            tx.set_attribute(new, "person", reference)
                        });
                    });
                };
                let position = Some(event.position());
                pick(
                    position,
                    Wanted::Person,
                    Rc::new(add),
                    &this.parts,
                    window,
                    cx,
                );
            }),
        );
    let rows = participants.iter().filter_map(|id| {
        let node = view.get(*id)?;
        let person = reference(view.nodes(), *id, "person");
        let name = match person {
            Some(person) => reference_link(format!("person {id}"), person, &parts, cx),
            None => div().child(node_title(view, node)).into_any_element(),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icon(Icon::Person, 15., theme.muted))
                .child(div().flex_1().min_w_0().child(name))
                .child(choice_of_text(
                    "reply",
                    (view, *id),
                    "No answer",
                    &REPLIES,
                    inspector,
                    cx,
                ))
                .when(is_editable, |row| {
                    row.child(remove_button(*id, "Take away", &parts, cx))
                }),
        )
    });
    let rows: Vec<_> = rows.collect();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(heading(
            "Others who take part",
            is_editable.then(|| add.into_any_element()),
            cx,
        ))
        .children(rows)
        .into_any_element()
}

/// The form for one of them. The name is at the top already.
pub fn render(
    inspector: &mut Inspector,
    view: &View,
    node: &Node,
    _: &mut Window,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let id = node.id;
    let person = reference_editor(id, "person", Wanted::Person, true, &inspector.parts, cx);
    let reply = choice_of_text("reply", (view, id), "No answer", &REPLIES, inspector, cx);
    form(vec![row("Person", person, cx), row("Answer", reply, cx)])
}
