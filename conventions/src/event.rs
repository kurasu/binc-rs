//! When an event takes place, as in `docs/conventions/event.md`

use crate::place::{LOCATION, Named};
use crate::rule::{Rule, Times};
use crate::zone::{find, to_clock, to_moment};
use binc::node_id::NodeId;
use binc::node_ref::NodeRef;
use binc::node_store::NodeStore;
use binc::source::Reference;
use binc::time::{Time, TimeKind};
use jiff::tz::TimeZone;
use std::collections::BTreeMap;
use std::collections::btree_map;
use std::iter::Peekable;

pub const EVENT: &str = "binc.event";
pub const CHANGE: &str = "binc.event.change";
pub const PARTICIPANT: &str = "binc.participant";

pub(crate) const MS_PER_DAY: i64 = 86_400_000;
/// More than the difference between any two clocks, and all that they are changed by
pub(crate) const LARGEST_DIFFERENCE: i64 = 2 * MS_PER_DAY;

/// Whether there is a rule for repeating
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    No,
    Yes,
    /// Show it as text. Only the start and the changes are known.
    Unknown,
}

/// What decides when an event takes place. It is a copy, so it has to be read again after the document has changed.
#[derive(Debug, Clone)]
pub struct Event {
    id: NodeId,
    start: Start,
    durations: Durations,
    repeat: Repeat,
    rule: Option<Rule>,
    /// By the time that they change, each in the order of the nodes
    changes: BTreeMap<i64, Vec<Change>>,
}

/// One time at which an event takes place
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub event: NodeId,
    /// When it would be without any change. A new change for this time gets it as `of`.
    pub of: Time,
    /// When it is, as a clock shows it: if it skips the time, this is the one that it shows instead.
    pub start: Time,
    /// `None` if it has no end. For days, it is the last one, which belongs to it.
    pub end: Option<Time>,
    /// The start in UTC. `None` for days and without a time zone, or if that is not known here.
    pub moment: Option<Time>,
    /// The end in UTC, if that is known
    pub end_moment: Option<Time>,
    /// The nodes that change this time. The last one wins.
    pub changes: Vec<NodeId>,
}

/// The same with numbers, on its own clock and in UTC. The end of a day is midnight.
struct Timed {
    occurrence: Occurrence,
    start: i64,
    end: Option<i64>,
    moment: Option<i64>,
    end_moment: Option<i64>,
}

#[derive(Debug, Clone)]
struct Change {
    id: NodeId,
    start: Option<Start>,
    durations: Durations,
    is_cancelled: Option<bool>,
}

#[derive(Debug, Clone)]
struct Start {
    time: Time,
    zone: Option<TimeZone>,
}

/// What it is for something that starts on a day, and for a time on the clock
#[derive(Debug, Clone, Default)]
struct Durations {
    for_days: Option<Time>,
    for_clock: Option<Time>,
}

pub(crate) fn time<'a>(nodes: &'a NodeStore, id: NodeId, name: &str) -> Option<&'a Time> {
    nodes.node(id)?.get(name)
}

/// The nodes of a type that are directly in another one
pub(crate) fn children(nodes: &NodeStore, id: NodeId, kind: &str) -> Vec<NodeId> {
    let children = nodes.node(id).into_iter().flat_map(NodeRef::children);
    let children = children.filter(|child| child.has_type(kind));
    children.map(NodeRef::id).collect()
}

/// Milliseconds on the clock, where a day begins at midnight
pub(crate) fn clock_of(time: &Time) -> i64 {
    match time.kind() {
        TimeKind::Day => time.value() * MS_PER_DAY,
        _ => time.value(),
    }
}

/// The opposite, as a time of the same kind and in the same zone as another one
pub(crate) fn time_like(like: &Time, clock: i64) -> Option<Time> {
    match like.kind() {
        TimeKind::Day => Time::new(TimeKind::Day, clock.div_euclid(MS_PER_DAY), ""),
        kind => Time::new(kind, clock, like.zone()),
    }
}

impl Start {
    /// `None` if it isn't a planned time
    fn read(nodes: &NodeStore, id: NodeId) -> Option<Start> {
        let time = time(nodes, id, "start")?;
        let is_planned = matches!(time.kind(), TimeKind::Day | TimeKind::Clock);
        is_planned.then(|| Start {
            time: time.clone(),
            zone: find(time.zone()),
        })
    }

    fn is_day(&self) -> bool {
        self.time.kind() == TimeKind::Day
    }
}

