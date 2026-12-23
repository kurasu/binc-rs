//! Changing when events take place, as in `docs/conventions/event.md`, so that all applications write the same.
//!
//! A start is set with `Moved`, and never alone. For a single time, `change_of` has the node with its own values.

use crate::event::{CHANGE, Event, Occurrence, children, clock_of, time, time_like};
use crate::zone::{find, to_moment};
use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::time::{Time, TimeKind};
use binc::transaction::Transaction;

const MS_PER_DAY: i64 = 86_400_000;
/// More times than anybody plans one by one
const MOST_TIMES: usize = 100_000;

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
        let moment = to_moment(last.value(), &find(last.zone())?)?;
        return Some(format!("UNTIL={}Z", digits(&Time::moment(moment)?)));
    }
    Some(format!("UNTIL={}", digits(last)))
}

/// The end of a rule after which nothing happens after a day
pub fn end_on_day(start: &Time, rule: &str, day: &Time) -> Result<String, String> {
    let end = clock_of(day) + MS_PER_DAY;
    let event = Event::planned_from(start, &rule_without_end(rule))
        .ok_or("This rule can't be read here")?;
    let times = event.times().take_while(|o| clock_of(&o.of) < end);
    let last = times.take(MOST_TIMES).last();
    let last = last.ok_or("The first time is after that day")?;
    until(&last.of).ok_or_else(|| format!("Nobody knows the time zone {}", start.zone()))
}

/// Another start for an event, with what has to move along: the times that are different, and the end of the rule.
/// Otherwise the changes would mean other times, or none.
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
        let changes = children(nodes, id, CHANGE).into_iter();
        let changes = changes.filter_map(|change| {
            // One of another kind had no effect before
            let of = time(nodes, change, "of").filter(|of| of.kind() == old.kind())?;
            Some((change, time_like(start, clock_of(of) + difference)?))
        });
        moved.changes = changes.collect();
        let rule = nodes.string_attribute(id, "repeat").unwrap_or_default();
        if end_of_rule(rule).is_some_and(|end| end.starts_with("UNTIL=")) {
            // One that can't be read stays as it is
            let times = Event::planned_from(old, rule)
                .map(|event| event.times().take(MOST_TIMES).collect());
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
    let id = tx.add_node(CHANGE, occurrence.event)?;
    tx.set_attribute(id, "of", occurrence.of.clone())?;
    Ok(id)
}

/// Whether a change has an effect: it needs an `of` like the start
pub fn has_effect(nodes: &NodeStore, event: NodeId, change: NodeId) -> bool {
    let kind = |id, name| time(nodes, id, name).map(Time::kind);
    let of = kind(change, "of");
    of.is_some() && of == kind(event, "start")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EVENT;
    use binc::document::Document;

    fn at(text: &str) -> Time {
        text.parse().unwrap()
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
        let mut document = Document::default();
        let id = document.transact(|tx| {
            let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
            tx.set_attribute(id, "start", at("2027-03-22"))?;
            tx.set_string(id, "repeat", rule)?;
            Ok(id)
        });
        let id = id.unwrap();
        let moved = Moved::new(&document.nodes, id, &at("2027-03-29"));
        document.transact(|tx| moved.apply(tx)).unwrap();
        assert_eq!(document.nodes.string_attribute(id, "repeat"), Some(rule));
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
            let mut document = Document::default();
            let id = document.transact(|tx| {
                let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
                tx.set_attribute(id, "start", old.clone())?;
                tx.set_string(id, "repeat", &format!("FREQ=WEEKLY;UNTIL={until}"))?;
                Ok(id)
            });
            let id = id.unwrap();
            let event = |document: &Document| Event::read(&document.nodes, id).unwrap();
            let before: Vec<_> = event(&document).times().collect();
            assert_eq!(before.len(), 3);
            let cancelled = document.transact(|tx| {
                let change = change_of(tx, &before[1])?;
                tx.set_string(change, "status", "cancelled")
            });
            cancelled.unwrap();
            assert_eq!(event(&document).times().count(), 2);

            let moved = Moved::new(&document.nodes, id, &new);
            document.transact(|tx| moved.apply(tx)).unwrap();
            let after: Vec<_> = event(&document).times().map(|o| clock_of(&o.of)).collect();
            let difference = clock_of(&new) - clock_of(&old);
            let expected = [0, 2].map(|i: usize| clock_of(&before[i].of) + difference);
            assert_eq!(after, expected, "{old} to {new}");
        }
    }
}
