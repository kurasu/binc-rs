//! A month to choose a day from, and years, so that a birthday isn't far away

use crate::conventions::{EVENT_CHANGE, TimeUse, attribute, has_type, time};
use crate::field::bind;
use crate::fields::{Fields, Slot};
use crate::icons::Icon;
use crate::overlays::{Choose, Overlays};
use crate::rules::{MONTHS, WEEKDAY_NAMES, weekday_of};
use crate::services::today;
use crate::store::Store;
use crate::theme::Theme;
use crate::widgets::{Marked, icon_button, link, text_button};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::time::{Time, TimeKind};
use gpui::{
    Action, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyBinding, MouseButton,
    SharedString, Window, div, prelude::*, px,
};

const MS_PER_DAY: i64 = 86_400_000;
/// How many years are shown at once
const YEARS: i64 = 20;
const CONTEXT: &str = "Calendar";
const CELL: f32 = 32.;

/// Go to another day with a key
#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = calendar, no_json)]
pub struct Go {
    pub days: i64,
    pub months: i64,
}

pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    let keys = [
        ("left", -1, 0),
        ("right", 1, 0),
        ("up", -7, 0),
        ("down", 7, 0),
        ("pageup", 0, -1),
        ("pagedown", 0, 1),
        ("shift-pageup", 0, -12),
        ("shift-pagedown", 0, 12),
    ];
    let bindings =
        keys.map(|(key, days, months)| bind(key, Go { days, months }, Some(CONTEXT), cx));
    bindings.into()
}

pub struct Calendar {
    /// The day that the document has
    chosen: Option<Time>,
    /// The day that the enter key chooses
    at: Time,
    shows_years: bool,
    focus_handle: FocusHandle,
}

/// Somebody has chosen a day
pub struct Chosen(pub Time);

impl EventEmitter<Chosen> for Calendar {}

/// The same day in another month, or the last one if there is none
fn in_month(day: &Time, months: i64) -> Option<Time> {
    let (year, month, day) = day.date()?;
    let month = year * 12 + i64::from(month) - 1 + months;
    let (year, month) = (month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
    (1..=day).rev().find_map(|day| Time::day(year, month, day))
}

fn plus(day: &Time, days: i64) -> Option<Time> {
    Time::new(TimeKind::Day, day.value().checked_add(days)?, "")
}

/// Six weeks from a Monday, in which the whole month is. Before the year 1 and after 9999 are no days.
fn weeks(day: &Time) -> Vec<Option<Time>> {
    let (year, month, _) = day.date().unwrap_or((1970, 1, 1));
    let Some(first) = Time::day(year, month, 1) else {
        return vec![];
    };
    let before = weekday_of(&first) as i64;
    (0..42).map(|i| plus(&first, i - before)).collect()
}

impl Calendar {
    pub fn new(chosen: Option<Time>, shows_years: bool, cx: &mut Context<Self>) -> Calendar {
        let now = today().or_else(|| Time::day(2027, 1, 1));
        let at = chosen.clone().or(now).expect("this day exists");
        Calendar {
            chosen,
            at,
            shows_years,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    pub fn choose(&mut self, day: Time, cx: &mut Context<Self>) {
        self.at = day.clone();
        self.chosen = Some(day);
        cx.notify();
    }

    fn go(&mut self, to: Option<Time>, cx: &mut Context<Self>) {
        if let Some(to) = to {
            self.at = to;
            cx.notify();
        }
    }

    fn step(
        &self,
        name: &'static str,
        kind: Icon,
        months: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        icon_button(name, kind, name, cx)
            .mark(|| name.to_string())
            .on_click(cx.listener(move |this, _, _, cx| this.go(in_month(&this.at, months), cx)))
            .into_any_element()
    }

    fn day(&self, day: Option<Time>, today: Option<&Time>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let cell = div().size(px(CELL)).flex().items_center().justify_center();
        let Some(day) = day else {
            return cell.into_any_element();
        };
        let Some((_, month, number)) = day.date() else {
            return cell.into_any_element();
        };
        let is_in_month = self.at.date().is_some_and(|(_, m, _)| m == month);
        let is_chosen = self.chosen.as_ref() == Some(&day);
        let (name, hover) = (day.to_string(), theme.hover);
        cell.id(SharedString::from(name.clone()))
            .mark(|| format!("day {name}"))
            .rounded_md()
            .border_1()
            .border_color(match self.at == day {
                true => theme.accent,
                false => gpui::transparent_black(),
            })
            .cursor_pointer()
            .when(!is_in_month, |cell| {
                cell.text_color(theme.muted.opacity(0.6))
            })
            .when(today == Some(&day), |cell| {
                cell.font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.accent)
            })
            .map(|cell| match is_chosen {
                true => cell.bg(theme.selected),
                false => cell.hover(move |style| style.bg(hover)),
            })
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Chosen(day.clone()))))
            .child(number.to_string())
            .into_any_element()
    }

    fn years(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = self.at.date().map_or(2027, |(year, _, _)| year);
        let first = (now - 1).div_euclid(YEARS) * YEARS + 1;
        let theme = cx.global::<Theme>().clone();
        let years = (first..first + YEARS).map(|year| {
            let to = in_month(&self.at, (year - now) * 12);
            text_button(SharedString::from(format!("{year}")), year.to_string(), cx)
                .mark(|| format!("year {year}"))
                .w(px(7. * CELL / 4. - 3.))
                .text_center()
                .when(year == now, |button| button.bg(theme.selected))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shows_years = false;
                    this.go(to.clone(), cx);
                }))
                .into_any_element()
        });
        years.collect()
    }
}

