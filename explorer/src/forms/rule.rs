//! The dialog for a rule that isn't one of the usual ones, such as every last Friday

use crate::events::show_time;
use crate::field::{Field, FieldEvent};
use crate::overlays::{Choose, Parts};
use crate::rules::{
    Days, Frequency, MONTHS, PLACES, Plan, WEEKDAY_NAMES, Weekday, first_times, fits, month_days,
    show_month_days, weekday_of,
};
use crate::theme::Theme;
use crate::widgets::{Marked, field_box, switched, text_button};
use binc::node_id::NodeId;
use binc::time::Time;
use binc_conventions::edit::{end_of_rule, with_end};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};

/// How many of the times are shown
const SHOWN_TIMES: usize = 5;

pub struct RuleDialog {
    parts: Parts,
    /// The event
    id: NodeId,
    start: Time,
    /// Of the rule that it has now, which stays
    end: Option<String>,
    /// Whether it has a rule that this dialog can't show
    is_other: bool,
    plan: Plan,
    interval: Entity<Field>,
    /// Days of the month
    numbers: Entity<Field>,
    times: Vec<SharedString>,
    error: Option<String>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// Show the dialog in the middle of the window
pub fn open(
    parts: &Parts,
    id: NodeId,
    start: &Time,
    rule: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let (start, rule) = (start.clone(), rule.to_string());
    let dialog = cx.new(|cx| RuleDialog::new(parts.clone(), id, start, &rule, window, cx));
    let focus_handle = dialog.read(cx).focus_handle.clone();
    parts.overlays.update(cx, |overlays, cx| {
        overlays.panel(None, dialog.into(), &focus_handle, window, cx);
    });
}

impl RuleDialog {
    fn new(
        parts: Parts,
        id: NodeId,
        start: Time,
        rule: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RuleDialog {
        let known = Plan::read(rule);
        let is_other = known.is_none() && !rule.is_empty();
        let plan = known.unwrap_or(Plan::new(Frequency::Month));
        let interval = cx.new(|cx| Field::new("1", window, cx));
        let numbers = cx.new(|cx| Field::new("1, 15, last", window, cx));
        interval.update(cx, |f, cx| f.set_text(&plan.interval.to_string(), cx));
        if let Days::Numbers(days) = &plan.days {
            numbers.update(cx, |f, cx| f.set_text(&show_month_days(days), cx));
        }
        let subscriptions = [&interval, &numbers].map(|field| {
            cx.subscribe_in(
                field,
                window,
                |this, field, event, window, cx| match event {
                    FieldEvent::Changed => {
                        if *field == this.numbers {
                            this.plan.days = Days::Numbers(vec![]);
                        }
                        this.read(cx);
                    }
                    FieldEvent::Finished => this.accept(window, cx),
                    FieldEvent::Escaped => this.close(window, cx),
                    FieldEvent::Left => {}
                },
            )
        });
        let mut dialog = RuleDialog {
            parts,
            id,
            start,
            end: end_of_rule(rule).map(str::to_string),
            is_other,
            plan,
            interval,
            numbers,
            times: vec![],
            error: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions.into(),
        };
        dialog.read(cx);
        dialog
    }

    /// Take over what is in the fields, and find the times
    fn read(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let interval = self.interval.read(cx).text().trim().parse::<u32>();
        match interval.ok().filter(|n| (1..=1000).contains(n)) {
            Some(interval) => self.plan.interval = interval,
            None => self.error = Some("Write how often as a number, such as 2".to_string()),
        }
        let has_month = matches!(self.plan.frequency, Frequency::Month | Frequency::Year);
        if has_month && let Days::Numbers(days) = &mut self.plan.days {
            match month_days(self.numbers.read(cx).text()) {
                Some(new) => *days = new,
                None => self.error = Some("Write the days of the month as 1, 15, last".to_string()),
            }
        }
        self.times = match self.error {
            Some(_) => vec![],
            None => {
                let (rule, end) = (self.plan.write(&self.start), self.end.as_deref());
                let times = first_times(&self.start, &rule, end, SHOWN_TIMES);
                let times = times.iter().map(|time| show_time(&time.start).into());
                times.collect()
            }
        };
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut Plan), cx: &mut Context<Self>) {
        change(&mut self.plan);
        self.read(cx);
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read(cx);
        if self.error.is_some() {
            return;
        }
        let rule = with_end(&self.plan.write(&self.start), self.end.as_deref());
        let id = self.id;
        let result = self.parts.store.update(cx, |store, cx| {
            store.edit(cx, |tx| tx.set_string(id, "repeat", &rule))
        });
        match result {
            Ok(()) => self.close(window, cx),
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.parts
            .overlays
            .update(cx, |overlays, cx| overlays.close(window, cx));
    }

    /// A button for one of several things. The name is also what tests look for.
    fn option(
        &self,
        name: impl Into<SharedString>,
        is_on: bool,
        change: impl Fn(&mut Plan) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = name.into();
        let button = text_button(SharedString::from(format!("rule {name}")), name.clone(), cx)
            .mark(|| format!("rule {name}"))
            .on_click(cx.listener(move |this, _, _, cx| this.change(&change, cx)));
        switched(button, is_on, cx).into_any_element()
    }

    fn weekdays(&self, cx: &mut Context<Self>) -> AnyElement {
        let of_start = weekday_of(&self.start);
        let is_none = self.plan.weekdays == [false; 7];
        let days = WEEKDAY_NAMES.iter().enumerate().map(|(i, name)| {
            let is_on = self.plan.weekdays[i] || is_none && i == of_start;
            let change = move |plan: &mut Plan| {
                if plan.weekdays == [false; 7] {
                    plan.weekdays[of_start] = true;
                }
                plan.weekdays[i] = !plan.weekdays[i];
            };
            self.option(&name[..3], is_on, change, cx)
        });
        let days: Vec<_> = days.collect();
        line("On", days, cx)
    }

    fn month_days(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let day = self.start.date().map_or(1, |(_, _, day)| day);
        let (is_start, is_numbers) = (
            self.plan.days == Days::Start,
            matches!(self.plan.days, Days::Numbers(_)),
        );
        let chosen = match self.plan.days {
            Days::Weekday(place, day) => Some((place, day)),
            _ => None,
        };
        // What the other half is when somebody begins with one
        let (place, weekday) = chosen.unwrap_or((1, Weekday::One(weekday_of(&self.start))));
        let start = self.option(
            format!("Day {day}, as the start"),
            is_start,
            |plan| plan.days = Days::Start,
            cx,
        );
        let numbers = self.option(
            "Days",
            is_numbers,
            |plan| plan.days = Days::Numbers(vec![]),
            cx,
        );
        let field = div().w(px(150.)).flex().child(
            field_box(&self.numbers, window, cx).mark(|| "input days of the month".to_string()),
        );
        let places = PLACES.iter().map(|(number, name)| {
            let (number, is_on) = (*number, chosen.is_some_and(|(place, _)| place == *number));
            let change = move |plan: &mut Plan| plan.days = Days::Weekday(number, weekday);
            self.option(*name, is_on, change, cx)
        });
        let places: Vec<_> = places.collect();
        let weekdays = Weekday::ALL.iter().map(|day| {
            let (day, is_on) = (*day, chosen.is_some_and(|(_, chosen)| chosen == *day));
            let change = move |plan: &mut Plan| plan.days = Days::Weekday(place, day);
            self.option(day.name(), is_on, change, cx)
        });
        let weekdays: Vec<_> = weekdays.collect();
        vec![
            line("On", vec![start, numbers, field.into_any_element()], cx),
            line("Or the", places, cx),
            line("", weekdays, cx),
        ]
    }

    fn months(&self, cx: &mut Context<Self>) -> AnyElement {
        let of_start = self.start.date().map_or(1, |(_, month, _)| month);
        let chosen = self.plan.month.unwrap_or(of_start);
        let months = MONTHS.iter().zip(1..).map(|(name, month)| {
            let change = move |plan: &mut Plan| plan.month = Some(month);
            self.option(&name[..3], month == chosen, change, cx)
        });
        let months: Vec<_> = months.collect();
        line("In", months, cx)
    }
}

/// Buttons that go to the next line if there are too many
fn line(label: &'static str, content: Vec<AnyElement>, cx: &App) -> AnyElement {
    let muted = cx.global::<Theme>().muted;
    let space = div().w(px(50.)).flex_none().pt(px(3.)).text_color(muted);
    let content = div().flex_1().flex().flex_wrap().gap_1().children(content);
    let line = div().flex().gap_2().child(space.child(label));
    line.child(content).into_any_element()
}

impl Render for RuleDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let small = |text: SharedString, color| div().text_xs().text_color(color).child(text);
        let frequencies = Frequency::ALL.map(|(frequency, name)| {
            let name = match self.plan.interval {
                1 => name.to_string(),
                _ => format!("{name}s"),
            };
            let is_on = self.plan.frequency == frequency;
            self.option(name, is_on, move |plan| plan.frequency = frequency, cx)
        });
        let interval = div()
            .w(px(50.))
            .flex()
            .child(field_box(&self.interval, window, cx).mark(|| "input interval".to_string()));
        let mut every = vec![interval.into_any_element()];
        every.extend(frequencies);
        let mut rows = vec![line("Every", every, cx)];
        match self.plan.frequency {
            Frequency::Day => {}
            Frequency::Week => rows.push(self.weekdays(cx)),
            Frequency::Month => rows.extend(self.month_days(window, cx)),
            Frequency::Year => {
                rows.extend(self.month_days(window, cx));
                rows.push(self.months(cx));
            }
        }
        if self.is_other {
            let text = "The rule that it has now can't be shown here. “Set” replaces it.";
            rows.push(small(text.into(), theme.warning).into_any_element());
        }
        let result = match &self.error {
            Some(error) => vec![small(error.clone().into(), theme.warning)],
            None => {
                let mut lines = vec![div().child(self.plan.describe())];
                if !fits(&self.start, &self.plan) {
                    let text =
                        "The start isn't one of these days, but it is always the first time.";
                    lines.push(small(text.into(), theme.warning));
                }
                let times = self.times.iter().cloned();
                lines.extend(times.map(|time| small(time, theme.muted)));
                if self.times.len() == SHOWN_TIMES {
                    lines.push(small("…".into(), theme.muted));
                }
                lines
            }
        };
        let accept = text_button("accept", "Set", cx)
            .mark(|| "accept".to_string())
            .border_color(theme.accent)
            .on_click(cx.listener(|this, _, window, cx| this.accept(window, cx)));
        let cancel = text_button("cancel", "Cancel", cx)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let title = div()
            .text_base()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child("When it repeats");
        div()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Choose, window, cx| this.accept(window, cx)))
            .w(px(520.))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(title)
            .children(rows)
            .child(div().flex().flex_col().children(result))
            .child(
                div()
                    .flex()
                    .flex_row_reverse()
                    .gap_2()
                    .child(accept)
                    .child(cancel),
            )
    }
}
