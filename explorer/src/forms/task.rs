//! The form for `binc.task`

use super::bookmark::links;
use super::{choice, field_row, form, others, people};
use crate::conventions::{BOOKMARK, COMPLETED, children, tasks_in, time};
use crate::conventions::{PARTICIPANT, TASK, TASK_STATUSES, TimeUse, set_task_status, task_status};
use crate::fields::Slot;
use crate::icons::Icon;
use crate::inspector::{Inspector, row};
use crate::references::{Wanted, reference_editor};
use crate::services::now;
use crate::theme::Theme;
use crate::tree::{node_icon, node_title};
use crate::widgets::{Marked, heading, icon, link, text_button};
use binc::node_store::Node;
use binc_repo::View;
use binc_view::changes::format_time;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};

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
    let planned = |name: &str| Slot::Time(name.to_string(), TimeUse::Planned);

    let status = task_status(nodes, id);
    let set =
        move |store: &mut crate::store::Store, value: Option<&'static str>, cx: &mut Context<_>| {
            let status = value.unwrap_or(TASK_STATUSES[0].0);
            store.try_edit(cx, |tx| set_task_status(tx, id, status, now()));
        };
    let status_button = choice(
        "status",
        id,
        Some(status),
        "",
        &TASK_STATUSES,
        set,
        inspector,
        cx,
    );
    // It doesn't count for other states
    let completed = time(nodes, id, COMPLETED).filter(|_| status == "completed");
    let completed = completed.map(|time| {
        let text = u64::try_from(time.value()).ok().and_then(format_time);
        div()
            .pt(px(3.))
            .text_color(theme.muted)
            .child(text.unwrap_or_else(|| time.to_string()))
    });
    let status_row = div()
        .flex()
        .gap_2()
        .child(status_button)
        .children(completed);
    let assignee = reference_editor(id, "assignee", Wanted::Person, true, &inspector.parts, cx);

    let mut rows = vec![
        row("Status", status_row, cx),
        field_row("Due", at, planned("due"), inspector, window, cx),
        field_row("Start", at, planned("start"), inspector, window, cx),
        row("Responsible", assignee, cx),
        field_row("Text", at, Slot::Text("text".into()), inspector, window, cx),
    ];
    let participants = children(nodes, id, PARTICIPANT);
    rows.push(people::participants(inspector, view, id, &participants, cx));

    let add = text_button("add task", "Add task", cx)
        .mark(|| "add task".to_string())
        .on_click(cx.listener(move |this, _, window, cx| {
            let store = this.parts.store.clone();
            let new = store.update(cx, |store, cx| store.add_typed(TASK, id, cx));
            if new.is_some() {
                // The new one is selected now, and needs a name
                window.defer(cx, |window, cx| {
                    window.dispatch_action(Box::new(crate::tree::Rename), cx);
                });
            }
        }));
    let tasks = tasks_in(nodes, id);
    let done = tasks
        .iter()
        .filter(|(_, id)| matches!(task_status(nodes, *id), "completed" | "cancelled"));
    let title = match (tasks.len(), done.count()) {
        (0, _) => "Smaller tasks".to_string(),
        (all, done) => format!("Smaller tasks, {done} of {all} done"),
    };
    rows.push(heading(title, is_editable.then(|| add.into_any_element()), cx).into_any_element());
    // A project can have thousands
    for (depth, task) in tasks.iter().take(100) {
        let Some(task) = nodes.get(*task) else {
            continue;
        };
        let id = task.id;
        let status = task_status(nodes, id).to_string();
        let kind = node_icon(view, task).unwrap_or(Icon::Box);
        let is_done = matches!(status.as_str(), "completed" | "cancelled");
        let is_known = TASK_STATUSES.iter().any(|(known, _)| *known == status);
        let store = inspector.parts.store.clone();
        let mark = div()
            .id(("done", id.index()))
            .mark(|| format!("done {id}"))
            .child(icon(kind, 16., theme.accent))
            .when(is_editable && is_known, |mark| {
                mark.cursor_pointer().on_click(move |_, _, cx| {
                    let status = if is_done { "needs-action" } else { "completed" };
                    store.update(cx, |store, cx| {
                        store.try_edit(cx, |tx| set_task_status(tx, id, status, now()));
                    });
                })
            });
        let store = inspector.parts.store.clone();
        let name = link(("task", id.index()), node_title(view, task), cx)
            .text_color(if is_done { theme.muted } else { theme.text })
            .when(is_done, |name| name.line_through())
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.select(id, cx)));
        rows.push(
            div()
                .pl(px(14. * (*depth).min(8) as f32))
                .flex()
                .items_center()
                .gap_2()
                .child(mark)
                .child(name)
                .when(!is_known, |row| {
                    row.child(div().text_xs().text_color(theme.warning).child(status))
                })
                .into_any_element(),
        );
    }
    if tasks.len() > 100 {
        let text = format!("and {} more, see the tree", tasks.len() - 100);
        rows.push(div().text_color(theme.muted).child(text).into_any_element());
    }
    rows.push(links(inspector, view, id, cx));
    rows.extend(others(view, node, &[PARTICIPANT, TASK, BOOKMARK], cx));
    form(rows)
}
