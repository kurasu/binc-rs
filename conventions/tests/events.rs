//! With the example files of the conventions, and with random events that the reader in Python also reads

use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::node_id::NodeId;
use binc::source::Reference;
use binc::time::{Time, TimeKind};
use binc::transaction::Transaction;
use binc_conventions::edit::Split;
use binc_conventions::event::{CHANGE, EVENT, Event, Occurrence, PARTICIPANT, Repeat};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const DAY: i64 = 86_400_000;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn time(text: &str) -> Time {
    text.parse().unwrap()
}

/// The first ten times of an event as in the `.json` files, but with the names of the people instead of their nodes
fn times(document: &Document, id: NodeId) -> Value {
    let nodes = &document.nodes;
    let Some(event) = Event::read(nodes, id) else {
        return Value::Null;
    };
    let unchanged = |o: &Occurrence| Occurrence {
        changes: vec![],
        ..o.clone()
    };
    let people = |o: &Occurrence| -> Vec<Value> {
        let show = |id: NodeId| {
            let reply = nodes.string_attribute(id, "reply");
            json!([nodes.get(id).unwrap().get_name().unwrap_or(""), reply])
        };
        o.participants(nodes).into_iter().map(show).collect()
    };
    let show = |o: Occurrence| {
        let event = unchanged(&o);
        let mut found = json!({"start": o.start.to_string()});
        let mut add = |name: &str, value: Option<Value>| {
            if let Some(value) = value {
                found[name] = value;
            }
        };
        add("of", (o.of != o.start).then(|| json!(o.of.to_string())));
        let is_day = o.start.kind() == TimeKind::Day;
        let end = o.end.as_ref().map(|e| json!(e.to_string()));
        add(if is_day { "last" } else { "end" }, end);
        add("moment", o.moment.as_ref().map(|m| json!(m.to_string())));
        let has = |name: &str| {
            let mut changes = o.changes.iter().filter_map(|c| nodes.node(*c));
            changes.any(|c| c.get::<&AttributeValue>(name).is_some())
        };
        let value = json!(o.string(nodes, "text").unwrap_or(""));
        add("text", has("text").then_some(value));
        if has("location") || has("place") {
            let location = o.location(nodes);
            add("location", Some(json!(location.map_or("", |l| l.text))));
            let place = location.and_then(|l| l.reference);
            add("place", place.map(|r| json!(r.node.to_string())));
        }
        let (name, status) = (o.name(nodes), o.status(nodes));
        add("name", (name != event.name(nodes)).then(|| json!(name)));
        add(
            "status",
            (status != event.status(nodes)).then(|| json!(status)),
        );
        let (now, before) = (people(&o), people(&event));
        add("participants", (now != before).then(|| json!(now)));
        found
    };
    event.times().take(10).map(show).collect()
}

/// The same from the result of the reader, without what `times` leaves out
fn expected(event: &Value) -> Value {
    let Some(times) = event["times"].as_array() else {
        // An empty list is left out: all times are cancelled
        return event.get("start").map_or(Value::Null, |_| json!([]));
    };
    let show = |time: &Value| {
        let mut time = time.clone();
        // These are only there if they are different
        for name in ["name", "status"] {
            if time.get(name).is_some_and(|value| *value == event[name]) {
                time.as_object_mut().unwrap().remove(name);
            }
        }
        // A place without a text, and one that can't be found
        if let Some(place) = time.get("place").cloned() {
            time["place"] = json!(place["node"].to_string());
            if time.get("location").is_none() {
                time["location"] = place["name"].clone();
            }
        }
        if let Some(people) = time.get("participants").and_then(Value::as_array) {
            let people = people.iter().map(|p| json!([p["name"], p.get("reply")]));
            time["participants"] = people.collect();
        }
        time
    };
    times.iter().map(show).collect()
}

