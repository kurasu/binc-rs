//! The forms for `binc.event`, and for a single time of one that is different

use super::bookmark::links;
use super::{choice_of_text, field_row, form, note, others, people, warning};
use crate::conventions::{BOOKMARK, EVENT_CHANGE, PARTICIPANT, TimeUse, children, text, time};
use crate::events::{self, RULES};
use crate::fields::Slot;
use crate::icons::Icon;
use crate::inspector::{Inspector, remove_button, row};
use crate::overlays::{Entry, Input};
use crate::rules::{Plan, is_start};
use crate::services::{time_zone, today};
use crate::store::Store;
use crate::theme::Theme;
use crate::tree::node_title;
use crate::widgets::{Marked, heading, icon, icon_button, link, text_button};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::time::{Time, TimeKind};
use binc_conventions::edit::{self, Split};
use binc_conventions::event::{Event, Repeat};
use binc_repo::View;
use gpui::{AnyElement, App, Context, SharedString, Window, div, prelude::*};

const STATUSES: [(&str, &str); 3] = [
    ("confirmed", "Takes place"),
    ("tentative", "Not certain"),
    ("cancelled", "Cancelled"),
];
/// How many of the next times are shown
const SHOWN_TIMES: usize = 6;

fn planned(name: &str) -> Slot {
    Slot::Time(name.to_string(), TimeUse::Planned)
}

fn duration() -> Slot {
    Slot::Time("duration".to_string(), TimeUse::Duration)
}

pub fn render(
    inspector: &mut Inspector,
    view: &View,
    node: &Node,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let (nodes, id, at) = (view.nodes(), node.id, (view, node.id));
    let event = Event::read(nodes, id);
    // A missing one is the same as `confirmed`
    let status = choice_of_text("status", at, "Takes place", &STATUSES[1..], inspector, cx);
    let mut rows = vec![
        field_row("Start", at, planned("start"), inspector, window, cx),
        field_row("Duration", at, duration(), inspector, window, cx),
    ];
    if let Some(problem) = wrong_duration(view, id, id) {
        rows.push(warning(problem, cx));
    }
    if event.is_none() {
        rows.push(note("Without a start it isn't in any calendar.", cx));
    }
    rows.push(row("Status", status, cx));
    let location = Slot::Text("location".into());
    rows.push(field_row("Location", at, location, inspector, window, cx));
    rows.extend(repetition(inspector, view, id, event.as_ref(), window, cx));
    let text = Slot::Text("text".into());
    rows.push(field_row("Text", at, text, inspector, window, cx));
    let participants = children(nodes, id, PARTICIPANT);
    rows.push(people::participants(inspector, view, id, &participants, cx));
    if let Some(event) = &event {
        rows.extend(times(inspector, view, event, cx));
    }
    rows.push(links(inspector, view, id, cx));
    rows.extend(others(
        view,
        node,
        &[PARTICIPANT, EVENT_CHANGE, BOOKMARK],
        cx,
    ));
    form(rows)
}

/// Hours don't fit to a day. The event has the start if a change has none.
fn wrong_duration(view: &View, id: NodeId, event: NodeId) -> Option<&'static str> {
    let nodes = view.nodes();
    let start = time(nodes, id, "start").or(time(nodes, event, "start"))?;
    let duration = time(nodes, id, "duration")?;
    let is_wrong = start.kind() == TimeKind::Day && duration.kind() == TimeKind::Length;
    is_wrong.then_some("It starts on a day, so the duration has to be in days, such as P2D.")
}

