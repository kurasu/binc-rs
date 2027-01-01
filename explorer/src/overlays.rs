//! What is in front of the window: menus, questions, dialogs with fields, and lists to pick something from

use crate::calendar::{Calendar, Chosen};
use crate::field::{Field, FieldEvent, bind};
use crate::frame::Frame;
use crate::icons::Icon;
use crate::store::Store;
use crate::theme::Theme;
use crate::widgets::{Marked, field_box, icon, text_button};
use gpui::{
    AnyElement, AnyView, App, Context, Entity, FocusHandle, KeyBinding, MouseButton, Pixels, Point,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, actions, anchored,
    deferred, div, prelude::*, px, uniform_list,
};
use std::rc::Rc;

actions!(overlay, [Close, Next, Previous, Choose]);

/// What happens when something is clicked
pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// What all parts of a window need
#[derive(Clone)]
pub struct Parts {
    pub store: Entity<Store>,
    pub overlays: Entity<Overlays>,
}

pub enum Entry {
    Item {
        text: SharedString,
        icon: Option<Icon>,
        run: Run,
    },
    Line,
}

impl Entry {
    pub fn new(
        text: impl Into<SharedString>,
        icon: Option<Icon>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Entry {
        Entry::Item {
            text: text.into(),
            icon,
            run: Rc::new(run),
        }
    }
}

/// Something in a list to pick from
#[derive(Clone)]
pub struct Choice {
    pub text: SharedString,
    pub detail: SharedString,
    pub icon: Option<Icon>,
    pub run: Run,
}

impl Choice {
    pub fn new(
        text: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        icon: Option<Icon>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Choice {
        Choice {
            text: text.into(),
            detail: detail.into(),
            icon,
            run: Rc::new(run),
        }
    }
}

/// What fits to a text that somebody types
type Find = Rc<dyn Fn(&str, &App) -> Vec<Choice>>;
/// Returns what is wrong with the texts, and then the dialog stays
type Accept = Rc<dyn Fn(&[SharedString], &mut Window, &mut App) -> Result<(), String>>;

pub struct Input {
    pub label: &'static str,
    pub text: String,
    pub is_secret: bool,
    /// A day, with a calendar below the fields
    pub is_day: bool,
}

impl Input {
    pub fn new(label: &'static str, text: impl Into<String>) -> Input {
        Input {
            label,
            text: text.into(),
            is_secret: false,
            is_day: false,
        }
    }
}

enum Overlay {
    Menu {
        position: Point<Pixels>,
        entries: Vec<Entry>,
        selected: Option<usize>,
    },
    Question {
        title: SharedString,
        text: SharedString,
        answers: Vec<(SharedString, Run)>,
    },
    Dialog {
        title: SharedString,
        text: SharedString,
        inputs: Vec<(&'static str, Entity<Field>)>,
        calendar: Option<Entity<Calendar>>,
        action: &'static str,
        error: Option<String>,
        accept: Accept,
        _subscriptions: Vec<Subscription>,
    },
    /// Something with its own view, such as a calendar
    Panel {
        /// In the middle of the window without one
        position: Option<Point<Pixels>>,
        view: AnyView,
    },
    Picker {
        /// In the middle of the window without one
        position: Option<Point<Pixels>>,
        field: Entity<Field>,
        find: Find,
        choices: Vec<Choice>,
        selected: usize,
        scroll: UniformListScrollHandle,
        _subscription: Subscription,
    },
}

pub struct Overlays {
    open: Option<Overlay>,
    focus_handle: FocusHandle,
    /// Where the cursor was before
    before: Option<FocusHandle>,
}

pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    let context = Some("Overlay");
    vec![
        bind("escape", Close, context, cx),
        bind("down", Next, context, cx),
        bind("up", Previous, context, cx),
        bind("tab", Next, context, cx),
        bind("shift-tab", Previous, context, cx),
        bind("enter", Choose, context, cx),
    ]
}

impl Overlays {
    pub fn new(cx: &mut Context<Self>) -> Overlays {
        Overlays {
            open: None,
            focus_handle: cx.focus_handle(),
            before: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    fn show(&mut self, overlay: Overlay, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            self.before = window.focused(cx);
        }
        match &overlay {
            Overlay::Menu { .. } | Overlay::Question { .. } => self.focus_handle.focus(window, cx),
            // Whoever opens it does that
            Overlay::Panel { .. } => {}
            Overlay::Dialog { inputs, .. } => {
                if let Some((_, field)) = inputs.first() {
                    field.update(cx, |field, cx| field.focus(window, cx));
                }
            }
            Overlay::Picker { field, .. } => {
                field.update(cx, |field, cx| field.focus(window, cx));
            }
        }
        self.open = Some(overlay);
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.take().is_some()
            && let Some(before) = self.before.take()
        {
            before.focus(window, cx);
        }
        cx.notify();
    }

    pub fn menu(
        &mut self,
        position: Point<Pixels>,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = Overlay::Menu {
            position,
            entries,
            selected: None,
        };
        self.show(menu, window, cx);
    }

    /// The first answer is what the enter key does
    pub fn ask(
        &mut self,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        answers: Vec<(&'static str, Run)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answers = answers.into_iter().map(|(text, run)| (text.into(), run));
        let question = Overlay::Question {
            title: title.into(),
            text: text.into(),
            answers: answers.collect(),
        };
        self.show(question, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn dialog(
        &mut self,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        inputs: Vec<Input>,
        action: &'static str,
        accept: impl Fn(&[SharedString], &mut Window, &mut App) -> Result<(), String> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut subscriptions = vec![];
        let mut calendar = None;
        let inputs = inputs.into_iter().map(|input| {
            let field = cx.new(|cx| {
                let mut field = Field::new("", window, cx);
                field.set_text(&input.text, cx);
                match input.is_secret {
                    true => field.secret(),
                    false => field,
                }
            });
            subscriptions.push(
                cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                    FieldEvent::Finished => this.choose(window, cx),
                    FieldEvent::Escaped => this.close(window, cx),
                    _ => {}
                }),
            );
            if input.is_day {
                let chosen = input.text.parse().ok();
                let days = cx.new(|cx| Calendar::new(chosen, false, cx));
                let field = field.clone();
                subscriptions.push(cx.subscribe_in(
                    &days,
                    window,
                    move |_, days, Chosen(day), window, cx| {
                        days.update(cx, |days, cx| days.choose(day.clone(), cx));
                        field.update(cx, |field, cx| {
                            field.set_text(&day.to_string(), cx);
                            field.focus(window, cx);
                        });
                    },
                ));
                calendar = Some(days);
            }
            (input.label, field)
        });
        let inputs = inputs.collect();
        let dialog = Overlay::Dialog {
            title: title.into(),
            text: text.into(),
            inputs,
            calendar,
            action,
            error: None,
            accept: Rc::new(accept),
            _subscriptions: subscriptions,
        };
        self.show(dialog, window, cx);
    }

    pub fn panel(
        &mut self,
        position: Option<Point<Pixels>>,
        view: AnyView,
        focus_handle: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show(Overlay::Panel { position, view }, window, cx);
        focus_handle.focus(window, cx);
    }

    pub fn pick(
        &mut self,
        position: Option<Point<Pixels>>,
        placeholder: &'static str,
        find: impl Fn(&str, &App) -> Vec<Choice> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = cx.new(|cx| Field::new(placeholder, window, cx));
        let subscription =
            cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                FieldEvent::Changed => this.find(cx),
                FieldEvent::Finished => this.choose(window, cx),
                FieldEvent::Escaped => this.close(window, cx),
                FieldEvent::Left => {}
            });
        let picker = Overlay::Picker {
            position,
            field,
            choices: find("", cx),
            find: Rc::new(find),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        };
        self.show(picker, window, cx);
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        if let Some(Overlay::Picker {
            field,
            find,
            choices,
            selected,
            ..
        }) = &mut self.open
        {
            *choices = find(field.read(cx).text(), cx);
            *selected = 0;
            cx.notify();
        }
    }

