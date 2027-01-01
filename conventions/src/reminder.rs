//! When somebody is reminded of an event or a task, as in `docs/conventions/reminder.md`

use crate::event::{CHANGE, EVENT, Event, LARGEST_DIFFERENCE, MS_PER_DAY, Occurrence, clock_of};
use crate::zone::{find, to_moment};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_ref::NodeRef;
use binc::node_store::NodeStore;
use binc::source::Reference;
use binc::time::{Time, TimeKind};
use jiff::tz::TimeZone;

pub const REMINDER: &str = "binc.reminder";
pub const TASK: &str = "binc.task";

/// A node of type `binc.reminder`. It is a copy, so it has to be read again after the document has changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub node: NodeId,
    /// What to show. Without one, it is the name of the event or task, which `Alarm` has.
    pub name: Option<String>,
    /// The event, a change of it, or the task. It can be in another document, which the application has to open. It may
    /// also be something else, or not exist, and then nothing happens.
    pub about: Reference,
    at: Time,
    relative_to: Side,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    /// The start of an event, and when a task is due
    Usual,
    Start,
    End,
    Unknown,
}

/// One time at which somebody is reminded
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alarm {
    /// In UTC
    pub moment: Time,
    /// What to show
    pub name: String,
    /// The time of the event that it is for. `None` for tasks, and for a reminder that has a time of its own.
    pub occurrence: Option<Occurrence>,
}

/// A start or an end on the clock there, where a day is its midnight, and the moment if that is known
struct Point {
    clock: i64,
    zone: Option<TimeZone>,
    moment: Option<i64>,
}

impl Reminder {
    /// `None` if it isn't a reminder, or if nobody knows when it is
    pub fn read(nodes: &NodeStore, id: NodeId) -> Option<Reminder> {
        let node = nodes.node(id).filter(|node| node.has_type(REMINDER))?;
        let at = node.get::<&Time>("at")?;
        let is_known = matches!(
            at.kind(),
            TimeKind::Moment | TimeKind::Clock | TimeKind::Length | TimeKind::LengthInDays
        );
        let side = node.get::<&AttributeValue>("relative-to");
        let about = node.get::<&Reference>("about").cloned();
        let parent = || node.parent().map(|parent| Reference::here(parent.id()));
        is_known.then_some(Reminder {
            node: node.id(),
            name: Some(node.name().to_string()).filter(|name| !name.is_empty()),
            about: about.or_else(parent)?,
            at: at.clone(),
            relative_to: match side {
                None => Side::Usual,
                Some(AttributeValue::String(side)) if **side == *"start" => Side::Start,
                Some(AttributeValue::String(side)) if **side == *"end" => Side::End,
                Some(_) => Side::Unknown,
            },
        })
    }

    /// When somebody is reminded from one moment until another, which doesn't belong to it. In order. `nodes` are those of
    /// the document with the event or task, and `zone` is the name of the time zone of whoever is reminded.
    ///
    /// An application asks for a day or a week, sets its alarms, and asks again after that, and whenever one of the
    /// documents has changed. What was missed while it didn't run is found in the same way.
    pub fn between(&self, nodes: &NodeStore, from: &Time, until: &Time, zone: &str) -> Vec<Alarm> {
        let Some(thing) = nodes.node(self.about.node) else {
            return vec![];
        };
        let (from, until) = (from.value(), until.value());
        let viewer = find(zone);
        let found = match self.at.kind() {
            TimeKind::Moment | TimeKind::Clock => {
                let once = self.once(nodes, thing, viewer.as_ref());
                once.into_iter().collect()
            }
            _ if thing.has_type(TASK) => self.for_task(thing, viewer.as_ref()),
            _ => self.for_event(nodes, thing, from, until, zone, viewer.as_ref()),
        };
        let mut found: Vec<_> = found
            .into_iter()
            .filter(|(moment, ..)| (from..until).contains(moment))
            .filter_map(|(moment, name, occurrence)| {
                Some(Alarm {
                    moment: Time::moment(moment)?,
                    name: self.name.clone().unwrap_or_else(|| name.to_string()),
                    occurrence,
                })
            })
            .collect();
        found.sort_by_key(|alarm| alarm.moment.value());
        found
    }