fn compare(document: &Document, found: &Value) -> usize {
    let events = found["events"].as_array().unwrap();
    for event in events {
        let id = NodeId::new(event["node"].as_u64().unwrap() as usize);
        assert_eq!(times(document, id), expected(event), "{event:#}");
    }
    events.len()
}

#[test]
fn examples() {
    let folder = root().join("docs/conventions/examples");
    for (name, count) in [
        ("events", 14),
        ("places", 5),
        ("repeating", 15),
        ("tasks", 0),
    ] {
        let file = fs::read(folder.join(format!("{name}.binc"))).unwrap();
        let document = Document::read(&mut file.as_slice()).unwrap();
        let expected = fs::read_to_string(folder.join(format!("{name}.json"))).unwrap();
        let expected = serde_json::from_str(&expected).unwrap();
        assert_eq!(compare(&document, &expected), count);
    }
}

/// A simple generator, so that a seed always gives the same (SplitMix64)
struct Random(u64);

impl Random {
    fn below(&mut self, end: i64) -> i64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % end as u64) as i64
    }

    fn is(&mut self, percent: i64) -> bool {
        self.below(100) < percent
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len() as i64) as usize]
    }

    fn some(&mut self, most: i64, mut one: impl FnMut(&mut Random) -> String) -> String {
        let count = self.below(most) + 1;
        let all: Vec<_> = (0..count).map(|_| one(self)).collect();
        all.join(",")
    }
}

const ZONES: [&str; 7] = [
    "",
    "Europe/Berlin",
    "America/New_York",
    "Australia/Lord_Howe",
    "Pacific/Apia",
    "Asia/Kolkata",
    "Example/Nowhere",
];

/// From 2010 to 2025, often at night, when clocks are changed
fn random_start(r: &mut Random) -> Time {
    let day = 14_610 + r.below(5_800);
    if r.is(30) {
        return Time::new(TimeKind::Day, day, "").unwrap();
    }
    let minutes = if r.is(50) {
        r.below(16) * 15
    } else {
        r.below(96) * 15
    };
    let zone = r.one(&ZONES);
    Time::clock(day * DAY + minutes * 60_000, zone).unwrap()
}

fn random_rule(r: &mut Random, start: &Time, is_finite: bool) -> String {
    if r.is(3) {
        return r
            .one(&[
                "every full moon",
                "FREQ=HOURLY",
                "FREQ=DAILY;BYHOUR=3",
                "FREQ=DAILY;COUNT=0",
            ])
            .into();
    }
    let days = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let frequency = r.one(&["DAILY", "WEEKLY", "MONTHLY", "YEARLY"]);
    let mut parts = vec![format!("FREQ={frequency}")];
    if r.is(40) {
        parts.push(format!("INTERVAL={}", r.below(5) + 1));
    }
    if r.is(30) {
        parts.push(format!(
            "BYMONTH={}",
            r.some(3, |r| (r.below(12) + 1).to_string())
        ));
    }
    if r.is(25) {
        let day = |r: &mut Random| {
            r.one(&["1", "7", "15", "29", "30", "31", "-1", "-3"])
                .to_string()
        };
        parts.push(format!("BYMONTHDAY={}", r.some(3, day)));
    }
    if r.is(40) {
        let with_numbers = ["MONTHLY", "YEARLY"].contains(&frequency) && r.is(50);
        let day = |r: &mut Random| {
            let number = if with_numbers {
                r.one(&["", "1", "2", "-1", "5"])
            } else {
                ""
            };
            format!("{number}{}", r.one(&days))
        };
        parts.push(format!("BYDAY={}", r.some(3, day)));
    }
    if r.is(15) {
        parts.push(format!(
            "BYSETPOS={}",
            r.some(2, |r| r.one(&["1", "2", "-1", "-2"]).into())
        ));
    }
    if r.is(20) {
        parts.push(format!("WKST={}", r.one(&days)));
    }
    if is_finite || r.is(50) {
        if r.is(50) {
            parts.push(format!("COUNT={}", r.below(12) + 1));
        } else {
            // The clock here and UTC are not the same, but it only has to be some time later
            let day = start.date().unwrap();
            let day = Time::day(day.0, day.1, day.2).unwrap().value() + r.below(700);
            let clock = match start.kind() {
                TimeKind::Day => Time::new(TimeKind::Day, day, ""),
                _ => Time::clock(day * DAY + start.value().rem_euclid(DAY), ""),
            };
            let digits = |c: &char| c.is_ascii_digit() || *c == 'T';
            let text: String = clock.unwrap().to_string().chars().filter(digits).collect();
            let end = if start.zone().is_empty() { "" } else { "Z" };
            parts.push(format!("UNTIL={text}{end}"));
        }
    }
    parts.join(";")
}