/// The rule for repeating, and its end
fn repetition(
    inspector: &Inspector,
    view: &View,
    id: NodeId,
    event: Option<&Event>,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> Vec<AnyElement> {
    let nodes = view.nodes();
    let rule = text(nodes, id, "repeat").unwrap_or_default().to_string();
    let start = time(nodes, id, "start").filter(|time| is_start(time));
    let mut rows = vec![row("Repeats", rules(inspector, id, start, &rule, cx), cx)];
    if rule.is_empty() {
        return rows;
    }
    let is_unknown = event.is_some_and(|e| e.repeat() == Repeat::Unknown);
    if !is_unknown {
        rows.push(row("Until", end(inspector, view, id, &rule, cx), cx));
    }
    let slot = Slot::Text("repeat".into());
    rows.push(field_row("Rule", (view, id), slot, inspector, window, cx));
    if is_unknown {
        let text = "This rule can't be read here, or it doesn't fit to the start. So only the start is shown, and the \
                    times that are different.";
        rows.push(warning(text, cx));
    }
    rows
}

/// The rule in words, with the usual ones to choose from, and the dialog for others
fn rules(
    inspector: &Inspector,
    id: NodeId,
    start: Option<&Time>,
    rule: &str,
    cx: &App,
) -> AnyElement {
    let theme = cx.global::<Theme>().clone();
    let text = match Plan::read(rule) {
        _ if rule.is_empty() => "Never".to_string(),
        Some(plan) => plan.describe(),
        None => "By another rule".to_string(),
    };
    // It can be longer than a line
    let text = div().min_w_0().child(text);
    let button = text_button("repeats", "", cx).mark(|| format!("choice of repeat {id}"));
    let button = button
        .flex()
        .items_center()
        .flex_shrink(1.)
        .min_w_0()
        .child(text);
    if !inspector.store(cx).is_editable() {
        return button.into_any_element();
    }
    let (parts, start, rule) = (inspector.parts.clone(), start.cloned(), rule.to_string());
    let button = button.child(icon(Icon::Down, 11., theme.muted).ml_1());
    let button = button.on_click(move |event, window, cx| {
        let set = |new: Option<&'static str>| {
            let new = new.map(|new| edit::with_end(new, edit::end_of_rule(&rule)));
            let store = parts.store.clone();
            move |_: &mut Window, cx: &mut App| {
                store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| match &new {
                        Some(new) => tx.set_string(id, "repeat", new),
                        None => tx.remove_attribute(id, "repeat"),
                    });
                });
            }
        };
        let mut entries = vec![Entry::new("Never", None, set(None))];
        let usual = RULES.iter();
        entries.extend(usual.map(|(rule, text)| Entry::new(*text, None, set(Some(rule)))));
        // Which days a rule means depends on the start
        if let Some(start) = &start {
            let (parts, start, rule) = (parts.clone(), start.clone(), rule.clone());
            entries.push(Entry::Line);
            entries.push(Entry::new("Another rule…", None, move |window, cx| {
                super::rule::open(&parts, id, &start, &rule, window, cx);
            }));
        }
        parts.overlays.update(cx, |overlays, cx| {
            overlays.menu(event.position(), entries, window, cx);
        });
    });
    button.into_any_element()
}

/// How long the rule applies
fn end(inspector: &Inspector, view: &View, id: NodeId, rule: &str, cx: &App) -> AnyElement {
    let theme = cx.global::<Theme>().clone();
    let text = match edit::end_of_rule(rule).and_then(|end| end.split_once('=')) {
        None => "There is no end".to_string(),
        Some(("COUNT", "1")) => "Once".to_string(),
        Some(("COUNT", count)) => format!("{count} times"),
        Some((_, day)) => match (day.get(..4), day.get(4..6), day.get(6..8)) {
            (Some(year), Some(month), Some(day)) => format!("{year}-{month}-{day}"),
            _ => day.to_string(),
        },
    };
    let start = time(view.nodes(), id, "start").cloned();
    let (parts, rule) = (inspector.parts.clone(), rule.to_string());
    let is_editable = inspector.store(cx).is_editable();
    let button = text_button("end of the rule", text, cx).mark(|| "end of the rule".to_string());
    let button = button.flex().items_center().gap_1();
    if !is_editable {
        return button.into_any_element();
    }
    let button = button.child(icon(Icon::Down, 11., theme.muted));
    let button = button.on_click(move |event, window, cx| {
        let store = parts.store.clone();
        let never = {
            let rule = edit::with_end(&rule, None);
            move |_: &mut Window, cx: &mut App| {
                store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| tx.set_string(id, "repeat", &rule));
                });
            }
        };
        // Both ask for one more thing
        let ask = |label: &'static str, is_day: bool, end_of: EndOf| {
            let (parts, rule, start) = (parts.clone(), rule.clone(), start.clone());
            move |window: &mut Window, cx: &mut App| {
                let (store, rule, start) = (parts.store.clone(), rule.clone(), start.clone());
                let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
                    let end = end_of(texts[0].trim(), &rule, start.as_ref())?;
                    let rule = edit::with_end(&rule, Some(&end));
                    store.update(cx, |store, cx| {
                        store.edit(cx, |tx| tx.set_string(id, "repeat", &rule))
                    })
                };
                let input = Input::new(label, "");
                let inputs = vec![Input { is_day, ..input }];
                parts.overlays.update(cx, |overlays, cx| {
                    overlays.dialog(
                        "End of the repetition",
                        "",
                        inputs,
                        "Set",
                        accept,
                        window,
                        cx,
                    );
                });
            }
        };
        let entries = vec![
            Entry::new("There is no end", None, never),
            Entry::new("On a day…", None, ask("Last day", true, end_on)),
            Entry::new("After some times…", None, ask("Times", false, end_after)),
        ];
        parts.overlays.update(cx, |overlays, cx| {
            overlays.menu(event.position(), entries, window, cx);
        });
    });
    button.into_any_element()
}

