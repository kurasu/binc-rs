//! Forms for the types of nodes that several applications share, see `docs/conventions`. A form shows and edits the same
//! node as the list of all values, and leaves everything alone that it doesn't know.
//!
//! For another type, write a function like those in the other files, and add it to `FORMS`.

mod bookmark;
mod event;
mod people;
mod person;
mod rule;
mod task;

use crate::conventions::{
    self, BOOKMARK, EVENT, EVENT_CHANGE, FOLDER, PARTICIPANT, PERSON, TASK, TimeUse, has_type,
};
use crate::fields::Slot;
use crate::icons::Icon;
use crate::inspector::{Inspector, row, unknown_value, wrong_value};
use crate::overlays::Entry;
use crate::services::time_zone;
use crate::theme::Theme;
use crate::values::{file_buttons, read_file};
use crate::widgets::{Marked, icon, link, text_button};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::time::{Time, TimeKind};
use binc_repo::View;
use gpui::{AnyElement, App, Context, SharedString, Window, div, prelude::*, px};

pub struct FormType {
    pub type_name: &'static str,
    pub title: &'static str,
    pub render:
        fn(&mut Inspector, &View, &Node, &mut Window, &mut Context<Inspector>) -> AnyElement,
}

pub const FORMS: &[FormType] = &[
    FormType {
        type_name: TASK,
        title: "Task",
        render: task::render,
    },
    FormType {
        type_name: PERSON,
        title: "Person",
        render: person::render,
    },
    FormType {
        type_name: PARTICIPANT,
        title: "Participant",
        render: people::render,
    },
    FormType {
        type_name: EVENT,
        title: "Event",
        render: event::render,
    },
    FormType {
        type_name: EVENT_CHANGE,
        title: "Different time",
        render: event::render_change,
    },
    FormType {
        type_name: BOOKMARK,
        title: "Bookmark",
        render: bookmark::render,
    },
    FormType {
        type_name: FOLDER,
        title: "Folder",
        render: folder,
    },
];

pub fn find(type_name: &str) -> Option<&'static FormType> {
    FORMS.iter().find(|form| form.type_name == type_name)
}

// What the forms are made of

fn form(rows: Vec<AnyElement>) -> AnyElement {
    let form = div().flex().flex_col().gap_2();
    form.children(rows).into_any_element()
}

fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let muted = cx.global::<Theme>().muted;
    let note = div().text_xs().text_color(muted).child(text.into());
    note.into_any_element()
}

fn warning(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let color = cx.global::<Theme>().warning;
    let note = div().text_xs().text_color(color).child(text.into());
    note.into_any_element()
}

/// What is in it is in the tree
fn folder(
    inspector: &mut Inspector,
    view: &View,
    node: &Node,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let (at, text) = ((view, node.id), Slot::Text("text".into()));
    form(vec![field_row("Text", at, text, inspector, window, cx)])
}

/// An image that can be replaced and removed
fn picture(
    inspector: &mut Inspector,
    view: &View,
    id: NodeId,
    name: &'static str,
    largest: f32,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let nodes = view.nodes();
    let is_editable = inspector.store(cx).is_editable();
    let store = inspector.parts.store.clone();
    let element_id = |what: &str| SharedString::from(format!("{what} {name}"));
    let value = conventions::attribute(nodes, id, name);
    if let (Some(value @ AttributeValue::Image(_)), Some(key)) =
        (value, nodes.attribute_names.get_index(name))
    {
        let drawn = inspector.drawn(id, key, value, largest, cx);
        let buttons = file_buttons(inspector, id, name, value, cx);
        let remove = text_button(element_id("remove"), "Remove", cx).on_click(move |_, _, cx| {
            store.update(cx, |store, cx| {
                store.try_edit(cx, |tx| tx.remove_attribute(id, name));
            });
        });
        let buttons = div().flex().gap_1().text_xs().child(buttons);
        let buttons = buttons.when(is_editable, |row| row.child(remove));
        let picture = div().flex().flex_col().gap_1().child(drawn).child(buttons);
        return picture.into_any_element();
    }
    let choose = is_editable.then(|| {
        text_button(element_id("choose"), "Choose…", cx)
            .on_click(move |_, _, cx| read_file(store.clone(), id, name, true, cx))
    });
    let wrong = value.map(|value| wrong_value(value, cx));
    let choose = div().flex().children(choose);
    let picture = div().flex_1().min_w_0().child(choose).children(wrong);
    picture.into_any_element()
}

/// A line with a field
fn field_row(
    label: &'static str,
    (view, id): (&View, NodeId),
    slot: Slot,
    inspector: &Inspector,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (placeholder, is_long) = match &slot {
        Slot::Time(_, TimeUse::Birthday) => ("1980-05-01, or --05-01", false),
        Slot::Time(_, TimeUse::Duration) => ("PT1H30M, or P2D", false),
        Slot::Time(_, TimeUse::Planned) => ("2027-01-11, or 2027-01-11 18:00", false),
        Slot::Text(name) if name == conventions::URL => ("https://example.com/page", false),
        Slot::Text(name) => ("", name == "text"),
        _ => ("", false),
    };
    let unknown = unknown_value(view, id, &slot, cx);
    let zone = everywhere(view, id, &slot, inspector, cx);
    let field = inspector.field(id, slot, placeholder, is_long, window, cx);
    let content = div().flex_1().min_w_0().child(field);
    let content = content.children(unknown).children(zone);
    row(label, content, cx)
}