fn random_duration(r: &mut Random) -> Time {
    match r.below(10) {
        0..4 => Time::length_in_days(r.below(4)),
        _ => Time::length(r.below(40) * 3_600_000 / 4),
    }
}

fn add_person(r: &mut Random, tx: &mut Transaction, to: NodeId) -> Result<(), binc::error::Error> {
    let id = tx.add_node(PARTICIPANT, to)?;
    tx.set_name(id, r.one(&["Tom", "Lena", "Priya"]))?;
    if r.is(50) {
        let person = Reference::here(NodeId::new(r.below(3) as usize + 1));
        tx.set_attribute(id, "person", AttributeValue::Reference(person))?;
    }
    tx.set_string(id, "reply", r.one(&["accepted", "declined"]))
}

fn random_document(seed: u64, count: usize, is_finite: bool) -> (Document, Vec<NodeId>) {
    let mut document = Document::default();
    let mut r = Random(seed);
    let r = &mut r;
    let events = document.transact(|tx| {
        for name in ["Tom Reed", "Lena Fischer", "Priya Nair"] {
            let id = tx.add_node("binc.person", NodeId::ROOT_NODE)?;
            tx.set_name(id, name)?;
        }
        let mut events = vec![];
        for index in 0..count {
            let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
            events.push(id);
            tx.set_name(id, &format!("Event {index}"))?;
            let start = random_start(r);
            tx.set_attribute(id, "start", start.clone())?;
            if r.is(70) {
                tx.set_attribute(id, "duration", random_duration(r))?;
            }
            if r.is(90) {
                let rule = random_rule(r, &start, is_finite);
                tx.set_string(id, "repeat", &rule)?;
            }
            if r.is(30) {
                tx.set_string(id, "location", "Room 1")?;
                add_person(r, tx, id)?;
                add_person(r, tx, id)?;
            }
            for _ in 0..r.below(5) {
                let change = tx.add_node(CHANGE, id)?;
                // Many of them are at a time of the event, and some have another zone or are of another kind
                let days = r.one(&["0", "1", "7", "7", "14", "-2", "28", "365"]);
                let days: i64 = days.parse().unwrap();
                let of = match start.kind() {
                    TimeKind::Day => Time::new(TimeKind::Day, start.value() + days, ""),
                    _ => Time::clock(start.value() + days * DAY, r.one(&ZONES)),
                };
                let of = if r.is(95) {
                    of.unwrap()
                } else {
                    random_start(r)
                };
                tx.set_attribute(change, "of", of)?;
                if r.is(40) {
                    tx.set_string(
                        change,
                        "status",
                        r.one(&["cancelled", "tentative", "confirmed", ""]),
                    )?;
                }
                if r.is(40) {
                    tx.set_attribute(change, "start", random_start(r))?;
                }
                if r.is(30) {
                    tx.set_attribute(change, "duration", random_duration(r))?;
                }
                if r.is(30) {
                    tx.set_string(change, "location", r.one(&["", "Room 2"]))?;
                    tx.set_name(change, r.one(&["", "Another name"]))?;
                    add_person(r, tx, change)?;
                }
            }
        }
        Ok(events)
    });
    (document, events.unwrap())
}