    fn go(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.open {
            Some(Overlay::Menu {
                entries, selected, ..
            }) => {
                let count = entries.len() as isize;
                let mut next = selected.map_or(if step > 0 { -1 } else { count }, |i| i as isize);
                for _ in 0..count {
                    next = (next + step).rem_euclid(count);
                    if matches!(entries[next as usize], Entry::Item { .. }) {
                        *selected = Some(next as usize);
                        break;
                    }
                }
            }
            Some(Overlay::Picker {
                choices,
                selected,
                scroll,
                ..
            }) => {
                let last = choices.len().saturating_sub(1);
                *selected = selected.saturating_add_signed(step).min(last);
                scroll.scroll_to_item(*selected, ScrollStrategy::Nearest);
            }
            Some(Overlay::Dialog { inputs, .. }) => {
                let count = inputs.len() as isize;
                let mut at = inputs.iter();
                let at = at.position(|(_, f)| f.read(cx).is_focused(window));
                let next = (at.unwrap_or(0) as isize + step).rem_euclid(count.max(1));
                if let Some((_, field)) = inputs.get(next as usize) {
                    field.update(cx, |field, cx| field.focus(window, cx));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let run = match &mut self.open {
            Some(Overlay::Menu {
                entries, selected, ..
            }) => match selected.and_then(|i| entries.get(i)) {
                Some(Entry::Item { run, .. }) => run.clone(),
                _ => return,
            },
            Some(Overlay::Picker {
                choices, selected, ..
            }) => match choices.get(*selected) {
                Some(choice) => choice.run.clone(),
                None => return,
            },
            Some(Overlay::Question { answers, .. }) => match answers.first() {
                Some((_, run)) => run.clone(),
                None => return,
            },
            Some(Overlay::Dialog { inputs, accept, .. }) => {
                let texts = inputs
                    .iter()
                    .map(|(_, field)| field.read(cx).text().clone());
                let (texts, accept): (Vec<_>, _) = (texts.collect(), accept.clone());
                // It can open the next dialog, so this one is not in use while it runs
                return cx.defer_in(window, move |this, window, cx| {
                    let entity = cx.entity();
                    let current = this.open.take();
                    window.defer(cx, move |window, cx| {
                        let result = accept(&texts, window, cx);
                        entity.update(cx, |this, cx| this.accepted(current, result, window, cx));
                    });
                });
            }
            // It does that itself
            Some(Overlay::Panel { .. }) | None => return,
        };
        self.run(run, window, cx);
    }

    fn accepted(
        &mut self,
        dialog: Option<Overlay>,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (result, dialog) {
            (Err(reason), Some(mut dialog)) => {
                if let Overlay::Dialog { error, .. } = &mut dialog {
                    *error = Some(reason);
                }
                self.open = Some(dialog);
            }
            // Something else may be open now
            _ if self.open.is_none() => {
                if let Some(before) = self.before.take() {
                    before.focus(window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn run(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        window.defer(cx, move |window, cx| run(window, cx));
    }

    fn row(
        &self,
        index: usize,
        (text, detail, kind): (SharedString, SharedString, Option<Icon>),
        is_selected: bool,
        run: Run,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let hover = theme.hover;
        div()
            .id(("choice", index))
            .mark(|| format!("choice {text}"))
            .h(px(26.))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .cursor_pointer()
            .w_full()
            .when(is_selected, |row| row.bg(theme.selected))
            .when(!is_selected, |row| row.hover(move |style| style.bg(hover)))
            .on_click(cx.listener(move |this, _, window, cx| this.run(run.clone(), window, cx)))
            .children(kind.map(|kind| icon(kind, 15., theme.muted)))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .child(
                div()
                    .max_w(px(240.))
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(detail),
            )
            .into_any_element()
    }
}

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let Some(open) = &self.open else {
            return div();
        };
        let popup = div()
            .key_context("Overlay")
            .p_1()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel)
            .shadow_lg()
            .occlude()
            .on_action(cx.listener(|this, _: &Close, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &Next, window, cx| this.go(1, window, cx)))
            .on_action(cx.listener(|this, _: &Previous, window, cx| this.go(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Choose, window, cx| this.choose(window, cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let in_middle = |popup: AnyElement| {
            // Nothing behind a dialog can be used
            let shade = Frame::of(window, cx).round(div());
            let shade = shade
                .occlude()
                .size_full()
                .bg(theme.shade)
                .flex()
                .flex_col()
                .items_center()
                .pt(px(90.))
                .child(popup);
            let all = div().absolute().top_0().left_0().size_full();
            all.child(deferred(shade).with_priority(2))
        };
        match open {
            Overlay::Menu {
                position,
                entries,
                selected,
            } => {
                let rows = entries
                    .iter()
                    .enumerate()
                    .map(|(i, entry)| match entry {
                        Entry::Line => div().h(px(1.)).my_1().bg(theme.border).into_any_element(),
                        Entry::Item { text, icon, run } => {
                            let texts = (text.clone(), "".into(), *icon);
                            self.row(i, texts, *selected == Some(i), run.clone(), cx)
                        }
                    })
                    .collect::<Vec<_>>();
                let popup = popup
                    .track_focus(&self.focus_handle)
                    .min_w(px(200.))
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close(window, cx)))
                    .children(rows);
                div().child(at(*position, popup))
            }
            Overlay::Question {
                title,
                text,
                answers,
            } => {
                let buttons = answers.iter().enumerate().map(|(i, (text, run))| {
                    let run = run.clone();
                    text_button(("answer", i), text.clone(), cx)
                        .mark(|| format!("answer {text}"))
                        .when(i == 0, |button| button.border_color(theme.accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run(run.clone(), window, cx);
                        }))
                });
                let popup = popup
                    .track_focus(&self.focus_handle)
                    .w(px(440.))
                    .p_4()
                    .gap_3()
                    .child(title_text(title))
                    .child(text.clone())
                    .child(div().flex().flex_row_reverse().gap_2().children(buttons));
                in_middle(popup.into_any_element())
            }
            Overlay::Dialog {
                title,
                text,
                inputs,
                calendar,
                action,
                error,
                ..
            } => {
                let rows = inputs.iter().map(|(label, field)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(90.)).text_color(theme.muted).child(*label))
                        .child(field_box(field, window, cx).mark(|| format!("input {label}")))
                });
                let accept = text_button("accept", *action, cx)
                    .mark(|| "accept".to_string())
                    .border_color(theme.accent)
                    .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)));
                let cancel = text_button("cancel", "Cancel", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
                let popup = popup
                    .w(px(480.))
                    .p_4()
                    .gap_3()
                    .child(title_text(title))
                    .when(!text.is_empty(), |popup| {
                        popup.child(div().text_color(theme.muted).child(text.clone()))
                    })
                    .children(rows)
                    .children(calendar.clone())
                    .children(
                        error
                            .clone()
                            .map(|e| div().text_color(theme.warning).child(e)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_reverse()
                            .gap_2()
                            .child(accept)
                            .child(cancel),
                    );
                in_middle(popup.into_any_element())
            }
            Overlay::Panel { position, view } => {
                let popup = popup
                    .when(position.is_some(), |popup| {
                        popup.on_mouse_down_out(
                            cx.listener(|this, _, window, cx| this.close(window, cx)),
                        )
                    })
                    .child(view.clone());
                match position {
                    Some(position) => div().child(at(*position, popup)),
                    None => in_middle(popup.into_any_element()),
                }
            }
            Overlay::Picker {
                position,
                field,
                choices,
                selected,
                scroll,
                ..
            } => {
                let (count, selected) = (choices.len(), *selected);
                let list = uniform_list(
                    "choices",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let Some(Overlay::Picker { choices, .. }) = &this.open else {
                            return vec![];
                        };
                        let rows = range.filter_map(|i| Some((i, choices.get(i)?.clone())));
                        let rows = rows.map(|(i, c)| {
                            let texts = (c.text, c.detail, c.icon);
                            this.row(i, texts, i == selected, c.run, cx)
                        });
                        rows.collect::<Vec<_>>()
                    }),
                )
                .track_scroll(scroll)
                .h(px(26. * count.min(12) as f32));
                let popup = popup
                    .w(px(if position.is_some() { 320. } else { 520. }))
                    .gap_1()
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close(window, cx)))
                    .child(field_box(field, window, cx).flex_none())
                    .child(list)
                    .when(count == 0, |popup| {
                        let text = div().p_2().text_color(theme.muted);
                        popup.child(text.child("Nothing fits"))
                    });
                match position {
                    Some(position) => div().child(at(*position, popup)),
                    None => in_middle(popup.into_any_element()),
                }
            }
        }
    }
}

fn title_text(title: &SharedString) -> impl IntoElement {
    div()
        .text_base()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(title.clone())
}

fn at(position: Point<Pixels>, popup: impl IntoElement) -> impl IntoElement {
    let popup = anchored()
        .position(position)
        .snap_to_window_with_margin(px(8.))
        .child(popup);
    deferred(popup).with_priority(2)
}
