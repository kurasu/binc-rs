//! The form for `binc.person`

use super::{choice_of_text, field_row, form, others};
use crate::conventions::{CONTACT, TimeUse, children, image};
use crate::fields::Slot;
use crate::inspector::{Inspector, remove_button, row};
use crate::theme::Theme;
use crate::values::{file_buttons, read_file};
use crate::widgets::{Marked, heading, text_button};
use binc::attributes::AttributeValue;
use binc::node_store::Node;
use binc_repo::View;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};

const KINDS: [(&str, &str); 4] = [
    ("email", "Email"),
    ("phone", "Phone"),
    ("address", "Address"),
    ("url", "Web page"),
];
const PHOTO: &str = "photo";

pub fn render(
    inspector: &mut Inspector,
    view: &View,
    node: &Node,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let theme = cx.global::<Theme>().clone();
    let (nodes, id) = (view.nodes(), node.id);
    let is_editable = inspector.store(cx).is_editable();
    let at = (view, id);
    let text = |name: &str| Slot::Text(name.to_string());
    let birthday = Slot::Time("birthday".to_string(), TimeUse::Birthday);

    let photo = match (
        image(nodes, id, PHOTO),
        nodes.attribute_names.get_index(PHOTO),
    ) {
        (Some(photo), Some(key)) => {
            let value = AttributeValue::Image(photo.clone());
            let drawn = inspector.drawn(id, key, &value, 120., cx);
            let buttons = file_buttons(inspector, id, PHOTO, &value, cx);
            let store = inspector.parts.store.clone();
            let remove = text_button("remove photo", "Remove", cx).on_click(move |_, _, cx| {
                store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| tx.remove_attribute(id, PHOTO));
                });
            });
            let buttons = div().flex().gap_1().text_xs().child(buttons);
            let buttons = buttons.when(is_editable, |row| row.child(remove));
            div().flex().flex_col().gap_1().child(drawn).child(buttons)
        }
        _ if is_editable => {
            let store = inspector.parts.store.clone();
            let choose = text_button("choose photo", "Choose…", cx)
                .on_click(move |_, _, cx| read_file(store.clone(), id, PHOTO, true, cx));
            div().flex().child(choose)
        }
        _ => div(),
    };
    let mut rows = vec![
        row("Photo", photo, cx),
        field_row(
            "Organization",
            at,
            text("organization"),
            inspector,
            window,
            cx,
        ),
        field_row("Birthday", at, birthday, inspector, window, cx),
        field_row("Text", at, text("text"), inspector, window, cx),
    ];

    let store = inspector.parts.store.clone();
    let add = text_button("add contact", "Add contact", cx)
        .mark(|| "add contact".to_string())
        .on_click(move |_, _, cx| {
            store.update(cx, |store, cx| {
                store.try_edit(cx, |tx| {
                    let new = tx.add_node(CONTACT, id)?;
                    tx.set_string(new, "kind", "email")
                });
            });
        });
    let title = "How to reach them";
    rows.push(heading(title, is_editable.then(|| add.into_any_element()), cx).into_any_element());
    for contact in children(nodes, id, CONTACT) {
        let kind = choice_of_text("kind", (view, contact), "No kind", &KINDS, inspector, cx);
        let is_address = nodes.string_attribute(contact, "kind") == Some("address");
        let value = inspector.field(contact, text("value"), "", is_address, window, cx);
        let label = inspector.field(contact, text("label"), "Label", false, window, cx);
        rows.push(
            div()
                .flex()
                .items_start()
                .gap_1()
                .child(div().w(px(98.)).flex_none().flex().child(kind))
                .child(value)
                .child(div().w(px(70.)).flex_none().flex().child(label))
                .when(is_editable, |row| {
                    row.child(remove_button(contact, "Remove", &inspector.parts, cx))
                })
                .text_color(theme.text)
                .into_any_element(),
        );
    }
    rows.extend(others(view, node, &[CONTACT], cx));
    form(rows)
}