/// Split an event at one of its times, which can be one that only a change has. `None` if that isn't possible.
fn split(document: &mut Document, id: NodeId, index: usize) -> Option<(Time, NodeId)> {
    let of = Event::read(&document.nodes, id)?.times().nth(index)?.of;
    let split = Split::new(&document.nodes, id, &of).ok()?;
    Some((of, document.transact(|tx| split.apply(tx)).unwrap()))
}

/// Both parts together take place at the same times as before
#[test]
fn split_events() {
    let what = |document: &Document, id: NodeId, count: usize| -> Vec<_> {
        let nodes = &document.nodes;
        let event = Event::read(nodes, id).unwrap();
        let show = |o: Occurrence| {
            let person = |id: NodeId| {
                let node = nodes.node(id).unwrap();
                let person = node.get::<&Reference>("person").cloned();
                let reply = node.get::<&str>("reply").map(str::to_string);
                (node.name().to_string(), person, reply)
            };
            let people: Vec<_> = o.participants(nodes).into_iter().map(person).collect();
            let text = |text: &str| text.to_string();
            let strings = [o.name(nodes), o.status(nodes)].map(text);
            let location = o.string(nodes, "location").map(text);
            (
                (o.of, o.start, o.end, o.moment, o.end_moment),
                (strings, location, people),
            )
        };
        event.times().take(count).map(show).collect()
    };
    let (mut done, mut refused) = (0, 0);
    for seed in 0..12 {
        let (mut document, events) = random_document(seed, 200, false);
        let mut r = Random(seed);
        for id in events {
            let before = what(&document, id, 40);
            let Some((of, new)) = split(&mut document, id, r.below(12) as usize) else {
                refused += 1;
                assert_eq!(what(&document, id, 40), before);
                continue;
            };
            done += 1;
            let mut after = what(&document, id, 100);
            assert!(after.len() < 100 && after.iter().all(|o| o.0.0.value() < of.value()));
            after.extend(what(&document, new, 40));
            after.truncate(40);
            let nodes = &document.nodes;
            let rules = [id, new].map(|id| nodes.string_attribute(id, "repeat").unwrap());
            assert!(after == before, "{seed}, {id:?} at {of}: {rules:?}");
        }
    }
    assert!(done > 800 && refused > 100, "{done} {refused}");
}

/// Needs `python3`: `cargo test -p binc-conventions -- --ignored`, for longer with `BINC_SEEDS`
#[test]
#[ignore = "needs Python"]
fn python_finds_the_same() {
    let seeds = std::env::var("BINC_SEEDS").map_or(4, |s| s.parse().unwrap());
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::thread::scope(|scope| {
        for seed in 0..seeds {
            let file = folder.join(format!("random-{seed}.binc"));
            scope.spawn(move || {
                let (mut document, mut events) = random_document(seed, 1000, false);
                let new = events.iter().step_by(4);
                let new = new.filter_map(|id| Some(split(&mut document, *id, 3)?.1));
                events.extend(new.collect::<Vec<_>>());
                document
                    .write(&mut fs::File::create(&file).unwrap())
                    .unwrap();
                let mut python = Command::new("python3");
                python.arg(root().join("conformance/reference/conventions.py"));
                let output = python.arg("show").arg(&file).output().unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let found = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(compare(&document, &found), events.len());
            });
        }
    });
}