impl Durations {
    fn read(nodes: &NodeStore, id: NodeId) -> Durations {
        let found = time(nodes, id, "duration").filter(|t| t.value() > 0);
        let of_kind = |kinds: &[TimeKind]| found.filter(|t| kinds.contains(&t.kind())).cloned();
        Durations {
            for_days: of_kind(&[TimeKind::LengthInDays]),
            for_clock: of_kind(&[TimeKind::LengthInDays, TimeKind::Length]),
        }
    }

    fn for_start(&self, start: &Start) -> Option<&Time> {
        match start.is_day() {
            true => self.for_days.as_ref(),
            false => self.for_clock.as_ref(),
        }
    }
}

impl Event {
    /// `None` if it isn't an event, or if it has no start and so isn't in any calendar
    pub fn read(nodes: &NodeStore, id: NodeId) -> Option<Event> {
        let kind = nodes.type_names.get_index(EVENT)?;
        let node = nodes.get(id).filter(|n| n.type_id == Some(kind))?;
        let start = Start::read(nodes, id)?;
        let text = nodes.string_attribute(id, "repeat").unwrap_or("");
        let rule = Rule::parse(text, &start.time, start.zone.as_ref());
        let mut changes = BTreeMap::<i64, Vec<Change>>::new();
        for id in children(nodes, id, CHANGE) {
            // The time zone doesn't count
            let of = time(nodes, id, "of").filter(|of| of.kind() == start.time.kind());
            if let Some(of) = of {
                let status = nodes.string_attribute(id, "status");
                changes.entry(clock_of(of)).or_default().push(Change {
                    id,
                    start: Start::read(nodes, id),
                    durations: Durations::read(nodes, id),
                    is_cancelled: status.filter(|s| !s.is_empty()).map(|s| s == "cancelled"),
                });
            }
        }
        Some(Event {
            id: node.id,
            durations: Durations::read(nodes, id),
            repeat: match (&rule, text) {
                (Some(_), _) => Repeat::Yes,
                (None, "") => Repeat::No,
                (None, _) => Repeat::Unknown,
            },
            start,
            rule,
            changes,
        })
    }

    /// An event of no document, which only has a start and a rule. `None` if the rule can't be read.
    pub(crate) fn planned_from(start: &Time, rule: &str) -> Option<Event> {
        let zone = find(start.zone());
        let is_repeated = !rule.is_empty();
        let rule = Rule::parse(rule, start, zone.as_ref());
        if is_repeated && rule.is_none() {
            return None;
        }
        Some(Event {
            id: NodeId::ROOT_NODE,
            start: Start {
                time: start.clone(),
                zone,
            },
            durations: Durations::default(),
            repeat: match is_repeated {
                true => Repeat::Yes,
                false => Repeat::No,
            },
            rule,
            changes: BTreeMap::new(),
        })
    }

    pub fn id(&self) -> NodeId {
        self.id
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    /// All times at which it takes place, in the order that they had before any change, without those that are cancelled.
    /// **There can be no end.** To show a week or a month, use `between`, which doesn't look at all times before that.
    pub fn times(&self) -> impl Iterator<Item = Occurrence> {
        let all = AllTimes {
            planned: self.planned(i64::MIN, i64::MAX).peekable(),
            changed: self.changes.iter().peekable(),
        };
        all.filter_map(|(of, changes)| Some(self.occurrence(of, changes)?.occurrence))
    }

    /// The time that a node of type `binc.event.change` in it is for. `None` if that is cancelled, or if it has no effect.
    pub fn changed_by(&self, change: NodeId) -> Option<Occurrence> {
        let is_here = |changes: &Vec<Change>| changes.iter().any(|c| c.id == change);
        let (of, changes) = self.changes.iter().find(|(_, c)| is_here(c))?;
        Some(self.occurrence(*of, changes)?.occurrence)
    }

    /// The times at which it takes place in some days, in order. `from` and `until` are days, or times on the clock, of
    /// whoever looks at it, and `zone` is the name of their time zone. `until` doesn't belong to it.
    pub fn between(&self, from: &Time, until: &Time, zone: &str) -> Vec<Occurrence> {
        let viewer = Viewer {
            from: clock_of(from),
            until: clock_of(until),
            zone: find(zone).and_then(|zone| {
                let from = to_moment(clock_of(from), &zone)?;
                let until = to_moment(clock_of(until), &zone)?;
                Some((zone, from, until))
            }),
        };
        let duration = self.durations.for_start(&self.start);
        let duration = duration.map_or(0, |d| match d.kind() {
            TimeKind::LengthInDays => d.value().saturating_mul(MS_PER_DAY),
            _ => d.value(),
        });
        // A day without a duration is as long as one
        let longest = duration.max(MS_PER_DAY).saturating_add(LARGEST_DIFFERENCE);
        let first = viewer.from.saturating_sub(longest);
        let last = viewer.until.saturating_add(LARGEST_DIFFERENCE);

        // Those with changes can have come from anywhere
        let planned = self.planned(first, last);
        let unchanged = planned.filter(|of| !self.changes.contains_key(of));
        let unchanged = unchanged.filter_map(|of| self.occurrence(of, &[]));
        let mut changes = self.changes.iter();
        let changed = std::iter::from_fn(|| changes.next());
        let changed = changed.filter_map(|(of, changes)| self.occurrence(*of, changes));
        let all = unchanged.chain(changed);
        let mut found: Vec<_> = all
            .filter_map(|o| Some((viewer.start_if_visible(&o)?, o.occurrence)))
            .collect();
        found.sort_by_key(|(start, o)| (*start, clock_of(&o.of)));
        found.into_iter().map(|(_, o)| o).collect()
    }

    /// The times of the rule from about `from` to `until`, on the clock. The start is always there.
    fn planned(&self, from: i64, until: i64) -> Planned<'_> {
        let start = clock_of(&self.start.time);
        match &self.rule {
            Some(rule) => Planned::Rule(rule.times(start, from, until)),
            None => Planned::Once(Some(start)),
        }
    }