/// What was typed, the rule, and the start
type EndOf = fn(&str, &str, Option<&Time>) -> Result<String, String>;

fn end_on(text: &str, rule: &str, start: Option<&Time>) -> Result<String, String> {
    let day = text.parse::<Time>().ok();
    let day = day.filter(|t| t.kind() == TimeKind::Day);
    let day = day.ok_or("Write the day as 2027-01-11")?;
    let start = start.ok_or("The event needs a start first")?;
    edit::end_on_day(start, rule, &day)
}

fn end_after(text: &str, _: &str, _: Option<&Time>) -> Result<String, String> {
    let count = text.parse::<u32>().ok().filter(|count| *count > 0);
    let count = count.ok_or("Write how often it takes place, such as 5")?;
    Ok(format!("COUNT={count}"))
}

/// Make another event of one time and all that follow, and show it
fn split(store: &mut Store, id: NodeId, of: &Time, cx: &mut Context<Store>) {
    let split = match Split::new(store.shown().nodes(), id, of) {
        Ok(split) => split,
        Err(reason) => return store.tell(reason, cx),
    };
    if let Some(new) = store.try_edit(cx, |tx| split.apply(tx)) {
        store.select(new, cx);
    }
}

/// The next times, where each can be changed, and those that are different
fn times(
    inspector: &Inspector,
    view: &View,
    event: &Event,
    cx: &mut Context<Inspector>,
) -> Vec<AnyElement> {
    let theme = cx.global::<Theme>().clone();
    let (nodes, id, zone) = (view.nodes(), event.id(), time_zone());
    let changes = children(nodes, id, EVENT_CHANGE);
    if event.repeat() == Repeat::No && changes.is_empty() {
        return vec![];
    }
    let is_editable = inspector.store(cx).is_editable();
    let store = &inspector.parts.store;
    let (next, are_first) = match today() {
        Some(today) => events::next_times(event, &today, &zone, SHOWN_TIMES),
        None => (event.times().take(SHOWN_TIMES).collect(), true),
    };
    let title = match (next.is_empty(), are_first) {
        (true, _) => "It never takes place",
        (_, true) => "The first times, since there are none in the next year",
        (_, false) => "The next times",
    };
    let mut rows = vec![heading(title, [], cx).into_any_element()];
    let start = time(nodes, id, "start");
    for (i, occurrence) in next.into_iter().enumerate() {
        // Before the first one is nothing that could stay as it is
        let can_split = event.repeat() == Repeat::Yes && Some(&occurrence.of) != start;
        let text = events::show_occurrence(&occurrence, &zone);
        let is_changed = !occurrence.changes.is_empty();
        let buttons = is_editable.then(|| {
            let of = occurrence.of.clone();
            let (of_change, of_cancel) = (occurrence.clone(), occurrence);
            let (to_change, to_cancel) = (store.clone(), store.clone());
            let change = icon_button(("change", i), Icon::Pencil, "Change only this time", cx)
                .mark(|| format!("change time {i}"))
                .on_click(move |_, _, cx| {
                    to_change.update(cx, |store, cx| {
                        let change = store.try_edit(cx, |tx| edit::change_of(tx, &of_change));
                        if let Some(change) = change {
                            store.select(change, cx);
                        }
                    });
                });
            let cancel = icon_button(("cancel", i), Icon::Close, "Cancel only this time", cx)
                .mark(|| format!("cancel time {i}"))
                .on_click(move |_, _, cx| {
                    to_cancel.update(cx, |store, cx| {
                        store.try_edit(cx, |tx| {
                            let change = edit::change_of(tx, &of_cancel)?;
                            tx.set_string(change, "status", "cancelled")
                        });
                    });
                });
            let says = "Change this and all that follow. They become an event of their own.";
            let follow = can_split.then(|| {
                let store = store.clone();
                icon_button(("follow", i), Icon::Following, says, cx)
                    .mark(|| format!("change from time {i}"))
                    .on_click(move |_, _, cx| {
                        store.update(cx, |store, cx| split(store, id, &of, cx));
                    })
            });
            div().flex().child(change).children(follow).child(cancel)
        });
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(text))
                .when(is_changed, |row| {
                    let mark = div().text_xs().text_color(theme.changed);
                    row.child(mark.child("different"))
                })
                .children(buttons)
                .into_any_element(),
        );
    }
    if changes.is_empty() {
        return rows;
    }
    let title = "Times that are different";
    rows.push(heading(title, [], cx).into_any_element());
    for change in changes.iter().take(100).filter_map(|id| view.get(*id)) {
        let (id, store) = (change.id, store.clone());
        let what = match time(nodes, id, "of") {
            _ if !edit::has_effect(nodes, event.id(), id) => "without effect",
            _ if text(nodes, id, "status") == Some("cancelled") => "cancelled",
            _ => "",
        };
        let of = time(nodes, id, "of").map(events::show_time);
        let name = of.unwrap_or_else(|| node_title(view, change).to_string());
        let name = link(("change", id.index()), name, cx)
            .mark(|| format!("different {id}"))
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.select(id, cx)));
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(name))
                .child(div().text_xs().text_color(theme.muted).child(what))
                .when(is_editable, |row| {
                    let says = "As planned again";
                    row.child(remove_button(id, says, &inspector.parts, cx))
                })
                .into_any_element(),
        );
    }
    rows
}