    /// One that has a time of its own
    fn once<'a>(
        &self,
        nodes: &'a NodeStore,
        thing: NodeRef<'a>,
        viewer: Option<&TimeZone>,
    ) -> Option<(i64, &'a str, Option<Occurrence>)> {
        let name = if thing.has_type(CHANGE) {
            let event = Event::read(nodes, thing.parent()?.id())?;
            let occurrence = event.changed_by(thing.id())?;
            (occurrence.status(nodes) != "cancelled").then(|| occurrence.name(nodes))?
        } else {
            let is_known = thing.has_type(EVENT) || thing.has_type(TASK) && !is_done(thing);
            let is_on = thing.get::<&str>("status") != Some("cancelled");
            (is_known && is_on).then(|| thing.name())?
        };
        let moment = match self.at.kind() {
            TimeKind::Moment => self.at.value(),
            _ => Point::read(&self.at, None).moment(viewer)?,
        };
        Some((moment, name, None))
    }

    fn for_task<'a>(
        &self,
        task: NodeRef<'a>,
        viewer: Option<&TimeZone>,
    ) -> Vec<(i64, &'a str, Option<Occurrence>)> {
        let name = match self.relative_to {
            Side::Usual | Side::End => "due",
            Side::Start => "start",
            Side::Unknown => return vec![],
        };
        let time = task.get::<&Time>(name);
        let time = time.filter(|t| matches!(t.kind(), TimeKind::Day | TimeKind::Clock));
        let moment = time.and_then(|time| self.before(Point::read(time, None), viewer));
        let moment = moment.filter(|_| !is_done(task));
        moment.map(|m| (m, task.name(), None)).into_iter().collect()
    }

    fn for_event<'a>(
        &self,
        nodes: &'a NodeStore,
        thing: NodeRef<'a>,
        from: i64,
        until: i64,
        zone: &str,
        viewer: Option<&TimeZone>,
    ) -> Vec<(i64, &'a str, Option<Occurrence>)> {
        let times = if thing.has_type(CHANGE) {
            let event = thing.parent().and_then(|e| Event::read(nodes, e.id()));
            let time = event.and_then(|event| event.changed_by(thing.id()));
            time.into_iter().collect()
        } else if let Some(event) = Event::read(nodes, thing.id()) {
            let length = match self.at.kind() {
                TimeKind::LengthInDays => self.at.value().saturating_mul(MS_PER_DAY),
                _ => self.at.value(),
            };
            // All that start or end then, on any clock
            let from = from.saturating_sub(length);
            let until = until.saturating_sub(length);
            let from = on_clock(from.saturating_sub(2 * LARGEST_DIFFERENCE));
            let until = on_clock(until.saturating_add(2 * LARGEST_DIFFERENCE));
            event.between(&from, &until, zone)
        } else {
            vec![]
        };
        let found = times.into_iter().filter_map(|occurrence| {
            let point = match self.relative_to {
                Side::Usual | Side::Start => {
                    Point::read(&occurrence.start, occurrence.moment.as_ref())
                }
                Side::End => {
                    let end = occurrence.end.as_ref()?;
                    let mut end = Point::read(end, occurrence.end_moment.as_ref());
                    if occurrence.start.kind() == TimeKind::Day {
                        end.clock += MS_PER_DAY;
                    }
                    end
                }
                Side::Unknown => return None,
            };
            let moment = self.before(point, viewer)?;
            let is_on = occurrence.status(nodes) != "cancelled";
            is_on.then(|| (moment, occurrence.name(nodes), Some(occurrence)))
        });
        found.collect()
    }

    /// The moment that is as far from a point as `at` says
    fn before(&self, point: Point, viewer: Option<&TimeZone>) -> Option<i64> {
        match self.at.kind() {
            TimeKind::LengthInDays => {
                let days = self.at.value().checked_mul(MS_PER_DAY)?;
                let clock = point.clock.checked_add(days)?;
                let on_that_day = Point {
                    clock,
                    moment: None,
                    ..point
                };
                on_that_day.moment(viewer)
            }
            _ => point.moment(viewer)?.checked_add(self.at.value()),
        }
    }
}

impl Point {
    fn read(time: &Time, moment: Option<&Time>) -> Point {
        Point {
            clock: clock_of(time),
            zone: find(time.zone()),
            moment: moment.map(Time::value),
        }
    }

    /// Without a time zone, or with one that nobody knows, it is when the clock of the viewer shows it
    fn moment(&self, viewer: Option<&TimeZone>) -> Option<i64> {
        let zone = self.zone.as_ref().or(viewer);
        self.moment.or_else(|| to_moment(self.clock, zone?))
    }
}

fn is_done(task: NodeRef) -> bool {
    matches!(task.get("status"), Some("completed" | "cancelled"))
}

/// A time on the clock, which is the first or the last one if it is outside of all years
fn on_clock(milliseconds: i64) -> Time {
    let limit = || match milliseconds < 0 {
        true => Time::day(1, 1, 1),
        false => Time::day(9999, 12, 31),
    };
    let time = Time::clock(milliseconds, "").or_else(limit);
    time.expect("both days exist")
}
