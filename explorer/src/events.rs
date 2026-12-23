//! Changing when events take place, as in `docs/conventions/event.md`. `binc-conventions` finds the times.

use crate::conventions::{EVENT, EVENT_CHANGE, attribute, children, text, time};
use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::time::{Time, TimeKind};
use binc::transaction::Transaction;
use binc_conventions::event::{Event, Occurrence, Repeat};
use binc_repo::Repo;

const MS_PER_DAY: i64 = 86_400_000;
/// More times than anybody plans one by one
const MOST_TIMES: usize = 100_000;

/// The usual rules, without how long they apply
pub const RULES: [(&str, &str); 6] = [
    ("FREQ=DAILY", "Every day"),
    ("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", "Monday to Friday"),
    ("FREQ=WEEKLY", "Every week"),
    ("FREQ=WEEKLY;INTERVAL=2", "Every two weeks"),
    ("FREQ=MONTHLY", "Every month"),
    ("FREQ=YEARLY", "Every year"),
];

/// Milliseconds on the clock, where a day begins at midnight
fn clock_of(time: &Time) -> i64 {
    match time.kind() {
        TimeKind::Day => time.value() * MS_PER_DAY,
        _ => time.value(),
    }
}

/// The opposite, as a time like another one
fn time_like(like: &Time, clock: i64) -> Option<Time> {
    match like.kind() {
        TimeKind::Day => Time::new(TimeKind::Day, clock.div_euclid(MS_PER_DAY), ""),
        kind => Time::new(kind, clock, like.zone()),
    }
}

/// A time as people read it, such as `Mon 2027-01-11 18:00`
pub fn show_time(time: &Time) -> String {
    if !matches!(time.kind(), TimeKind::Day | TimeKind::Clock) {
        return time.to_string();
    }
    // 1970 began on a Thursday
    let day = clock_of(time).div_euclid(MS_PER_DAY);
    let weekday = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let weekday = weekday[(day + 3).rem_euclid(7) as usize];
    let text = time.to_string();
    let text = text.split('[').next().unwrap_or_default().replace('T', " ");
    let text = text.strip_suffix(":00").unwrap_or(&text);
    format!("{weekday} {text}")
}

/// From when until when, with the time zone if it isn't the one of whoever looks at it
pub fn show_occurrence(occurrence: &Occurrence, own_zone: &str) -> String {
    let start = show_time(&occurrence.start);
    let end = occurrence.end.as_ref().filter(|e| **e != occurrence.start);
    let end = end.map(|end| {
        let text = show_time(end);
        // Only the time if it ends on the same day
        let is_same_day = end.date() == occurrence.start.date();
        match text.rsplit_once(' ').filter(|_| is_same_day) {
            Some((_, time)) => format!("–{time}"),
            None => format!(" – {text}"),
        }
    });
    let zone = occurrence.start.zone();
    let zone = match zone.is_empty() || zone == own_zone {
        true => String::new(),
        false => format!(" ({zone})"),
    };
    format!("{start}{}{zone}", end.unwrap_or_default())
}

/// The next times from a day on, or the first ones if there are none in the next year. The latter is true then.
pub fn next_times(
    event: &Event,
    today: &Time,
    zone: &str,
    count: usize,
) -> (Vec<Occurrence>, bool) {
    let year = Time::new(TimeKind::Day, today.value() + 370, "");
    let mut next = year.map_or(vec![], |year| event.between(today, &year, zone));
    next.truncate(count);
    match next.is_empty() {
        true => (event.times().take(count).collect(), true),
        false => (next, false),
    }
}

/// A rule without `COUNT` and `UNTIL`
pub fn rule_without_end(rule: &str) -> String {
    let parts = rule.split(';');
    let parts = parts.filter(|p| !p.starts_with("COUNT=") && !p.starts_with("UNTIL="));
    parts.collect::<Vec<_>>().join(";")
}

/// How a rule ends, such as `COUNT=5`
pub fn end_of_rule(rule: &str) -> Option<&str> {
    let mut parts = rule.split(';');
    parts.find(|p| p.starts_with("COUNT=") || p.starts_with("UNTIL="))
}

/// The same rule with another end, or without one
pub fn with_end(rule: &str, end: Option<&str>) -> String {
    let rule = rule_without_end(rule);
    match end {
        Some(end) => format!("{rule};{end}"),
        None => rule,
    }
}

/// An event that has only a start and a rule. `None` if the rule can't be read.
fn planned(start: &Time, rule: &str) -> Option<Event> {
    let doc = Repo::new().create();
    let id = doc.transact(|tx| {
        let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
        tx.set_attribute(id, "start", start.clone())?;
        if !rule.is_empty() {
            tx.set_string(id, "repeat", rule)?;
        }
        Ok(id)
    });
    let event = Event::read(doc.view().nodes(), id.ok()?)?;
    (event.repeat() != Repeat::Unknown).then_some(event)
}