/// A single time. What is missing is as in the event.
pub fn render_change(
    inspector: &mut Inspector,
    view: &View,
    node: &Node,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let (nodes, id, at) = (view.nodes(), node.id, (view, node.id));
    let event = node.parent.and_then(|id| view.get(id));
    let mut rows = vec![];
    if let Some(event) = event {
        let (store, id) = (inspector.parts.store.clone(), event.id);
        let name = link("event", node_title(view, event), cx)
            .mark(|| "event".to_string())
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.select(id, cx)));
        rows.push(row("Event", name, cx));
    }
    let event = event.map_or(id, |event| event.id);
    let of = match time(nodes, id, "of") {
        Some(of) => events::show_time(of),
        None => "Unknown".to_string(),
    };
    rows.push(row("Planned for", div().child(of), cx));
    if !edit::has_effect(nodes, event, id) {
        let text = "This has no effect, because the time that it changes isn't one like the start of the event.";
        rows.push(warning(text, cx));
    }
    let status = choice_of_text("status", at, "As in the event", &STATUSES, inspector, cx);
    rows.push(row("Status", status, cx));
    rows.push(field_row(
        "Start",
        at,
        planned("start"),
        inspector,
        window,
        cx,
    ));
    rows.push(field_row("Duration", at, duration(), inspector, window, cx));
    if let Some(problem) = wrong_duration(view, id, event) {
        rows.push(warning(problem, cx));
    }
    for (label, name) in [("Location", "location"), ("Text", "text")] {
        let is_none = events::is_empty_text(nodes, id, name);
        let slot = Slot::Text(name.to_string());
        rows.push(field_row(label, at, slot, inspector, window, cx));
        let of_event = text(nodes, event, name).filter(|text| !text.is_empty());
        let is_missing = text(nodes, id, name).is_none();
        if of_event.is_some() && (is_none || is_missing) {
            rows.push(inherited(inspector, id, name, of_event, is_none, cx));
        }
    }
    let title =
        "What is empty is as in the event. Those who take part are added to those of the event.";
    rows.push(note(title, cx));
    let participants = children(nodes, id, PARTICIPANT);
    rows.push(people::participants(inspector, view, id, &participants, cx));
    rows.extend(others(view, node, &[PARTICIPANT], cx));
    form(rows)
}

/// Whether a text is as in the event, or there is none this time
fn inherited(
    inspector: &Inspector,
    id: NodeId,
    name: &'static str,
    of_event: Option<&str>,
    is_none: bool,
    cx: &App,
) -> AnyElement {
    let store = inspector.parts.store.clone();
    let of_event: String = of_event.unwrap_or_default().chars().take(60).collect();
    let (says, action) = match is_none {
        true => (
            "There is none this time.".to_string(),
            "Take that of the event",
        ),
        false => (format!("“{of_event}”, as in the event."), "None this time"),
    };
    let button = link(SharedString::from(format!("none {name}")), action, cx)
        .mark(|| format!("none {name}"))
        .on_click(move |_, _, cx| {
            store.update(cx, |store, cx| {
                store.try_edit(cx, |tx| match is_none {
                    true => tx.remove_attribute(id, name),
                    false => tx.set_string(id, name, ""),
                });
            });
        });
    let is_editable = inspector.store(cx).is_editable();
    let line = div().flex().gap_2().text_xs().child(note(says, cx));
    let line = line.when(is_editable, |line| line.child(button));
    row("", line, cx)
}