/// A time without a time zone is the same on every clock, which isn't always what people want
fn everywhere(
    view: &View,
    id: NodeId,
    slot: &Slot,
    inspector: &Inspector,
    cx: &App,
) -> Option<AnyElement> {
    let Slot::Time(name, TimeUse::Planned) = slot else {
        return None;
    };
    let time = conventions::time(view.nodes(), id, name)?;
    if time.kind() != TimeKind::Clock || !time.zone().is_empty() {
        return None;
    }
    let zone = time_zone();
    let new = Time::clock(time.value(), &zone).filter(|_| !zone.is_empty());
    let (fields, slot) = (inspector.fields.clone(), slot.clone());
    let button = new
        .filter(|_| inspector.store(cx).is_editable())
        .map(|new| {
            let text = format!("Use {zone}");
            link(SharedString::from(format!("zone {name}")), text, cx)
                .mark(|| format!("zone {name}"))
                .on_click(move |_, _, cx| {
                    fields.update(cx, |fields, cx| fields.set(id, &slot, &new.to_string(), cx));
                })
        });
    let muted = cx.global::<Theme>().muted;
    let line = div().flex().gap_2().text_xs();
    let text = div().text_color(muted).child("The same time everywhere.");
    Some(line.child(text).children(button).into_any_element())
}

/// A text with a list of usual ones. Any other is shown as it is, and can only be replaced.
#[allow(clippy::too_many_arguments)]
fn choice(
    name: &'static str,
    id: NodeId,
    current: Option<&str>,
    none: &'static str,
    options: &[(&'static str, &'static str)],
    set: impl Fn(&mut crate::store::Store, Option<&'static str>, &mut Context<crate::store::Store>)
    + Clone
    + 'static,
    inspector: &Inspector,
    cx: &App,
) -> AnyElement {
    let known = |value: &str| options.iter().find(|(option, _)| *option == value);
    let text = match current {
        None => none.to_string(),
        Some(value) => known(value).map_or(value.to_string(), |(_, text)| text.to_string()),
    };
    let is_unknown = current.is_some_and(|value| known(value).is_none());
    let theme = cx.global::<Theme>().clone();
    let parts = inspector.parts.clone();
    let has_none = !none.is_empty() && !options.iter().any(|(_, text)| *text == none);
    let all = has_none.then_some((None, none)).into_iter();
    let all = all.chain(options.iter().map(|(value, text)| (Some(*value), *text)));
    let all: Vec<_> = all.collect();
    let is_editable = inspector.store(cx).is_editable();
    text_button(SharedString::from(format!("{name} {id}")), text, cx)
        .mark(|| format!("choice of {name} {id}"))
        .flex()
        .items_center()
        .gap_1()
        .when(is_unknown, |button| button.text_color(theme.warning))
        .when(is_editable, |button| {
            button
                .child(icon(Icon::Down, 11., theme.muted))
                .on_click(move |event, window, cx| {
                    let entries = all.iter().map(|(value, text)| {
                        let (store, set, value) = (parts.store.clone(), set.clone(), *value);
                        Entry::new(*text, None, move |_, cx| {
                            store.update(cx, |store, cx| set(store, value, cx));
                        })
                    });
                    let entries = entries.collect();
                    parts.overlays.update(cx, |overlays, cx| {
                        overlays.menu(event.position(), entries, window, cx);
                    });
                })
        })
        .into_any_element()
}

/// A text attribute that is one of a list
fn choice_of_text(
    name: &'static str,
    (view, id): (&View, NodeId),
    none: &'static str,
    options: &[(&'static str, &'static str)],
    inspector: &Inspector,
    cx: &App,
) -> AnyElement {
    let current = view.nodes().string_attribute(id, name);
    let set =
        move |store: &mut crate::store::Store, value: Option<&'static str>, cx: &mut Context<_>| {
            store.try_edit(cx, |tx| match value {
                Some(value) => tx.set_string(id, name, value),
                None => tx.remove_attribute(id, name),
            });
        };
    choice(name, id, current, none, options, set, inspector, cx)
}

/// How many nodes in this one have no place in the form
fn others(view: &View, node: &Node, known: &[&str], cx: &App) -> Option<AnyElement> {
    let nodes = view.nodes();
    let others = node.children.iter().filter_map(|id| nodes.get(*id));
    let is_known = |n: &&Node| known.iter().any(|name| has_type(nodes, n, name));
    let count = others.filter(|n| !is_known(n)).count();
    let text = match count {
        0 => return None,
        1 => "There is one other node in it, see the tree.".to_string(),
        n => format!("There are {n} other nodes in it, see the tree."),
    };
    let muted = cx.global::<Theme>().muted;
    let text = div().text_xs().text_color(muted).child(text);
    Some(text.pt(px(2.)).into_any_element())
}