    /// `None` if it is cancelled
    fn occurrence(&self, of: i64, changes: &[Change]) -> Option<Timed> {
        let mut latest = changes.iter().rev();
        if latest.find_map(|c| c.is_cancelled) == Some(true) {
            return None;
        }
        let planned = time_like(&self.start.time, of)?;
        let moved = changes.iter().rev().find_map(|c| c.start.as_ref());
        let start = moved.unwrap_or(&self.start);
        let time = moved.map_or(of, |s| clock_of(&s.time));
        let mut durations = changes.iter().rev().map(|c| &c.durations);
        let duration = durations
            .find_map(|d| d.for_start(start))
            .or(self.durations.for_start(start));

        let zone = start.zone.as_ref();
        let moment = zone.and_then(|zone| to_moment(time, zone));
        // What the clock shows then, or the time itself if nobody knows when that is
        let shown = |moment: Option<i64>, time: i64| {
            let shown = moment.zip(zone).and_then(|(m, zone)| to_clock(m, zone));
            shown.unwrap_or(time)
        };
        let shown_start = shown(moment, time);
        let end = match duration.map(|d| (d.kind(), d.value())) {
            Some((TimeKind::LengthInDays, days)) => {
                let end = days.saturating_mul(MS_PER_DAY).saturating_add(time);
                Some((zone.and_then(|zone| to_moment(end, zone)), end))
            }
            Some((_, length)) => {
                let moment = moment.map(|m| m.saturating_add(length));
                Some((moment, time.saturating_add(length)))
            }
            None if start.is_day() => Some((None, time.saturating_add(MS_PER_DAY))),
            None => None,
        };
        let shown_end = end.map(|(moment, end)| shown(moment, end));
        let end_moment = end.and_then(|(moment, _)| moment);
        let last = if start.is_day() { MS_PER_DAY } else { 0 };
        let occurrence = Occurrence {
            event: self.id,
            of: planned,
            start: time_like(&start.time, shown_start)?,
            end: shown_end.and_then(|end| time_like(&start.time, end - last)),
            moment: moment.and_then(Time::moment),
            end_moment: end_moment.and_then(Time::moment),
            changes: changes.iter().map(|c| c.id).collect(),
        };
        Some(Timed {
            occurrence,
            start: shown_start,
            end: shown_end,
            moment,
            end_moment,
        })
    }
}

enum Planned<'a> {
    Rule(Times<'a>),
    Once(Option<i64>),
}

impl Iterator for Planned<'_> {
    type Item = i64;

    fn next(&mut self) -> Option<i64> {
        match self {
            Planned::Rule(times) => times.next(),
            Planned::Once(time) => time.take(),
        }
    }
}

/// The times of the rule, and in between those that only have a change
struct AllTimes<'a> {
    planned: Peekable<Planned<'a>>,
    changed: Peekable<btree_map::Iter<'a, i64, Vec<Change>>>,
}

