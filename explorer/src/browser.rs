//! The panel with folders and documents, here and on servers

use crate::icons::Icon;
use crate::overlays::Parts;
use crate::places::{Item, Place};
use crate::store::{StoreEvent, login_question};
use crate::theme::Theme;
use crate::widgets::{Marked, enabled_if, icon, icon_button, text_button, tooltip};
use binc_repo::{Error, LoginInfo};
use gpui::{
    AnyElement, Context, EventEmitter, Subscription, Task, Window, div, prelude::*, px,
    uniform_list,
};
use std::ops::Range;

pub struct Browser {
    parts: Parts,
    place: Place,
    items: Vec<Item>,
    problem: Option<Problem>,
    /// Reading the folder
    task: Option<Task<()>>,
    was_logging_in: bool,
    _subscriptions: [Subscription; 2],
}

enum Problem {
    LoginNeeded(Box<LoginInfo>),
    Other(String),
}

/// A document was chosen, and whether it should be in another window
pub struct Chosen(pub Place, pub bool);

impl EventEmitter<Chosen> for Browser {}

impl Browser {
    pub fn new(parts: Parts, cx: &mut Context<Self>) -> Browser {
        // Look again after a login
        let after_login = cx.observe(&parts.store, |this, store, cx| {
            let is_logging_in = store.read(cx).login().is_some();
            if this.was_logging_in && !is_logging_in && this.problem.is_some() {
                this.go_to(this.place.clone(), cx);
            }
            this.was_logging_in = is_logging_in;
            cx.notify();
        });
        // What was opened is the first in the list now
        let after_opening = cx.subscribe(&parts.store, |this, _, event, cx| {
            if matches!(event, StoreEvent::Opened) && this.place == Place::Home {
                this.go_to(Place::Home, cx);
            }
        });
        let mut browser = Browser {
            parts,
            place: Place::Home,
            items: vec![],
            problem: None,
            task: None,
            was_logging_in: false,
            _subscriptions: [after_login, after_opening],
        };
        browser.go_to(Place::Home, cx);
        browser
    }

    /// Reading a folder can take long, so another thread does it
    pub fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        if place != self.place {
            self.items.clear();
        }
        self.problem = None;
        self.place = place.clone();
        let services = self.parts.store.read(cx).services.clone();
        let reading =
            cx.background_spawn(async move { place.list(&services.repo, &services.recent) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.task = None;
                match result {
                    Ok(items) => this.items = items,
                    Err(Error::LoginNeeded(info)) => {
                        this.problem = Some(Problem::LoginNeeded(info));
                    }
                    Err(e) => this.problem = Some(Problem::Other(e.to_string())),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let open = self.parts.store.read(cx).place();
        let rows = range.filter_map(|i| Some((i, self.items.get(i)?.clone())));
        let rows = rows.map(|(i, item)| {
            let kind = match (item.is_folder, &item.place) {
                (true, Place::Server(url)) if item.about == *url => Icon::Server,
                (true, _) => Icon::Folder,
                (false, _) => Icon::File,
            };
            let hover = theme.hover;
            let says = item.place.to_string();
            let is_open = open.as_ref() == Some(&item.place);
            div()
                .id(("item", i))
                .mark(|| format!("item {}", item.name))
                .h(px(26.))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .w_full()
                .map(|row| match is_open {
                    true => row.bg(theme.selected),
                    false => row.hover(move |style| style.bg(hover)),
                })
                .tooltip(tooltip(says))
                .child(icon(kind, 15., theme.muted))
                .child(
                    div()
                        .flex_none()
                        .max_w(px(180.))
                        .truncate()
                        .child(item.name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(item.about),
                )
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    match item.is_folder {
                        true => this.go_to(item.place.clone(), cx),
                        false => {
                            let is_other = event.modifiers().secondary(cx);
                            cx.emit(Chosen(item.place.clone(), is_other));
                        }
                    }
                }))
                .into_any_element()
        });
        rows.collect()
    }
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let up =
            icon_button("up", Icon::Up, "The folder above", cx).mark(|| "folder above".to_string());
        let up = enabled_if(
            up,
            self.place != Place::Home,
            cx.listener(|this, _, _, cx| this.go_to(this.place.parent(), cx)),
        );
        let refresh = icon_button("refresh", Icon::Refresh, "Look again", cx)
            .on_click(cx.listener(|this, _, _, cx| this.go_to(this.place.clone(), cx)));
        let problem = self.problem.as_ref().map(|problem| {
            let text = match problem {
                Problem::Other(reason) => reason.clone(),
                Problem::LoginNeeded(info) => login_question(&self.place.to_string(), info),
            };
            let button = match problem {
                Problem::Other(_) => text_button("again", "Try again", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.go_to(this.place.clone(), cx))),
                Problem::LoginNeeded(info) => {
                    let (server, info) = (self.place.to_string(), info.clone());
                    text_button("log in there", "Log in", cx)
                        .mark(|| "log in there".to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.parts.store.update(cx, |store, cx| {
                                store.log_in(server.clone(), (*info).clone(), cx);
                            });
                        }))
                }
            };
            div()
                .p_2()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .text_color(theme.warning)
                .child(text)
                .child(button)
        });
        let count = self.items.len();
        let is_empty = count == 0 && self.task.is_none() && self.problem.is_none();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_1()
                    .flex()
                    .items_center()
                    .child(up)
                    .child(
                        div()
                            .id("place")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .tooltip(tooltip(self.place.to_string()))
                            .child(self.place.name()),
                    )
                    .when(self.task.is_some(), |row| {
                        row.child(div().text_xs().text_color(theme.muted).child("Reading…"))
                    })
                    .child(refresh),
            )
            .children(problem)
            .when(is_empty, |panel| {
                let text = div().p_2().text_color(theme.muted);
                panel.child(text.child("There are no documents here"))
            })
            .child(
                uniform_list(
                    "places",
                    count,
                    cx.processor(|this, range, _, cx| this.rows(range, cx)),
                )
                .flex_1()
                .min_h_0(),
            )
    }
}