/// `between` finds the same as looking at all times
#[test]
fn some_days() {
    let (document, events) = random_document(7, 600, true);
    let mut r = Random(1);
    let mut count = 0;
    let mut kinds = HashMap::<_, usize>::new();
    for id in events {
        let event = Event::read(&document.nodes, id).unwrap();
        *kinds.entry(event.repeat() as u8).or_default() += 1;
        let all: Vec<_> = event.times().collect();
        for _ in 0..20 {
            // Near one of the times
            let near = &all.get(r.below(all.len().max(1) as i64) as usize);
            let near = near.map_or(15_000, |o| {
                let (year, month, day) = o.start.date().unwrap();
                Time::day(year, month, day).unwrap().value()
            });
            let from = Time::new(TimeKind::Day, near + r.below(9) - 4, "").unwrap();
            let until = Time::new(TimeKind::Day, from.value() + 1 + r.below(7), "").unwrap();
            // Without a time zone here, and none that is unknown there, all is as on the clock
            let found = event.between(&from, &until, "");
            let day_of = |t: &Time| {
                t.value()
                    .div_euclid(if t.kind() == TimeKind::Day { 1 } else { DAY })
            };
            let is_visible = |o: &&Occurrence| {
                let start = day_of(&o.start);
                let ends_later = o.end.as_ref().is_some_and(|end| match end.kind() {
                    TimeKind::Day => end.value() >= from.value(),
                    _ => end.value() > from.value() * DAY,
                });
                start < until.value() && (start >= from.value() || ends_later)
            };
            let mut expected: Vec<_> = all.iter().filter(is_visible).cloned().collect();
            count += expected.len();
            let key = |o: &Occurrence| o.of.value();
            let mut sorted = found.clone();
            sorted.sort_by_key(key);
            expected.sort_by_key(key);
            assert_eq!(sorted, expected, "{id} from {from} until {until}");

            // On a clock that shows UTC, the moment decides
            let days = from.value() * DAY..until.value() * DAY;
            let is_moment = |o: &&Occurrence| o.end.is_none() && o.moment.is_some();
            let is_in = |o: &&Occurrence| days.contains(&o.moment.as_ref().unwrap().value());
            let expected: Vec<_> = all.iter().filter(is_moment).filter(is_in).collect();
            let found = event.between(&from, &until, "Etc/UTC");
            let mut found: Vec<_> = found.iter().filter(is_moment).collect();
            assert!(found.is_sorted_by_key(|o| o.moment.as_ref().unwrap().value()));
            found.sort_by_key(|o| o.of.value());
            assert_eq!(found, expected, "{id} from {from} until {until} in UTC");
        }
    }
    assert!(count > 5000, "{count}");
    assert_eq!(kinds.len(), 3);
}

fn event(attributes: &[(&str, AttributeValue)]) -> Event {
    let mut document = Document::default();
    let id = document.transact(|tx| {
        let id = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
        for (name, value) in attributes {
            tx.set_attribute(id, name, value.clone())?;
        }
        Ok(id)
    });
    Event::read(&document.nodes, id.unwrap()).unwrap()
}

#[test]
fn seen_from_another_time_zone() {
    let call = event(&[
        ("start", time("2026-03-02T23:30[America/New_York]").into()),
        ("duration", time("PT1H").into()),
        ("repeat", "FREQ=WEEKLY".into()),
    ]);
    let starts = |from: &str, until: &str, zone: &str| -> Vec<String> {
        let found = call.between(&time(from), &time(until), zone);
        found.iter().map(|o| o.start.to_string()).collect()
    };
    let monday = "2026-03-09T23:30:00[America/New_York]";
    // It is Tuesday morning in Berlin, and on Monday and Tuesday in New York
    assert_eq!(starts("2026-03-09", "2026-03-10", "Europe/Berlin"), [""; 0]);
    assert_eq!(
        starts("2026-03-10", "2026-03-11", "Europe/Berlin"),
        [monday]
    );
    assert_eq!(
        starts("2026-03-09", "2026-03-10", "America/New_York"),
        [monday]
    );
    assert_eq!(
        starts("2026-03-10", "2026-03-11", "America/New_York"),
        [monday]
    );
    // In Berlin it is from 4:30 to 5:30, because only New York has summer time already
    assert_eq!(
        starts("2026-03-10T04:00", "2026-03-10T04:30", "Europe/Berlin"),
        [""; 0]
    );
    assert_eq!(
        starts("2026-03-10T05:00", "2026-03-10T06:00", "Europe/Berlin"),
        [monday]
    );
    assert_eq!(
        starts("2026-03-10T05:30", "2026-03-10T06:00", "Europe/Berlin"),
        [""; 0]
    );
}