impl Render for Calendar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let (year, month, _) = self.at.date().unwrap_or((1970, 1, 1));
        let title = match self.shows_years {
            true => "Year".to_string(),
            false => format!("{} {year}", MONTHS[(month as usize - 1) % 12]),
        };
        let title = link("years", title, cx)
            .mark(|| "years".to_string())
            .flex_1()
            .text_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.shows_years = !this.shows_years;
                cx.notify();
            }));
        let (back, forward) = match self.shows_years {
            true => (
                self.step("Earlier years", Icon::Left, -12 * YEARS, cx),
                self.step("Later years", Icon::Right, 12 * YEARS, cx),
            ),
            false => (
                self.step("Previous month", Icon::Left, -1, cx),
                self.step("Next month", Icon::Right, 1, cx),
            ),
        };
        let head = div().flex().items_center().child(back).child(title);
        let today = today();
        let content = match self.shows_years {
            true => div().flex().flex_wrap().gap_1().children(self.years(cx)),
            false => {
                let names = WEEKDAY_NAMES.iter().map(|name| {
                    let cell = div().w(px(CELL)).text_center().text_xs();
                    cell.text_color(theme.muted).child(&name[..2])
                });
                let days = weeks(&self.at).into_iter();
                let days: Vec<_> = days.map(|day| self.day(day, today.as_ref(), cx)).collect();
                div().flex().flex_wrap().children(names).children(days)
            }
        };
        let now = today.map(|today| {
            link("today", "Today", cx)
                .mark(|| "today".to_string())
                .text_xs()
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Chosen(today.clone()))))
        });
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .w(px(7. * CELL))
            .flex()
            .flex_col()
            .gap_1()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|this, go: &Go, _, cx| {
                let day = in_month(&this.at, go.months);
                this.go(day.and_then(|day| plus(&day, go.days)), cx);
            }))
            .on_action(
                cx.listener(|this, _: &Choose, _, cx| match this.shows_years {
                    true => {
                        this.shows_years = false;
                        cx.notify();
                    }
                    false => cx.emit(Chosen(this.at.clone())),
                }),
            )
            .child(head.child(forward))
            .child(content)
            .child(div().flex().children(now))
    }
}

// Next to a field

/// The time with another day. What is known of the time on the clock stays.
fn on_day(time: Option<&Time>, day: &Time) -> Option<Time> {
    match time.map(|time| (time.kind(), time)) {
        Some((kind @ (TimeKind::Clock | TimeKind::Moment), time)) => {
            let of_day = time.value().rem_euclid(MS_PER_DAY);
            Time::new(kind, day.value() * MS_PER_DAY + of_day, time.zone())
        }
        _ => Some(day.clone()),
    }
}

/// What the day belongs to: the time in the field, or the planned one if a single time of an event has no start yet
fn time_of(nodes: &NodeStore, id: NodeId, slot: &Slot) -> Option<Time> {
    let (Slot::Value(name) | Slot::Time(name, _)) = slot else {
        return None;
    };
    if let Some(time) = time(nodes, id, name) {
        return Some(time.clone());
    }
    let node = nodes.get(id)?;
    if name != "start" || !has_type(nodes, node, EVENT_CHANGE) {
        return None;
    }
    let (of, start) = (time(nodes, id, "of")?, time(nodes, node.parent?, "start")?);
    match of.kind() {
        TimeKind::Clock => Time::clock(of.value(), start.zone()),
        _ => Some(of.clone()),
    }
}

