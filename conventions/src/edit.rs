//! Changing when events take place, as in `docs/conventions/event.md`, so that all applications write the same.
//!
//! A start is set with `Moved`, and never alone. For a single time, `change_of` has the node with its own values, and `Split`
//! makes another event of one time and all that follow.

use crate::bookmark::BOOKMARK;
use crate::event::{
    CHANGE, EVENT, Event, Occurrence, PARTICIPANT, children, clock_of, time, time_like,
};
use crate::reminder::REMINDER;
use crate::rule::{days_of_rule, move_days};
use crate::zone::{find, to_moment};
use binc::error::{Error, InvalidOperation};
use binc::node_id::NodeId;
use binc::node_store::{Node, NodeStore};
use binc::operation::Operation;
use binc::source::Reference;
use binc::time::{Time, TimeKind};
use binc::transaction::Transaction;
use uuid::Uuid;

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

/// Another start for an event, with what has to move along: the times that are different, and the weekdays and the end of
/// the rule. Otherwise the changes would mean other times, or none. Some rules can't move: ask `days_that_stay`.
pub struct Moved {
    id: NodeId,
    start: Time,
    changes: Vec<(NodeId, Time)>,
    rule: Option<String>,
    days_that_stay: Option<String>,
}

impl Moved {
    pub fn new(nodes: &NodeStore, id: NodeId, start: &Time) -> Moved {
        let mut moved = Moved {
            id,
            start: start.clone(),
            changes: vec![],
            rule: None,
            days_that_stay: None,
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
        let old_rule = nodes.string_attribute(id, "repeat").unwrap_or_default();
        let day = |time: &Time| clock_of(time).div_euclid(MS_PER_DAY);
        let mut rule = match move_days(old_rule, old, day(start) - day(old)) {
            Some(rule) => rule,
            None => {
                moved.days_that_stay = Some(days_of_rule(old_rule).join(";"));
                old_rule.to_string()
            }
        };
        if end_of_rule(old_rule).is_some_and(|end| end.starts_with("UNTIL=")) {
            // One that can't be read stays as it is
            let times = Event::planned_from(old, old_rule)
                .map(|event| event.times().take(MOST_TIMES).collect());
            let times: Vec<_> = times.unwrap_or_default();
            let last = times.last().filter(|_| times.len() < MOST_TIMES);
            let last = last.and_then(|o| time_like(start, clock_of(&o.of) + difference));
            if let Some(end) = last.and_then(|last| until(&last)) {
                rule = with_end(&rule, Some(&end));
            }
        }
        moved.rule = Some(rule).filter(|rule| rule != old_rule);
        moved
    }

    /// The parts of the rule that still mean the same days as before, although the start is on another one, such as
    /// `BYDAY=2TU` for each month. Then only the start moves to that day. Tell the user, or don't do it.
    pub fn days_that_stay(&self) -> Option<&str> {
        self.days_that_stay.as_deref()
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

/// A repeated event as two: the times before one of them stay, and that one and all that follow are in a new event, which can
/// then be changed without the others. Together they take place at the same times as before.
///
/// To also move the new ones, use [`Moved`] on the new event in the same transaction, with `tx.nodes()`.
pub struct Split {
    event: NodeId,
    /// The start of the new event
    start: Time,
    rule_before: String,
    rule_after: String,
}

impl Split {
    /// `of` is the first time of the new event, from [`Occurrence::of`]. The error is for the user.
    pub fn new(nodes: &NodeStore, event: NodeId, of: &Time) -> Result<Split, String> {
        let is_event = nodes.node(event).is_some_and(|node| node.has_type(EVENT));
        let is_planned = |t: &&Time| matches!(t.kind(), TimeKind::Day | TimeKind::Clock);
        let start = time(nodes, event, "start").filter(is_planned);
        let start = start.filter(|_| is_event).ok_or("This isn't an event")?;
        if nodes.get(event).is_some_and(|node| node.parent.is_none()) {
            return Err("There is no place for another event next to this one".into());
        }
        let rule = nodes.string_attribute(event, "repeat").unwrap_or_default();
        if rule.is_empty() {
            return Err("This event isn't repeated".into());
        }
        // The times of the rule, without any changes
        let planned = |rule: &str| {
            let times = Event::planned_from(start, rule)?;
            let times = times.times().map(|o| clock_of(&o.of));
            let times = times.take_while(|time| *time < clock_of(of));
            Some(times.take(MOST_TIMES).collect::<Vec<_>>())
        };
        let before = planned(rule).ok_or("This rule can't be read here")?;
        let is_next = || {
            let event = Event::planned_from(start, rule)?;
            let next = event.times().nth(before.len())?;
            Some(next.of.kind() == of.kind() && clock_of(&next.of) == clock_of(of))
        };
        if is_next() != Some(true) {
            return Err("The rule of this event doesn't have that time".into());
        }
        let Some(last) = before.last() else {
            return Err("This is the first time, so all of them would change".into());
        };

        // Nobody can write UNTIL without knowing the time zone. It also isn't exact if the start has parts of a second, or if
        // a whole day was skipped there.
        let until = time_like(start, *last).and_then(|last| until(&last));
        let until = until.map(|end| with_end(rule, Some(&end)));
        let is_exact = |rule: &String| {
            let times = Event::planned_from(start, rule);
            times.is_some_and(|event| event.times().take(before.len() + 1).count() == before.len())
        };
        let count = format!("COUNT={}", before.len());
        let rule_before = until.filter(is_exact);
        let rule_before = rule_before.unwrap_or_else(|| with_end(rule, Some(&count)));
        let count = end_of_rule(rule).and_then(|end| end.strip_prefix("COUNT="));
        let count = count.and_then(|count| count.parse::<usize>().ok());
        let rule_after = match count {
            Some(count) => with_end(rule, Some(&format!("COUNT={}", count - before.len()))),
            None => rule.to_string(),
        };
        Ok(Split {
            event,
            start: time_like(start, clock_of(of)).ok_or("This isn't a time")?,
            rule_before,
            rule_after,
        })
    }

    /// Returns the new event, which is right behind the other one. It has the same fields, tags, participants, bookmarks
    /// and reminders, and gets the changes of its times. Everything else in the event stays where it is, such as tasks,
    /// comments, files, and reminders that only happen once.
    pub fn apply(&self, tx: &mut Transaction) -> Result<NodeId, Error> {
        let old = node(tx, self.event)?;
        let parent = old.parent.ok_or(InvalidOperation::NodeNotFound(old.id))?;
        let siblings = node(tx, parent)?.children;
        let place = siblings.iter().position(|id| *id == old.id);
        let place = place.map_or(siblings.len(), |place| place + 1);
        let new = copy_node(tx, &old, parent, place, &["uid", "start", "repeat"])?;
        tx.set_string(new, "uid", &Uuid::new_v4().to_string())?;
        tx.set_attribute(new, "start", self.start.clone())?;
        tx.set_string(new, "repeat", &self.rule_after)?;
        tx.set_string(old.id, "repeat", &self.rule_before)?;

        for id in old.children {
            let child = tx.nodes().node(id);
            let is = |kind| child.is_some_and(|child| child.has_type(kind));
            // What is about something else doesn't belong to the event
            let is_here = child.is_some_and(|c| c.get::<&Reference>("about").is_none());
            let has_length = time(tx.nodes(), id, "at")
                .is_some_and(|at| matches!(at.kind(), TimeKind::Length | TimeKind::LengthInDays));
            if is(PARTICIPANT) || is_here && (is(BOOKMARK) || is(REMINDER) && has_length) {
                copy_tree(tx, id, new)?;
            } else if is(CHANGE) && has_effect(tx.nodes(), old.id, id) {
                let of = time(tx.nodes(), id, "of").map(clock_of);
                if of >= Some(clock_of(&self.start)) {
                    let place = node(tx, new)?.children.len();
                    tx.move_node(id, new, place)?;
                }
            }
        }
        Ok(new)
    }
}

fn node(tx: &Transaction, id: NodeId) -> Result<Node, Error> {
    let node = tx.nodes().get(id).cloned();
    Ok(node.ok_or(InvalidOperation::NodeNotFound(id))?)
}

/// Another node with the same type, name, tags, and attributes, except for some. It uses ids, because names can be missing.
fn copy_node(
    tx: &mut Transaction,
    from: &Node,
    parent: NodeId,
    index_in_parent: usize,
    without: &[&str],
) -> Result<NodeId, Error> {
    let node = tx.nodes().next_node_id();
    tx.apply(Operation::AddNode {
        id: node,
        node_type: from.type_id.unwrap_or(0),
        parent,
        index_in_parent,
    })?;
    if let Some(name) = from.get_name().filter(|name| !name.is_empty()) {
        tx.set_name(node, name)?;
    }
    let names = &tx.nodes().attribute_names;
    let without: Vec<_> = without.iter().map(|name| names.get_index(name)).collect();
    for entry in from.attributes.iter() {
        let attribute = entry.key;
        if without.contains(&Some(attribute)) {
            continue;
        }
        let value = entry.value.clone();
        tx.apply(Operation::SetAttribute {
            node,
            attribute,
            value,
        })?;
        if let Some(unit) = from.get_unit(attribute) {
            let unit = unit.clone();
            tx.apply(Operation::SetUnit {
                node,
                attribute,
                unit,
            })?;
        }
    }
    for tag in &from.tags {
        tx.apply(Operation::SetTag { node, tag: *tag })?;
    }
    Ok(node)
}

/// Copy a node and everything in it to the end of another one. What has a `uid` gets a new one.
fn copy_tree(tx: &mut Transaction, from: NodeId, to: NodeId) -> Result<(), Error> {
    // Not recursive, since it can be deeper than the stack
    let mut next = vec![(from, to)];
    while let Some((from, to)) = next.pop() {
        let from = node(tx, from)?;
        let place = node(tx, to)?.children.len();
        let copy = copy_node(tx, &from, to, place, &["uid"])?;
        if tx.nodes().string_attribute(from.id, "uid").is_some() {
            tx.set_string(copy, "uid", &Uuid::new_v4().to_string())?;
        }
        next.extend(from.children.iter().rev().map(|child| (*child, copy)));
    }
    Ok(())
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

    fn repeated(start: &str, rule: &str) -> (Document, NodeId) {
        let mut document = Document::default();
        let id = document.transact(|tx| {
            let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
            tx.set_attribute(id, "start", at(start))?;
            tx.set_string(id, "repeat", rule)?;
            Ok(id)
        });
        (document, id.unwrap())
    }

    #[test]
    fn the_rules_of_both_parts() {
        let split = |start: &str, rule: &str, of: &str| {
            let (document, id) = repeated(start, rule);
            Split::new(&document.nodes, id, &at(of)).map(|s| (s.rule_before, s.rule_after))
        };
        let check = |start, rule, of, before: &str, after: &str| {
            let expected = (before.to_string(), after.to_string());
            assert_eq!(split(start, rule, of), Ok(expected), "{start} {rule}");
        };
        let berlin = "2027-03-22T10:00[Europe/Berlin]";
        let weekly = "FREQ=WEEKLY";
        // Summer time begins between them
        let until = "FREQ=WEEKLY;UNTIL=20270329T080000Z";
        // The time zone of `of` doesn't count
        let of = "2027-04-05T10:00";
        check(berlin, weekly, of, until, weekly);
        let (count, rest) = ("FREQ=WEEKLY;COUNT=5", "FREQ=WEEKLY;COUNT=3");
        check(berlin, count, of, until, rest);
        let long = "FREQ=WEEKLY;UNTIL=20271231T120000Z";
        check(berlin, long, of, until, long);
        let days = "FREQ=MONTHLY;COUNT=3;BYMONTHDAY=31";
        check(
            "2027-01-05",
            days,
            "2027-03-31",
            "FREQ=MONTHLY;BYMONTHDAY=31;UNTIL=20270131",
            "FREQ=MONTHLY;BYMONTHDAY=31;COUNT=1",
        );
        // Without the time zone, or if UNTIL isn't exact, only the number can say it. Samoa had no 30 December 2011.
        for (start, of) in [
            (
                "2027-03-22T10:00[Example/Nowhere]",
                "2027-04-05T10:00[Example/Nowhere]",
            ),
            ("2027-03-22T10:00:00.500", "2027-04-05T10:00:00.500"),
        ] {
            check(start, weekly, of, "FREQ=WEEKLY;COUNT=2", weekly);
        }
        let (start, of) = ("2011-12-29T10:00[Pacific/Apia]", "2011-12-31T10:00");
        check(start, "FREQ=DAILY", of, "FREQ=DAILY;COUNT=2", "FREQ=DAILY");

        for (rule, of) in [
            (weekly, "2027-03-22T10:00"),
            (weekly, "2027-03-15T10:00"),
            (weekly, "2027-04-05T11:00"),
            (weekly, "2027-04-05"),
            ("FREQ=WEEKLY;COUNT=2", "2027-04-05T10:00"),
            ("every full moon", "2027-04-05T10:00"),
            ("", "2027-04-05T10:00"),
        ] {
            assert!(split(berlin, rule, of).is_err(), "{rule} {of}");
        }
    }

    #[test]
    fn what_goes_to_the_new_event() {
        let (mut document, id) = repeated("2027-03-01", "FREQ=DAILY;COUNT=6");
        let nodes = document.transact(|tx| {
            tx.set_name(id, "Rehearsal")?;
            tx.set_string(id, "uid", "old")?;
            tx.set_string(id, "location", "Room 1")?;
            tx.set_attribute_with_unit(id, "com.example.fee", 12.5, "EUR")?;
            tx.set_tag(id, "music")?;
            // An attribute, a type and a tag without a name
            let (node, attribute, value) = (id, 77, true.into());
            tx.apply(Operation::SetAttribute {
                node,
                attribute,
                value,
            })?;
            tx.apply(Operation::SetTag { node, tag: 78 })?;
            let change = |tx: &mut Transaction, of: &str, name: &str| {
                let id = tx.add_node(CHANGE, id)?;
                tx.set_attribute(id, "of", at(of))?;
                tx.set_name(id, name)?;
                Ok::<_, Error>(id)
            };
            let early = change(tx, "2027-03-02", "early")?;
            let late = change(tx, "2027-03-05", "late")?;
            let person = tx.add_node(PARTICIPANT, id)?;
            tx.set_name(person, "Ann")?;
            tx.set_string(person, "uid", "ann")?;
            let note = tx.add_node("com.example.note", person)?;
            tx.set_name(note, "vegetarian")?;
            tx.add_node("binc.task", id)?;
            tx.add_node(BOOKMARK, id)?;
            let remind = |tx: &mut Transaction, name: &str, when: &str| {
                let reminder = tx.add_node(REMINDER, id)?;
                tx.set_name(reminder, name)?;
                tx.set_attribute(reminder, "at", at(when))?;
                Ok::<_, Error>(reminder)
            };
            remind(tx, "before each", "-P1D")?;
            remind(tx, "once", "2027-03-01T08:00")?;
            let other = remind(tx, "about the change", "-P1D")?;
            tx.set_attribute(other, "about", Reference::here(early))?;
            change(tx, "2027-03-05", "later")?;
            change(tx, "2027-03-20", "one more")?;
            change(tx, "2027-03-05T10:00", "without an effect")?;
            tx.add_comment(id, None, 1, "Ann", "for the event")?;
            tx.add_comment(late, None, 1, "Ann", "for the day")?;
            tx.add_node(EVENT, NodeId::ROOT_NODE)?;
            Ok((early, late))
        });
        let (early, late) = nodes.unwrap();
        document.mark_synced();
        let before = binc::dump::dump_tree(&document.nodes);

        let new = document.transact(|tx| {
            let split = Split::new(tx.nodes(), id, &at("2027-03-04")).unwrap();
            split.apply(tx)
        });
        let new = new.unwrap();
        let nodes = &document.nodes;
        let root = nodes.node(NodeId::ROOT_NODE).unwrap();
        assert_eq!(root.children().position(|c| c.id() == new), Some(1));
        let (old, new) = (nodes.node(id).unwrap(), nodes.node(new).unwrap());
        assert_eq!(new.name(), "Rehearsal");
        assert_eq!(new.get::<&str>("location"), Some("Room 1"));
        assert_eq!(new.get::<f64>("com.example.fee"), Some(12.5));
        assert_eq!(new.unit("com.example.fee"), Some(&"EUR".into()));
        assert!(new.has_tag("music") && new.node().tags.contains(&78));
        assert!(new.node().get_attribute(77).is_some());
        assert_eq!(old.get::<&str>("uid"), Some("old"));
        assert!(Uuid::parse_str(new.get("uid").unwrap()).is_ok());

        let names = |node: binc::node_ref::NodeRef| -> Vec<_> {
            node.children().map(|c| c.name().to_string()).collect()
        };
        let stays = [
            "early",
            "Ann",
            "",
            "",
            "before each",
            "once",
            "about the change",
        ];
        assert_eq!(names(old)[..7], stays);
        assert_eq!(names(old)[7..], ["without an effect"]);
        let copied = ["late", "Ann", "", "before each", "later", "one more"];
        assert_eq!(names(new), copied);
        assert_eq!(nodes.node(early).unwrap().parent().unwrap().id(), id);
        assert_eq!(nodes.node(late).unwrap().comments().count(), 1);
        assert_eq!((old.comments().count(), new.comments().count()), (1, 0));
        let ann = new.children().nth(1).unwrap();
        assert_eq!(names(ann), ["vegetarian"]);
        assert!(ann.get::<&str>("uid").is_some_and(|uid| uid != "ann"));

        document.undo();
        assert_eq!(binc::dump::dump_tree(&document.nodes), before);
    }

    /// As when somebody drags one of them to another day, and wants to move all that follow
    #[test]
    fn splitting_and_moving() {
        let rule = "FREQ=WEEKLY;BYDAY=MO;COUNT=4";
        let (mut document, id) = repeated("2027-03-01T10:00", rule);
        let new = document.transact(|tx| {
            let new = Split::new(tx.nodes(), id, &at("2027-03-15T10:00")).unwrap();
            let new = new.apply(tx)?;
            Moved::new(tx.nodes(), new, &at("2027-03-16T09:00")).apply(tx)?;
            Ok(new)
        });
        let times = |id| -> Vec<_> {
            let event = Event::read(&document.nodes, id).unwrap();
            event.times().map(|o| o.start.to_string()).collect()
        };
        assert_eq!(times(id), ["2027-03-01T10:00:00", "2027-03-08T10:00:00"]);
        let expected = ["2027-03-16T09:00:00", "2027-03-23T09:00:00"];
        assert_eq!(times(new.unwrap()), expected);
    }

    /// An event with a rule, and the same after its start has moved
    fn move_start(old: &str, rule: &str, new: &str) -> (Event, Event, String, Option<String>) {
        let mut document = Document::default();
        let id = document.transact(|tx| {
            let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
            tx.set_attribute(id, "start", at(old))?;
            tx.set_string(id, "repeat", rule)?;
            Ok(id)
        });
        let id = id.unwrap();
        let before = Event::read(&document.nodes, id).unwrap();
        let moved = Moved::new(&document.nodes, id, &at(new));
        document.transact(|tx| moved.apply(tx)).unwrap();
        let after = Event::read(&document.nodes, id).unwrap();
        let rule = document.nodes.string_attribute(id, "repeat").unwrap();
        let stays = moved.days_that_stay().map(str::to_string);
        (before, after, rule.to_string(), stays)
    }

    #[test]
    fn weekdays_move_along() {
        // 1 March 2027 is a Monday
        let rule = |rule: &str, new: &str| {
            let (_, _, rule, stays) = move_start("2027-03-01T10:00", rule, new);
            assert_eq!(stays, None);
            rule
        };
        let weekly = "FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4";
        let tuesday = "2027-03-02T10:00";
        assert_eq!(rule(weekly, tuesday), "FREQ=WEEKLY;BYDAY=TU,TH;COUNT=4");
        assert_eq!(
            rule(weekly, "2027-02-28T10:00"),
            "FREQ=WEEKLY;BYDAY=SU,TU;COUNT=4"
        );
        assert_eq!(rule(weekly, "2027-03-01T12:00"), weekly);
        assert_eq!(rule(weekly, "2027-03-08T10:00"), weekly);
        // Only two hours, but on the next day
        let late = move_start("2027-03-01T23:00", weekly, "2027-03-02T01:00");
        assert_eq!(late.2, "FREQ=WEEKLY;BYDAY=TU,TH;COUNT=4");
        // The last time is on Friday, 12 March
        assert_eq!(
            rule(
                "FREQ=WEEKLY;BYDAY=MO,FR;UNTIL=20270313T100000",
                "2027-03-02T09:00"
            ),
            "FREQ=WEEKLY;BYDAY=TU,SA;UNTIL=20270313T090000"
        );
        // The first day of the week only matters if Sunday would get into the week before
        assert_eq!(
            rule("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE", tuesday),
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH"
        );
        let split = "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU";
        let moved = "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,MO;WKST=TU";
        assert_eq!(rule(split, tuesday), moved);
        let back = move_start(tuesday, moved, "2027-03-01T10:00");
        assert_eq!(back.2, split);
    }

    #[test]
    fn days_that_stay() {
        for (rule, days) in [
            ("FREQ=MONTHLY;BYDAY=1MO", "BYDAY=1MO"),
            ("FREQ=MONTHLY;BYMONTHDAY=1,15", "BYMONTHDAY=1,15"),
            (
                "FREQ=WEEKLY;BYMONTH=3,4;BYDAY=MO;COUNT=9",
                "BYMONTH=3,4;BYDAY=MO",
            ),
            ("FREQ=WEEKLY;BYDAY=MO;BYHOUR=9", "BYDAY=MO;BYHOUR=9"),
        ] {
            let (_, _, after, stays) = move_start("2027-03-01", rule, "2027-03-02");
            assert_eq!((after.as_str(), stays.as_deref()), (rule, Some(days)));
            // On the same day, there is nothing to say
            let (_, _, after, stays) = move_start("2027-03-01", rule, "2027-03-01T10:00");
            assert_eq!((after.as_str(), stays), (rule, None));
        }
        let (_, _, _, stays) = move_start("2027-03-01", "FREQ=MONTHLY", "2027-03-02");
        assert_eq!(stays, None);
    }

    /// Also if weeks are left out, have positions, or begin on another day, and if the start isn't one of the weekdays
    #[test]
    fn all_weekdays_move_by_the_same() {
        let days = ["MO", "SU", "MO,WE", "TU,SA,SU", "FR,MO", "MO,TU,WE,TH,FR"];
        let others = [
            "",
            ";WKST=SU",
            ";WKST=TH",
            ";BYSETPOS=1",
            ";BYSETPOS=2,-1;WKST=WE",
        ];
        for frequency in ["DAILY", "WEEKLY"] {
            for interval in 1..=3 {
                for (days, other) in days.iter().flat_map(|d| others.map(|o| (d, o))) {
                    let rule = format!("FREQ={frequency};INTERVAL={interval};BYDAY={days}{other}");
                    for first in 1..=7 {
                        for by in -8..=8 {
                            let start = Time::day(2027, 3, first).unwrap();
                            let new = Time::new(TimeKind::Day, start.value() + by, "").unwrap();
                            let (before, after, moved, stays) =
                                move_start(&start.to_string(), &rule, &new.to_string());
                            assert_eq!(stays, None);
                            let times = |event: &Event, by| -> Vec<_> {
                                event.times().take(12).map(|o| o.of.value() + by).collect()
                            };
                            let expected = times(&before, by);
                            assert_eq!(times(&after, 0), expected, "{rule} to {moved}, {start}");
                        }
                    }
                }
            }
        }
    }
}