#[test]
fn shown_on_another_clock() {
    let shown = |start: &str, duration: &str, zone: &str| {
        let duration = time(duration);
        let event = event(&[("start", time(start).into()), ("duration", duration.into())]);
        let (start, end) = event.times().next().unwrap().on_clock_of(zone);
        (start.to_string(), end.map(|end| end.to_string()))
    };
    let texts = |start: &str, end: &str| (start.to_string(), Some(end.to_string()));
    assert_eq!(
        shown(
            "2026-03-09T23:30[America/New_York]",
            "PT1H",
            "Europe/Berlin"
        ),
        texts(
            "2026-03-10T04:30:00[Europe/Berlin]",
            "2026-03-10T05:30:00[Europe/Berlin]"
        )
    );
    // Berlin changes its clocks during this hour, and it still takes an hour
    assert_eq!(
        shown("2026-03-29T00:30[Europe/London]", "PT1H", "Europe/Berlin"),
        texts(
            "2026-03-29T01:30:00[Europe/Berlin]",
            "2026-03-29T03:30:00[Europe/Berlin]"
        )
    );
    // The same everywhere
    let day = texts("2026-03-09", "2026-03-10");
    assert_eq!(shown("2026-03-09", "P2D", "Asia/Tokyo"), day);
    let clock = texts("2026-03-09T10:00:00", "2026-03-09T11:00:00");
    assert_eq!(shown("2026-03-09T10:00", "PT1H", "Asia/Tokyo"), clock);
    // Nobody knows one of the time zones
    let berlin = texts(
        "2026-03-09T10:00:00[Europe/Berlin]",
        "2026-03-09T11:00:00[Europe/Berlin]",
    );
    let start = "2026-03-09T10:00[Europe/Berlin]";
    assert_eq!(shown(start, "PT1H", "Example/Nowhere"), berlin);
    let nowhere = texts(
        "2026-03-09T10:00:00[Example/Nowhere]",
        "2026-03-09T11:00:00[Example/Nowhere]",
    );
    let start = "2026-03-09T10:00[Example/Nowhere]";
    assert_eq!(shown(start, "PT1H", "Europe/Berlin"), nowhere);

    let call = event(&[("start", time("2026-03-09T10:00[Europe/Berlin]").into())]);
    let (_, end) = call.times().next().unwrap().on_clock_of("Asia/Tokyo");
    assert_eq!(end, None);
}

/// Rules come from others, so none may take long
#[test]
fn rules_that_take_long() {
    let begin = std::time::Instant::now();
    for (rule, count) in [
        ("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", 1),
        ("FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30", 1),
        ("FREQ=MONTHLY;BYDAY=MO;BYSETPOS=300", 1),
        ("FREQ=DAILY;INTERVAL=999999999", 1),
        ("FREQ=YEARLY;INTERVAL=999999999;COUNT=999999999", 1),
        ("FREQ=DAILY;COUNT=999999999", 3_652_059),
        ("FREQ=WEEKLY;BYDAY=SU", 521_723),
    ] {
        let event = event(&[
            ("start", time("0001-01-01").into()),
            ("repeat", rule.into()),
        ]);
        assert_eq!(event.times().count(), count, "{rule}");
        let week = event.between(&time("9999-12-25"), &time("9999-12-31"), "Europe/Berlin");
        assert_eq!(
            week.len(),
            [0, 6, 1][(count > 1) as usize + (count == 521_723) as usize]
        );
    }
    println!("{:?}", begin.elapsed());
}

#[test]
fn not_an_event() {
    let mut document = Document::default();
    let id = document.transact(|tx| tx.add_node("binc.task", NodeId::ROOT_NODE));
    assert!(Event::read(&document.nodes, id.unwrap()).is_none());
    assert_eq!(
        event(&[("start", time("2026-01-01").into())]).repeat(),
        Repeat::No
    );
}