/// Whether a field has days
fn has_days(nodes: &NodeStore, id: NodeId, slot: &Slot) -> bool {
    match slot {
        Slot::Time(_, time_use) => matches!(time_use, TimeUse::Planned | TimeUse::Birthday),
        Slot::Value(name) => match attribute(nodes, id, name) {
            Some(AttributeValue::Time(time)) => matches!(
                time.kind(),
                TimeKind::Day | TimeKind::Clock | TimeKind::Moment
            ),
            _ => false,
        },
        _ => false,
    }
}

/// A button that shows the calendar for a field. `None` if there are no days in it.
pub fn button(
    store: &Entity<Store>,
    overlays: &Entity<Overlays>,
    fields: &Entity<Fields>,
    id: NodeId,
    slot: &Slot,
    cx: &App,
) -> Option<AnyElement> {
    let shown = store.read(cx);
    if !shown.is_editable() || !has_days(shown.shown().nodes(), id, slot) {
        return None;
    }
    let (Slot::Value(name) | Slot::Time(name, _)) = slot else {
        return None;
    };
    let (store, overlays, fields) = (store.clone(), overlays.clone(), fields.clone());
    let (slot, mark) = (slot.clone(), format!("calendar {name}"));
    let element_id = SharedString::from(mark.clone());
    let button = icon_button(element_id, Icon::Calendar, "Choose a day", cx).mark(|| mark);
    let button = button.on_click(move |event, window, cx| {
        // What was typed counts. Then the day of the calendar is that one.
        fields.update(cx, |fields, cx| fields.finish_all(cx));
        let time = time_of(store.read(cx).shown().nodes(), id, &slot);
        let day = time
            .as_ref()
            .filter(|time| time.kind() != TimeKind::DayInEveryYear);
        let day = day.and_then(|time| time.date());
        let day = day.and_then(|(year, month, day)| Time::day(year, month, day));
        // Nobody wants to go back by month to the day when somebody was born
        let is_birthday = matches!(slot, Slot::Time(_, TimeUse::Birthday)) && day.is_none();
        let calendar = cx.new(|cx| Calendar::new(day, is_birthday, cx));
        let focus_handle = calendar.read(cx).focus_handle().clone();
        let (to, fields, slot) = (overlays.clone(), fields.clone(), slot.clone());
        window
            .subscribe(&calendar, cx, move |_, Chosen(day), window, cx| {
                to.update(cx, |overlays, cx| overlays.close(window, cx));
                if let Some(new) = on_day(time.as_ref(), day) {
                    fields.update(cx, |f, cx| f.set(id, &slot, &new.to_string(), cx));
                }
            })
            .detach();
        overlays.update(cx, |overlays, cx| {
            let position = Some(event.position());
            overlays.panel(position, calendar.into(), &focus_handle, window, cx);
        });
    });
    Some(button.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Time {
        text.parse().unwrap()
    }

    #[test]
    fn months() {
        let days = weeks(&at("2027-01-15"));
        assert_eq!(days.len(), 42);
        assert_eq!(days[0], Some(at("2026-12-28")));
        assert_eq!(days[4], Some(at("2027-01-01")));
        // It begins on a Monday
        assert_eq!(weeks(&at("2027-02-01"))[0], Some(at("2027-02-01")));
        assert_eq!(in_month(&at("2027-01-31"), 1), Some(at("2027-02-28")));
        assert_eq!(in_month(&at("2028-02-29"), -12), Some(at("2027-02-28")));
        assert_eq!(in_month(&at("2027-01-31"), -1), Some(at("2026-12-31")));
        // The first and the last day that exist
        assert_eq!(in_month(&at("0001-01-31"), -1), None);
        assert_eq!(in_month(&at("9999-12-01"), 1), None);
        assert!(weeks(&at("9999-12-01")).contains(&None));
    }

    #[test]
    fn the_time_stays() {
        let day = at("2027-03-28");
        let new = |text: &str| on_day(Some(&at(text)), &day).unwrap().to_string();
        let text = "2027-03-28T18:30:00[Europe/Berlin]";
        assert_eq!(new("2027-01-11T18:30[Europe/Berlin]"), text);
        assert_eq!(new("2027-01-11T17:00:00Z"), "2027-03-28T17:00:00Z");
        assert_eq!(new("1969-12-31T23:59"), "2027-03-28T23:59:00");
        assert_eq!(new("--05-01"), "2027-03-28");
        assert_eq!(on_day(None, &day), Some(day));
    }
}
