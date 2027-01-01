//! With the example file of the conventions, and with random reminders that the reader in Python also reads

use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::node_id::NodeId;
use binc::source::Reference;
use binc::time::Time;
use binc_conventions::event::{CHANGE, EVENT};
use binc_conventions::reminder::{REMINDER, Reminder, TASK};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The clock that the results are for
const VIEWER: &str = "Europe/Berlin";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(name: &str) -> Document {
    let path = root().join("docs/conventions/examples").join(name);
    Document::read(&mut fs::read(path).unwrap().as_slice()).unwrap()
}

fn time(text: &str) -> Time {
    text.parse().unwrap()
}

/// From the first year to the last one
fn always() -> (Time, Time) {
    (time("0001-01-01T00:00:00Z"), time("9999-12-31T00:00:00Z"))
}

/// Compare all reminders, which must not repeat for ever
fn compare(document: &Document, other: &Document, expected: &Value) -> (usize, usize) {
    let (from, until) = always();
    let (mut count, mut alarms) = (0, 0);
    for expected in expected["reminders"].as_array().unwrap() {
        let id = NodeId::new(expected["node"].as_u64().unwrap() as usize);
        let reminder = Reminder::read(&document.nodes, id);
        assert_eq!(reminder.is_some(), expected.get("at").is_some());
        let about = |r: &Reminder| match r.about.source {
            Some(_) => r.between(&other.nodes, &from, &until, VIEWER),
            None => r.between(&document.nodes, &from, &until, VIEWER),
        };
        let found = reminder.as_ref().map(about).unwrap_or_default();
        let found: Vec<_> = found.iter().map(|a| a.moment.to_string()).collect();
        let expected_times = expected["times"].as_array();
        let times = expected_times.into_iter().flatten();
        let mut times: Vec<_> = times.filter_map(Value::as_str).collect();
        times.sort();
        assert_eq!(found, times, "{expected:#}");
        count += 1;
        alarms += found.len();
    }
    (count, alarms)
}

#[test]
fn examples() {
    let path = root().join("docs/conventions/examples/reminders.json");
    let expected = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let counts = compare(&read("reminders.binc"), &read("events.binc"), &expected);
    assert_eq!(counts, (32, 29));
}

#[test]
fn what_to_show() {
    let document = read("reminders.binc");
    let alarms = |id, from: &str, until: &str| {
        let reminder = Reminder::read(&document.nodes, NodeId::new(id)).unwrap();
        let found = reminder.between(&document.nodes, &time(from), &time(until), VIEWER);
        let show = |a: &binc_conventions::reminder::Alarm| {
            let start = a.occurrence.as_ref().map(|o| o.start.to_string());
            (a.name.clone(), start.unwrap_or_default())
        };
        found.iter().map(show).collect::<Vec<_>>()
    };
    let moved = "2027-01-26T10:00:00[Europe/Berlin]".to_string();
    let other_name = "Planning, in the morning".to_string();
    // The start belongs to it, and the end doesn't
    let (at, after) = ("2027-01-26T08:45:00Z", "2027-01-26T08:45:01Z");
    assert_eq!(alarms(2, at, after), [(other_name, moved.clone())]);
    assert_eq!(alarms(2, after, "2027-02-01T16:45:00Z"), []);
    let print = "Print the plan".to_string();
    let (from, until) = ("2027-01-25T00:00:00Z", "2027-01-26T00:00:00Z");
    assert_eq!(alarms(3, from, until), [(print, moved)]);
    let task = ("Send invitations".to_string(), String::new());
    assert_eq!(alarms(28, "2027-02-01T00:00:00Z", until), []);
    assert_eq!(
        alarms(28, "2027-02-01T00:00:00Z", "2027-03-01T00:00:00Z"),
        [task]
    );
}

#[test]
fn others_see_days_on_their_own_clock() {
    let document = read("reminders.binc");
    let (from, until) = always();
    let first = |id, zone| {
        let reminder = Reminder::read(&document.nodes, NodeId::new(id)).unwrap();
        let found = reminder.between(&document.nodes, &from, &until, zone);
        found.first().map(|a| a.moment.to_string())
    };
    let tokyo = "Asia/Tokyo";
    assert_eq!(first(2, tokyo).as_deref(), Some("2027-01-11T16:45:00Z"));
    assert_eq!(first(16, tokyo).as_deref(), Some("2027-04-30T00:00:00Z"));
    assert_eq!(first(22, tokyo).as_deref(), Some("2027-05-31T22:00:00Z"));
    // If nobody knows the time zone of the viewer, only what has its own is known
    assert_eq!(first(2, "").as_deref(), Some("2027-01-11T16:45:00Z"));
    assert_eq!(first(16, ""), None);
    assert_eq!(first(22, ""), None);
}