/// `UNTIL` in the form that belongs to the start, so that this is the last time. `None` if nobody knows the time zone.
fn until(last: &Time) -> Option<String> {
    let digits = |time: &Time| {
        let text = time.to_string();
        let text = text.split(['[', 'Z']).next().unwrap_or_default();
        // Fractions of a second have no place in it
        let text = text.split('.').next().unwrap_or_default();
        text.replace(['-', ':'], "")
    };
    if last.kind() == TimeKind::Clock && !last.zone().is_empty() {
        let moment = planned(last, "")?.times().next()?.moment?;
        return Some(format!("UNTIL={}Z", digits(&moment)));
    }
    Some(format!("UNTIL={}", digits(last)))
}

/// The end of a rule after which nothing happens after a day
pub fn end_on_day(start: &Time, rule: &str, day: &Time) -> Result<String, String> {
    let end = clock_of(day) + MS_PER_DAY;
    let event = planned(start, &rule_without_end(rule)).ok_or("This rule can't be read here")?;
    let times = event.times().take_while(|o| clock_of(&o.of) < end);
    let last = times.take(MOST_TIMES).last();
    let last = last.ok_or("The first time is after that day")?;
    until(&last.of).ok_or_else(|| format!("Nobody knows the time zone {}", start.zone()))
}

/// Another start for an event, with what has to move along: the times that are different, and the end of the rule
pub struct Moved {
    id: NodeId,
    start: Time,
    changes: Vec<(NodeId, Time)>,
    rule: Option<String>,
}

impl Moved {
    pub fn new(nodes: &NodeStore, id: NodeId, start: &Time) -> Moved {
        let mut moved = Moved {
            id,
            start: start.clone(),
            changes: vec![],
            rule: None,
        };
        let is_planned = |t: &&Time| matches!(t.kind(), TimeKind::Day | TimeKind::Clock);
        let Some(old) = time(nodes, id, "start").filter(is_planned) else {
            return moved;
        };
        let difference = clock_of(start) - clock_of(old);
        let changes = children(nodes, id, EVENT_CHANGE).into_iter();
        let changes = changes.filter_map(|change| {
            // One of another kind had no effect before
            let of = time(nodes, change, "of").filter(|of| of.kind() == old.kind())?;
            Some((change, time_like(start, clock_of(of) + difference)?))
        });
        moved.changes = changes.collect();
        let rule = text(nodes, id, "repeat").unwrap_or_default();
        if end_of_rule(rule).is_some_and(|end| end.starts_with("UNTIL=")) {
            // One that can't be read stays as it is
            let times = planned(old, rule).map(|event| event.times().take(MOST_TIMES).collect());
            let times: Vec<_> = times.unwrap_or_default();
            let last = times.last().filter(|_| times.len() < MOST_TIMES);
            let last = last.and_then(|o| time_like(start, clock_of(&o.of) + difference));
            let end = last.and_then(|last| until(&last));
            moved.rule = end.map(|end| with_end(rule, Some(&end)));
        }
        moved
    }

    pub fn apply(&self, tx: &mut Transaction) -> Result<(), Error> {
        tx.set_attribute(self.id, "start", self.start.clone())?;
        for (id, of) in &self.changes {
            tx.set_attribute(*id, "of", of.clone())?;
        }
        match &self.rule {
            Some(rule) => tx.set_string(self.id, "repeat", rule),
            None => Ok(()),
        }
    }
}

/// The node that changes a single time, which is made if there is none
pub fn change_of(tx: &mut Transaction, occurrence: &Occurrence) -> Result<NodeId, Error> {
    if let Some(last) = occurrence.changes.last() {
        return Ok(*last);
    }
    let id = tx.add_node(EVENT_CHANGE, occurrence.event)?;
    tx.set_attribute(id, "of", occurrence.of.clone())?;
    Ok(id)
}

/// Whether a change has an effect: it needs an `of` like the start
pub fn has_effect(nodes: &NodeStore, event: NodeId, change: NodeId) -> bool {
    let kind = |id, name| time(nodes, id, name).map(Time::kind);
    let of = kind(change, "of");
    of.is_some() && of == kind(event, "start")
}

