//! The transactions and snapshots of the document. Choosing one shows the document as it was then.

use crate::overlays::Parts;
use crate::store::{ROOT, Store};
use crate::theme::Theme;
use crate::widgets::{Marked, heading, switched, text_button};
use binc::node_id::NodeId;
use binc_repo::LogEntry;
use binc_view::changes::{Kind, describe_difference, describe_edits, format_time};
use gpui::{
    AnyElement, Bounds, Context, DragMoveEvent, Empty, MouseButton, MouseDownEvent, Pixels,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, canvas, div,
    prelude::*, px, uniform_list,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

pub struct History {
    parts: Parts,
    /// The oldest first
    log: Vec<LogEntry>,
    only_snapshots: bool,
    scroll: UniformListScrollHandle,
    slider: Rc<Cell<Bounds<Pixels>>>,
    _subscription: Subscription,
}

/// The handle of the slider is being moved
struct Slide;

impl Render for Slide {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl History {
    pub fn new(parts: Parts, cx: &mut Context<Self>) -> History {
        let subscription = cx.observe(&parts.store, |this, _, cx| this.refresh(cx));
        let mut history = History {
            parts,
            log: vec![],
            only_snapshots: false,
            scroll: UniformListScrollHandle::new(),
            slider: Rc::default(),
            _subscription: subscription,
        };
        history.refresh(cx);
        history
    }

    fn store<'a>(&self, cx: &'a gpui::App) -> &'a Store {
        self.parts.store.read(cx)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.log = self.store(cx).log();
        cx.notify();
    }

    /// The entries that are listed, the newest first
    fn listed(&self) -> Vec<usize> {
        let entries = self.log.iter().enumerate().rev();
        let entries = entries.filter(|(_, e)| !self.only_snapshots || e.is_snapshot);
        entries.map(|(i, _)| i).collect()
    }

    /// The entry after which the document is shown
    fn current(&self, cx: &gpui::App) -> Option<usize> {
        let past = self.store(cx).earlier()?.past.as_ref()?;
        let ends = |e: &LogEntry| e.range.as_ref().is_some_and(|r| r.end <= past.revision);
        self.log.iter().rposition(ends)
    }

    fn show(&mut self, index: usize, cx: &mut Context<Self>) {
        let range = self.log.get(index).and_then(|e| e.range.clone());
        let Some(range) = range else {
            return;
        };
        let store = self.store(cx);
        let past = store.earlier().and_then(|e| e.past.as_ref());
        if past.is_some_and(|p| p.revision == range.end) {
            return;
        }
        let with_now = past.is_some_and(|p| p.compare_with_now);
        self.parts.store.update(cx, |store, cx| {
            store.show_revision(range.end, with_now, cx);
        });
        if let Some(row) = self.listed().iter().position(|i| *i == index) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// From the oldest state at the left to the newest one
    fn slide(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.slider.get();
        let part = ((x - bounds.left()) / bounds.size.width.max(px(1.))).clamp(0., 1.);
        let last = self.log.len().saturating_sub(1);
        self.show((part * last as f32).round() as usize, cx);
    }

    fn rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let current = self.current(cx);
        let view = self.store(cx).shown().clone();
        let listed = self.listed();
        let rows = listed.into_iter().skip(range.start).take(range.len());
        let rows = rows.map(|index| {
            let entry = &self.log[index];
            let time = format_time(entry.info.time).unwrap_or_default();
            let details = match (&entry.range, entry.info.author.as_str()) {
                (None, _) => "not sent yet".to_string(),
                (Some(_), "") => time,
                (Some(_), author) => format!("{author}  {time}"),
            };
            let hover = theme.hover;
            div()
                .id(("entry", index))
                .mark(|| format!("entry {index}"))
                .h(px(40.))
                .px_2()
                .flex()
                .flex_col()
                .justify_center()
                .cursor_pointer()
                .w_full()
                .map(|row| match current == Some(index) {
                    true => row.bg(theme.selected),
                    false => row.hover(move |style| style.bg(hover)),
                })
                .on_click(cx.listener(move |this, _, _, cx| this.show(index, cx)))
                .child(
                    div()
                        .truncate()
                        .when(entry.is_snapshot, |text| {
                            text.font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .child(describe_edits(&view, entry)),
                )
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(details),
                )
                .into_any_element()
        });
        rows.collect()
    }

    /// What the transaction has changed, or everything since then
    fn differences(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let store = self.parts.store.clone();
        let store = store.read(cx);
        let earlier = store.earlier()?;
        let Some(past) = &earlier.past else {
            return Some(
                div()
                    .p_2()
                    .text_color(theme.muted)
                    .child("Looking for it…")
                    .into_any_element(),
            );
        };
        let shown = earlier.view();
        let (old, new) = match past.compare_with_now {
            true => (shown, &past.other),
            false => (&past.other, shown),
        };
        let count = past.differences.len();
        let described = past.differences.iter().take(300).map(|(id, difference)| {
            let (text, kind) = describe_difference(old, new, *id, difference);
            (*id, text.chars().take(300).collect::<String>(), kind)
        });
        let described: Vec<_> = described.collect();
        let (is_snapshot, revision) = (past.is_snapshot(), past.revision);
        let compares_with_now = past.compare_with_now;
        let rows = described.into_iter().enumerate();
        let rows = rows.map(|(i, (id, text, kind))| {
            let color = match kind {
                Kind::Added => theme.added,
                Kind::Removed => theme.removed,
                Kind::Changed => theme.changed,
            };
            let hover = theme.hover;
            div()
                .id(("difference", i))
                .px_2()
                .text_xs()
                .text_color(color)
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| this.go_to(id, cx)))
                .child(text)
        });
        let rows: Vec<_> = rows.collect();
        let first = match is_snapshot {
            true => "Since the one before",
            false => "What it changed",
        };
        let tab = |name: &'static str, with_now: bool, cx: &mut Context<Self>| {
            let button = text_button(name, name, cx).text_xs();
            let button = switched(button, compares_with_now == with_now, cx);
            button.on_click(cx.listener(move |this, _, _, cx| {
                this.parts.store.update(cx, |store, cx| {
                    store.show_revision(revision, with_now, cx);
                });
            }))
        };
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .p_2()
                        .flex()
                        .gap_1()
                        .child(tab(first, false, cx))
                        .child(tab("Until now", true, cx)),
                )
                .child(
                    div()
                        .id("differences")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(rows)
                        .when(count == 0, |list| {
                            let text = div().px_2().text_color(theme.muted);
                            list.child(text.child("Nothing is different"))
                        })
                        .when(count > 300, |list| {
                            let text = div().px_2().text_color(theme.muted);
                            list.child(text.child(format!("and {} more", count - 300)))
                        }),
                )
                .into_any_element(),
        )
    }

    /// Select the node of a difference, or what it was in if it isn't in the state that is shown
    fn go_to(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let store = self.store(cx);
        let other = store.earlier().and_then(|e| e.past.as_ref());
        let other = other.map(|p| p.other.clone()).unwrap_or_default();
        let mut at = Some(id);
        while let Some(id) = at.filter(|id| store.shown().get(*id).is_none()) {
            at = other.get(id).and_then(|node| node.parent);
        }
        let id = at.unwrap_or(ROOT);
        self.parts
            .store
            .update(cx, |store, cx| store.select(id, cx));
    }
}

