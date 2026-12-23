//! Showing when events take place. `binc-conventions` finds the times, and has the edits.

use crate::conventions::{attribute, text};
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::time::{Time, TimeKind};
use binc_conventions::event::{Event, Occurrence};

const MS_PER_DAY: i64 = 86_400_000;

/// The usual rules, without how long they apply
pub const RULES: [(&str, &str); 6] = [
    ("FREQ=DAILY", "Every day"),
    ("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", "Monday to Friday"),
    ("FREQ=WEEKLY", "Every week"),
    ("FREQ=WEEKLY;INTERVAL=2", "Every two weeks"),
    ("FREQ=MONTHLY", "Every month"),
    ("FREQ=YEARLY", "Every year"),
];

/// A time as people read it, such as `Mon 2027-01-11 18:00`
pub fn show_time(time: &Time) -> String {
    if !matches!(time.kind(), TimeKind::Day | TimeKind::Clock) {
        return time.to_string();
    }
    // 1970 began on a Thursday
    let day = match time.kind() {
        TimeKind::Day => time.value(),
        _ => time.value().div_euclid(MS_PER_DAY),
    };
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

/// Whether there is an empty text, which means that a single time has none
pub fn is_empty_text(nodes: &NodeStore, id: NodeId, name: &str) -> bool {
    attribute(nodes, id, name).is_some() && text(nodes, id, name) == Some("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::document::Document;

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
        let mut document = Document::default();
        let id = document.transact(|tx| {
            let id = tx.add_node("binc.event", NodeId::ROOT_NODE)?;
            tx.set_attribute(id, "start", at("2026-03-28T19:00[Europe/Berlin]"))?;
            Ok(id)
        });
        let event = Event::read(&document.nodes, id.unwrap()).unwrap();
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
}
