//! How long a calendar takes for one month of 10,000 events that repeat since 2010, on one core:
//! `cargo run --release -p binc-conventions --example speed`

use binc::document::Document;
use binc::node_id::NodeId;
use binc::time::Time;
use binc_conventions::event::{EVENT, Event};
use std::time::Instant;

const COUNT: usize = 10_000;

fn main() {
    let (from, until) = (
        Time::day(2026, 3, 1).unwrap(),
        Time::day(2026, 4, 1).unwrap(),
    );
    for rule in [
        "",
        "FREQ=DAILY",
        "FREQ=WEEKLY;BYDAY=MO,WE",
        "FREQ=MONTHLY;BYDAY=-1FR",
        "FREQ=YEARLY",
        "FREQ=WEEKLY;UNTIL=20301231T000000Z",
        "FREQ=DAILY;COUNT=10000",
        "FREQ=DAILY;COUNT=999999999",
    ] {
        let mut document = Document::default();
        let start: Time = "2010-03-05T09:00[Europe/Berlin]".parse().unwrap();
        let events = document.transact(|tx| {
            let mut events = vec![];
            for _ in 0..COUNT {
                let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
                tx.set_attribute(id, "start", start.clone())?;
                tx.set_attribute(id, "duration", Time::length(3_600_000))?;
                tx.set_string(id, "repeat", rule)?;
                events.push(id);
            }
            Ok(events)
        });
        let events = events.unwrap();
        let begin = Instant::now();
        let read = |id: &NodeId| Event::read(&document.nodes, *id).unwrap();
        let events: Vec<_> = events.iter().map(read).collect();
        let reading = begin.elapsed();
        let begin = Instant::now();
        let zone = "America/New_York";
        let find = |e: &Event| e.between(&from, &until, zone);
        let found: Vec<_> = events.iter().flat_map(find).collect();
        let finding = begin.elapsed();
        let begin = Instant::now();
        let shown = found.iter().map(|o| o.on_clock_of(zone).0.value());
        std::hint::black_box(shown.sum::<i64>());
        let showing = begin.elapsed();
        let count = found.len();
        println!(
            "{rule:36} read {reading:8.1?}  month {finding:8.1?}  clock {showing:8.1?}  {count} times"
        );
    }
}