#[test]
fn for_ever_and_far_away() {
    let mut document = Document::default();
    let ids = document.transact(|tx| {
        let event = tx.add_node(EVENT, NodeId::ROOT_NODE)?;
        tx.set_attribute(event, "start", time("2020-01-01T08:00[Europe/Berlin]"))?;
        tx.set_string(event, "repeat", "FREQ=DAILY")?;
        let mut ids = vec![];
        for at in [
            time("-PT10M"),
            time("-P400D"),
            Time::length(i64::MIN),
            Time::length(i64::MAX),
            Time::length_in_days(i64::MIN),
            Time::length_in_days(i64::MAX),
        ] {
            let id = tx.add_node(REMINDER, event)?;
            tx.set_attribute(id, "at", at)?;
            ids.push(id);
        }
        Ok(ids)
    });
    let (from, until) = (time("2030-07-01T00:00:00Z"), time("2030-07-03T00:00:00Z"));
    let counts = ids.unwrap().into_iter().map(|id| {
        let reminder = Reminder::read(&document.nodes, id).unwrap();
        reminder
            .between(&document.nodes, &from, &until, VIEWER)
            .len()
    });
    assert_eq!(counts.collect::<Vec<_>>(), [2, 2, 0, 0, 0, 0]);
}

/// SplitMix64
struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % end
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len() as u64) as usize]
    }

    /// Around the days when clocks change, and often at the hour that is missing or there twice
    fn planned(&mut self) -> Time {
        let days = ["2026-03-28", "2026-03-29", "2026-10-24", "2026-10-25"];
        let day = self.one(&days);
        let clock = self.one(&["00:00", "01:30", "02:30", "03:00", "12:00", "23:45"]);
        let zones = [
            "",
            "[Europe/Berlin]",
            "[America/New_York]",
            "[Pacific/Auckland]",
            "[Example/Nowhere]",
        ];
        match self.below(4) {
            0 => time(day),
            _ => time(&format!("{day}T{clock}{}", self.one(&zones))),
        }
    }
}

fn random_document(seed: u64) -> Document {
    let mut random = Random(seed);
    let mut document = Document::default();
    for _ in 0..40 {
        let edit = document.transact(|tx| {
            let is_task = random.below(4) == 0;
            let kind = if is_task { TASK } else { EVENT };
            let thing = tx.add_node(kind, NodeId::ROOT_NODE)?;
            let start = random.planned();
            tx.set_attribute(thing, "start", start.clone())?;
            let status = random.one(&["", "", "", "cancelled", "completed", "tentative"]);
            tx.set_string(thing, "status", status)?;
            let mut about = vec![thing];
            if is_task {
                tx.set_attribute(thing, "due", random.planned())?;
            } else {
                let duration = random.one(&["P1D", "P2D", "PT3H", "PT26H"]);
                if random.below(4) > 0 {
                    tx.set_attribute(thing, "duration", time(duration))?;
                }
                let rule = random.one(&["", "FREQ=DAILY;COUNT=3", "FREQ=WEEKLY;COUNT=2"]);
                tx.set_string(thing, "repeat", rule)?;
                for _ in 0..random.below(3) {
                    let change = tx.add_node(CHANGE, thing)?;
                    let of = match random.below(3) {
                        0 => random.planned(),
                        _ => start.clone(),
                    };
                    tx.set_attribute(change, "of", of)?;
                    if random.below(2) == 0 {
                        tx.set_attribute(change, "start", random.planned())?;
                    }
                    let status = random.one(&["", "", "cancelled", "confirmed"]);
                    tx.set_string(change, "status", status)?;
                    about.push(change);
                }
            }
            for _ in 0..3 {
                let thing = about[random.below(about.len() as u64) as usize];
                let is_inside = random.below(2) == 0;
                let parent = if is_inside { thing } else { NodeId::ROOT_NODE };
                let id = tx.add_node(REMINDER, parent)?;
                if !is_inside {
                    tx.set_attribute(id, "about", Reference::here(thing))?;
                }
                let lengths = ["-PT15M", "PT0S", "-P1D", "P1D", "-PT24H", "-P2D", "PT90M"];
                let at = match random.below(5) {
                    0 => random.planned(),
                    _ => time(random.one(&lengths)),
                };
                tx.set_attribute(id, "at", at)?;
                let side: AttributeValue = match random.below(5) {
                    0 => "start".into(),
                    1 | 2 => "end".into(),
                    3 => random.one(&["middle", ""]).into(),
                    _ => continue,
                };
                tx.set_attribute(id, "relative-to", side)?;
            }
            Ok(())
        });
        edit.unwrap();
    }
    document
}

#[test]
#[ignore = "needs Python"]
fn python_finds_the_same() {
    let seeds = std::env::var("BINC_SEEDS").map_or(5, |seeds| seeds.parse().unwrap());
    let folder = std::env::temp_dir().join(format!("binc-reminders-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let mut alarms = 0;
    for seed in 0..seeds {
        let document = random_document(seed);
        let path = folder.join("reminders.binc");
        let mut bytes = vec![];
        document.write(&mut bytes).unwrap();
        fs::write(&path, bytes).unwrap();
        let reader = root().join("conformance/reference/conventions.py");
        let mut command = Command::new("python3");
        let output = command.arg(reader).arg("show").arg(&path).output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "seed {seed}: {errors}");
        let found = serde_json::from_slice(&output.stdout).unwrap();
        let counts = compare(&document, &document, &found);
        assert_eq!(counts.0, 120, "seed {seed}");
        alarms += counts.1;
    }
    fs::remove_dir_all(&folder).unwrap();
    assert!(alarms > 50 * seeds as usize, "{alarms}");
}