impl Render for History {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let store = self.store(cx);
        let is_past = store.earlier().is_some();
        let has_beginning = self.log.iter().any(|e| e.is_beginning);
        let count = self.listed().len();
        let name = if self.only_snapshots {
            "All"
        } else {
            "Snapshots"
        };
        let filter = text_button("only snapshots", name, cx)
            .text_xs()
            .on_click(cx.listener(|this, _, _, cx| {
                this.only_snapshots = !this.only_snapshots;
                cx.notify();
            }));
        let back = is_past.then(|| {
            text_button("back", "Back to now", cx)
                .mark(|| "back".to_string())
                .text_xs()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.parts.store.update(cx, Store::back_to_now);
                }))
                .into_any_element()
        });
        let buttons = back.into_iter().chain([filter.into_any_element()]);
        let last = self.log.len().saturating_sub(1);
        let at = self.current(cx).filter(|_| is_past).unwrap_or(last);
        let part = if last == 0 {
            1.
        } else {
            at as f32 / last as f32
        };
        let bounds = self.slider.clone();
        let slider = div()
            .id("slider")
            .mark(|| "slider".to_string())
            .relative()
            .h(px(18.))
            .mx_3()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.slide(event.position.x, cx);
                }),
            )
            .on_drag(Slide, |_, _, _, cx| cx.new(|_| Slide))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Slide>, _, cx| {
                this.slide(event.event.position.x, cx);
            }))
            .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).size_full())
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(theme.border),
            )
            .child(
                div()
                    .absolute()
                    .top(px(4.))
                    .left(gpui::relative(part))
                    .ml(px(-5.))
                    .size(px(10.))
                    .rounded_full()
                    .bg(theme.accent),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().px_2().pt_1().child(heading("History", buttons, cx)))
            .when(last > 0, |panel| panel.child(slider))
            .child(
                uniform_list(
                    "history",
                    count,
                    cx.processor(|this, range, _, cx| this.rows(range, cx)),
                )
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0(),
            )
            .when(has_beginning, |panel| {
                let text = div().p_2().text_xs().text_color(theme.muted);
                panel.child(text.child(SharedString::from("Earlier history was removed")))
            })
            .children(self.differences(cx))
    }
}