impl<'a> Iterator for AllTimes<'a> {
    type Item = (i64, &'a [Change]);

    fn next(&mut self) -> Option<Self::Item> {
        let planned = self.planned.peek().copied();
        let is_next = |of: i64| planned.is_none_or(|planned| of <= planned);
        match self.changed.next_if(|(of, _)| is_next(**of)) {
            Some((of, changes)) => {
                self.planned.next_if_eq(of);
                Some((*of, changes))
            }
            None => Some((self.planned.next()?, &[])),
        }
    }
}

/// Somebody who looks at some days
struct Viewer {
    from: i64,
    until: i64,
    /// Also the moments when these days begin and end there
    zone: Option<(TimeZone, i64, i64)>,
}

impl Viewer {
    /// When something begins on the clock of the viewer, if it is in these days
    fn start_if_visible(&self, timed: &Timed) -> Option<i64> {
        // Without an end, it is still there at its start
        let is_in = |start: i64, end: Option<i64>, from: i64, until: i64| {
            start < until && (start >= from || end.is_some_and(|end| end > from))
        };
        match timed.moment.zip(self.zone.as_ref()) {
            Some((moment, (zone, from, until))) => {
                let is_visible = is_in(moment, timed.end_moment, *from, *until);
                to_clock(moment, zone).filter(|_| is_visible)
            }
            // Days and times without a zone are the same everywhere
            None => is_in(timed.start, timed.end, self.from, self.until).then_some(timed.start),
        }
    }
}

impl Occurrence {
    /// The start and the end on the clock of whoever looks at it, for example to draw them. `zone` is the name of their time
    /// zone. Days and times without a zone are the same everywhere, and so is what nobody knows the moment of.
    pub fn on_clock_of(&self, zone: &str) -> (Time, Option<Time>) {
        let same = (self.start.clone(), self.end.clone());
        let Some((moment, known)) = self.moment.as_ref().zip(find(zone)) else {
            return same;
        };
        let shown = |moment: &Time| {
            let clock = to_clock(moment.value(), &known)?;
            Time::new(TimeKind::Clock, clock, zone)
        };
        match shown(moment) {
            Some(start) => (start, self.end_moment.as_ref().and_then(shown)),
            None => same,
        }
    }

    /// The name at this time
    pub fn name<'a>(&self, nodes: &'a NodeStore) -> &'a str {
        let name = |id: &NodeId| nodes.get(*id)?.get_name().filter(|n| !n.is_empty());
        let changed = self.changes.iter().rev().find_map(name);
        changed.or_else(|| name(&self.event)).unwrap_or("")
    }

    pub fn status<'a>(&self, nodes: &'a NodeStore) -> &'a str {
        let status = |id: &NodeId| {
            nodes
                .string_attribute(*id, "status")
                .filter(|s| !s.is_empty())
        };
        let changed = self.changes.iter().rev().find_map(status);
        changed
            .or_else(|| status(&self.event))
            .unwrap_or("confirmed")
    }

    /// Where it is at this time. A change that only has a text is somewhere else, and not at the place of the event.
    pub fn location<'a>(&self, nodes: &'a NodeStore) -> Option<Named<'a>> {
        let location = |id: &NodeId| LOCATION.fields(nodes, *id);
        let changed = self.changes.iter().rev().find_map(location);
        changed
            .or_else(|| location(&self.event))
            .and_then(Named::unless_empty)
    }

    /// `text` at this time, or another string. `None` if there is none, or if a change has made it empty. For the location,
    /// use `location`, which also knows places.
    pub fn string<'a>(&self, nodes: &'a NodeStore, attribute: &str) -> Option<&'a str> {
        let string = |id: &NodeId| nodes.string_attribute(*id, attribute);
        let changed = self.changes.iter().rev().find_map(string);
        changed
            .or_else(|| string(&self.event))
            .filter(|s| !s.is_empty())
    }

    /// Those who take part at this time, as nodes of type `binc.participant`. One in a change takes the place of the same
    /// person in the event.
    pub fn participants(&self, nodes: &NodeStore) -> Vec<NodeId> {
        let mut found = children(nodes, self.event, PARTICIPANT);
        for change in &self.changes {
            for id in children(nodes, *change, PARTICIPANT) {
                match found
                    .iter()
                    .position(|other| is_same_person(nodes, *other, id))
                {
                    Some(place) => found[place] = id,
                    None => found.push(id),
                }
            }
        }
        found
    }
}

fn is_same_person(nodes: &NodeStore, a: NodeId, b: NodeId) -> bool {
    let person = |id| {
        let reference = nodes.node(id)?.get::<&Reference>("person")?;
        Some(match reference.source {
            Some(source) => (Some(source), reference.node),
            None => (None, nodes.resolve(reference.node)),
        })
    };
    let name = |id| nodes.node(id).map(NodeRef::name).unwrap_or_default();
    match (person(a), person(b)) {
        (None, None) => name(a) == name(b),
        (a, b) => a == b,
    }
}