/// Whether there is an empty text, which means that a single time has none
pub fn is_empty_text(nodes: &NodeStore, id: NodeId, name: &str) -> bool {
    attribute(nodes, id, name).is_some() && text(nodes, id, name) == Some("")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Time {
        text.parse().unwrap()
    }

    #[test]
    fn times_as_text() {
        assert_eq!(show_time(&at("2027-01-11")), "Mon 2027-01-11");
        assert_eq!(
            show_time(&at("2026-03-28T19:00[Europe/Berlin]")),
            "Sat 2026-03-28 19:00"
        );
        assert_eq!(
            show_time(&at("2026-03-29T19:00:05")),
            "Sun 2026-03-29 19:00:05"
        );
        let event = planned(&at("2026-03-28T19:00[Europe/Berlin]"), "").unwrap();
        let mut occurrence = event.times().next().unwrap();
        assert_eq!(
            show_occurrence(&occurrence, "Europe/Berlin"),
            "Sat 2026-03-28 19:00"
        );
        occurrence.end = Some(at("2026-03-28T20:30[Europe/Berlin]"));
        let text = "Sat 2026-03-28 19:00–20:30 (Europe/Berlin)";
        assert_eq!(show_occurrence(&occurrence, ""), text);
        occurrence.end = Some(at("2026-03-29T04:00[Europe/Berlin]"));
        let text = "Sat 2026-03-28 19:00 – Sun 2026-03-29 04:00";
        assert_eq!(show_occurrence(&occurrence, "Europe/Berlin"), text);
    }

    #[test]
    fn the_end_of_a_rule() {
        let end = |start: &str, day: &str| end_on_day(&at(start), "FREQ=DAILY;COUNT=2", &at(day));
        assert_eq!(end("2027-03-01", "2027-03-20").unwrap(), "UNTIL=20270320");
        assert_eq!(
            end("2027-03-01T10:00", "2027-03-20").unwrap(),
            "UNTIL=20270320T100000"
        );
        // Before and after summer time begins
        let start = "2027-03-01T10:00[Europe/Berlin]";
        assert_eq!(end(start, "2027-03-20").unwrap(), "UNTIL=20270320T090000Z");
        assert_eq!(end(start, "2027-03-30").unwrap(), "UNTIL=20270330T080000Z");
        assert!(end(start, "2027-02-28").is_err());
        assert!(end("2027-03-01T10:00[Example/Nowhere]", "2027-03-20").is_err());
    }

    #[test]
    fn a_rule_that_cannot_be_read_stays() {
        let rule = "FREQ=HOURLY;UNTIL=20270405";
        assert!(end_on_day(&at("2027-03-22"), rule, &at("2027-04-01")).is_err());
        let doc = Repo::new().create();
        let id = doc.transact(|tx| {
            let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
            tx.set_attribute(id, "start", at("2027-03-22"))?;
            tx.set_string(id, "repeat", rule)?;
            Ok(id)
        });
        let id = id.unwrap();
        let moved = Moved::new(doc.view().nodes(), id, &at("2027-03-29"));
        doc.transact(|tx| moved.apply(tx)).unwrap();
        assert_eq!(text(doc.view().nodes(), id, "repeat"), Some(rule));
    }

    /// Every time moves by the same, also over the change to summer time
    #[test]
    fn moving_all_times() {
        for (old, until, new) in [
            (
                "2027-03-22T10:00[Europe/Berlin]",
                "20270405T080000Z",
                "2027-03-23T09:30[Europe/Berlin]",
            ),
            (
                "2027-03-22T10:00[Europe/Berlin]",
                "20270405T080000Z",
                "2027-03-22T10:00[America/New_York]",
            ),
            (
                "2027-03-22T10:00[Europe/Berlin]",
                "20270405T080000Z",
                "2027-03-22",
            ),
            ("2027-03-22", "20270405", "2027-04-01T12:00"),
            (
                "2027-03-22T10:00",
                "20270405T100000",
                "2027-03-22T11:00[Europe/Berlin]",
            ),
        ] {
            let (old, new) = (at(old), at(new));
            let doc = Repo::new().create();
            let id = doc.transact(|tx| {
                let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
                tx.set_attribute(id, "start", old.clone())?;
                tx.set_string(id, "repeat", &format!("FREQ=WEEKLY;UNTIL={until}"))?;
                Ok(id)
            });
            let id = id.unwrap();
            let event = |doc: &binc_repo::DocHandle| Event::read(doc.view().nodes(), id).unwrap();
            let before: Vec<_> = event(&doc).times().collect();
            assert_eq!(before.len(), 3);
            let cancelled = doc.transact(|tx| {
                let change = change_of(tx, &before[1])?;
                tx.set_string(change, "status", "cancelled")
            });
            cancelled.unwrap();
            assert_eq!(event(&doc).times().count(), 2);

            let moved = Moved::new(doc.view().nodes(), id, &new);
            doc.transact(|tx| moved.apply(tx)).unwrap();
            let after: Vec<_> = event(&doc).times().map(|o| clock_of(&o.of)).collect();
            let difference = clock_of(&new) - clock_of(&old);
            let expected = [0, 2].map(|i: usize| clock_of(&before[i].of) + difference);
            assert_eq!(after, expected, "{old} to {new}");
        }
    }
}
