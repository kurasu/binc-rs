//! References to nodes (SP17), here or in other documents: showing them, following them, and choosing one

use crate::app;
use crate::conventions::{self, PERSON};
use crate::icons::Icon;
use crate::overlays::{Choice, Parts};
use crate::places::Place;
use crate::store::{ROOT, SourceState, Store};
use crate::theme::Theme;
use crate::tree::{node_icon, node_title};
use crate::widgets::{Marked, icon_button, link, text_button, tooltip};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::source::Reference;
use binc_repo::View;
use binc_view::references::{reference_target, source_name};
use binc_view::search::Query;
use gpui::{AnyElement, App, Entity, Pixels, Point, SharedString, Window, div, prelude::*, px};
use std::rc::Rc;

/// More don't help anybody
const MOST_CHOICES: usize = 200;

/// Which nodes can be chosen
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Anything,
    Person,
}

type OnPick = Rc<dyn Fn(Reference, &mut Window, &mut App)>;

/// Where a reference leads to, as a link. It is grey if nobody knows whether the node is there.
pub fn reference_link(
    id: impl Into<SharedString>,
    reference: &Reference,
    parts: &Parts,
    cx: &App,
) -> AnyElement {
    let theme = cx.global::<Theme>();
    let store = parts.store.read(cx);
    let name = match store.name_of(reference) {
        name if !name.is_empty() => name,
        _ if reference.source.is_none() && reference.node == ROOT => "Document".to_string(),
        _ => format!("Node {}", reference.node),
    };
    let target = reference_target(store.shown().nodes(), reference);
    let view = store.view_of(reference);
    let is_found = view.is_some_and(|v| v.get(reference.node).is_some());
    let says = match (is_found, view.is_some()) {
        (true, _) => target,
        (false, true) => format!("{target} is not there any more"),
        (false, false) => format!("{target} is in a document that is not open"),
    };
    let (reference, parts) = (reference.clone(), parts.clone());
    link(id.into(), name, cx)
        .when(!is_found, |link| link.text_color(theme.muted))
        .tooltip(tooltip(says))
        .on_click(move |_, _, cx| follow(&reference, &parts.store, cx))
        .into_any_element()
}

pub fn follow(reference: &Reference, store: &Entity<Store>, cx: &mut App) {
    let Some(id) = reference.source else {
        let exists = store.read(cx).shown().get(reference.node).is_some();
        return store.update(cx, |store, cx| match exists {
            true => store.select(reference.node, cx),
            false => store.tell("The node of this reference is not there any more.", cx),
        });
    };
    let source = store.read(cx).sources().iter().find(|s| s.id == id);
    let place = source
        .filter(|s| !matches!(s.state, SourceState::Elsewhere { .. }))
        .and_then(|s| Place::parse(&s.place).ok());
    match place {
        Some(place) => app::show(place, Some(reference.node), cx),
        None => store.update(cx, |store, cx| {
            store.tell("The document of this reference is not open.", cx);
        }),
    }
}

/// A reference that can be followed, chosen and removed
pub fn reference_editor(
    node: NodeId,
    attribute: &str,
    wanted: Wanted,
    can_be_removed: bool,
    parts: &Parts,
    cx: &App,
) -> AnyElement {
    let store = parts.store.read(cx);
    let nodes = store.shown().nodes();
    let value = conventions::attribute(nodes, node, attribute);
    let content = match value {
        Some(AttributeValue::Reference(reference)) => {
            let id = format!("reference {attribute}");
            Some(reference_link(id, reference, parts, cx))
        }
        _ => None,
    };
    let has_value = content.is_some();
    let choose = {
        let (parts, attribute) = (parts.clone(), attribute.to_string());
        let says = if has_value {
            "Choose another one"
        } else {
            "Choose…"
        };
        let id = SharedString::from(format!("choose {attribute}"));
        let selector = id.to_string();
        let button = match has_value {
            true => icon_button(id, Icon::Pencil, says, cx),
            false => text_button(id, says, cx),
        };
        button.mark(|| selector).on_click(move |event, window, cx| {
            let (store, attribute) = (parts.store.clone(), attribute.clone());
            let set: OnPick = Rc::new(move |reference, _, cx| {
                store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| tx.set_attribute(node, &attribute, reference));
                });
            });
            pick(Some(event.position()), wanted, set, &parts, window, cx);
        })
    };
    let remove = (has_value && can_be_removed).then(|| {
        let (store, attribute) = (parts.store.clone(), attribute.to_string());
        let id = SharedString::from(format!("remove {attribute}"));
        icon_button(id, Icon::Close, "Take away", cx).on_click(move |_, _, cx| {
            store.update(cx, |store, cx| {
                store.try_edit(cx, |tx| tx.remove_attribute(node, &attribute));
            });
        })
    });
    let is_editable = store.is_editable();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1()
        .children(content)
        .when(is_editable, |row| row.child(choose).children(remove))
        .into_any_element()
}

/// A list of nodes to choose from, in this document and in its sources
pub fn pick(
    position: Option<Point<Pixels>>,
    wanted: Wanted,
    on_pick: OnPick,
    parts: &Parts,
    window: &mut Window,
    cx: &mut App,
) {
    let store = parts.store.clone();
    let find = move |text: &str, cx: &App| choices(text, wanted, &on_pick, &store, cx);
    let placeholder = match wanted {
        Wanted::Anything => "Name of a node",
        Wanted::Person => "Name of a person",
    };
    parts.overlays.update(cx, |overlays, cx| {
        overlays.pick(position, placeholder, find, window, cx);
    });
}

fn choices(
    text: &str,
    wanted: Wanted,
    on_pick: &OnPick,
    entity: &Entity<Store>,
    cx: &App,
) -> Vec<Choice> {
    let store = entity.read(cx);
    let query = Query::new(text);
    let mut result = vec![];
    let mut has_same_name = false;
    let mut add_from = |view: &View, source: Option<usize>| {
        let nodes = view.nodes();
        let detail = source.map(|id| source_name(store.shown().nodes(), id));
        for node in nodes.nodes().filter(|n| n.id != ROOT) {
            if result.len() >= MOST_CHOICES {
                break;
            }
            if wanted == Wanted::Person && !conventions::has_type(nodes, node, PERSON) {
                continue;
            }
            let name = node_title(view, node);
            if !query.matches(&name) {
                continue;
            }
            has_same_name |= name.eq_ignore_ascii_case(text.trim());
            let reference = Reference {
                source,
                node: node.id,
                name: node.get_name().unwrap_or("").to_string(),
            };
            let detail = match (&detail, wanted) {
                (Some(source), _) => source.clone(),
                (None, Wanted::Person) => String::new(),
                (None, Wanted::Anything) => format!("#{}", node.id),
            };
            let on_pick = on_pick.clone();
            let icon = node_icon(view, node);
            result.push(Choice::new(name, detail, icon, move |window, cx| {
                on_pick(reference.clone(), window, cx);
            }));
        }
    };
    add_from(store.shown(), None);
    for source in store.sources() {
        if let SourceState::Open(view) = &source.state {
            add_from(view, Some(source.id));
        }
    }
    let name = text.trim().to_string();
    if wanted == Wanted::Person && !name.is_empty() && !has_same_name {
        let (entity, on_pick) = (entity.clone(), on_pick.clone());
        let title = format!("Add “{name}” to this document");
        result.push(Choice::new(
            title,
            "",
            Some(Icon::Plus),
            move |window, cx| {
                let added = entity.update(cx, |store, cx| add_person(store, &name, cx));
                if let Some(reference) = added {
                    on_pick(reference, window, cx);
                }
            },
        ));
    }
    result
}

/// A new person, next to the others if there are any
fn add_person(store: &mut Store, name: &str, cx: &mut gpui::Context<Store>) -> Option<Reference> {
    let nodes = store.shown().nodes();
    let last = conventions::people(nodes).last();
    let parent = last.and_then(|(id, _)| nodes.get(id)?.parent);
    let parent = parent.unwrap_or(ROOT);
    let id = store.try_edit(cx, |tx| {
        let id = tx.add_node(PERSON, parent)?;
        tx.set_name(id, name)?;
        conventions::prepare(tx, id, PERSON, crate::services::now())?;
        Ok(id)
    })?;
    Some(Reference {
        source: None,
        node: id,
        name: name.to_string(),
    })
}

/// What the user has to know or decide about the other documents to which a node refers
pub fn source_notices(node: NodeId, parts: &Parts, cx: &App) -> Vec<AnyElement> {
    let theme = cx.global::<Theme>();
    let store = parts.store.read(cx);
    let nodes = store.shown().nodes();
    let used: Vec<_> = {
        let node = nodes.get(node);
        // Those of the participants are shown together with the task
        let children = node.map_or(&[][..], |n| &n.children).iter();
        let children = children.filter_map(|id| nodes.get(*id)).take(100);
        let all = node.into_iter().chain(children);
        let values = all.flat_map(|n| n.attributes.iter());
        let sources = values.filter_map(|a| match &a.value {
            AttributeValue::Reference(reference) => reference.source,
            _ => None,
        });
        sources.collect()
    };
    let mut result = vec![];
    for source in store.sources() {
        // The root shows all of them
        if !used.contains(&source.id) && node != ROOT {
            continue;
        }
        let id = source.id;
        let name = source_name(nodes, id);
        let button = |name: &'static str, act: fn(&mut Store, usize, &mut gpui::Context<Store>)| {
            let store = parts.store.clone();
            let element_id = SharedString::from(format!("{name} {id}"));
            let selector = element_id.to_string();
            text_button(element_id, name, cx)
                .mark(|| selector)
                .on_click(move |_, _, cx| store.update(cx, |store, cx| act(store, id, cx)))
        };
        let (text, buttons) = match &source.state {
            SourceState::Open(_) | SourceState::Opening => continue,
            SourceState::Elsewhere { was_refused: true } => (
                format!("“{name}” is at {} and may not be opened.", source.place),
                vec![button("Allow it", |s, id, cx| s.allow_source(id, true, cx))],
            ),
            SourceState::Elsewhere { was_refused: false } => (
                format!(
                    "“{name}” is at {}. Whoever has that can see that you open it.",
                    source.place
                ),
                vec![
                    button("Open it", |s, id, cx| s.allow_source(id, true, cx)),
                    button("Never", |s, id, cx| s.allow_source(id, false, cx)),
                ],
            ),
            SourceState::LoginNeeded(info) => (
                crate::store::login_question(&source.place, info),
                vec![button("Log in", |store, id, cx| {
                    let source = store.sources().iter().find(|s| s.id == id);
                    let known = source.and_then(|s| match &s.state {
                        SourceState::LoginNeeded(info) => Some((s.place.clone(), info.clone())),
                        _ => None,
                    });
                    if let Some((place, info)) = known {
                        store.log_in(place, *info, cx);
                    }
                })],
            ),
            SourceState::Failed(reason) => (
                format!("“{name}” can't be opened: {reason}"),
                vec![button("Try again", |s, id, cx| s.retry_source(id, cx))],
            ),
        };
        result.push(
            div()
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .text_color(theme.warning)
                .child(text)
                .child(div().flex().gap(px(6.)).children(buttons))
                .into_any_element(),
        );
    }
    result
}
