//! Rules for repeating, as far as people can choose them in the dialog, and in words. Others are only shown as text.

use crate::conventions::EVENT;
use crate::store::ROOT;
use binc::time::{Time, TimeKind};
use binc_conventions::edit::{rule_without_end, with_end};
use binc_conventions::event::{Event, Occurrence};
use binc_repo::Repo;

pub const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
pub const WEEKDAY_NAMES: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// Which one of a month
pub const PLACES: [(i64, &str); 7] = [
    (1, "first"),
    (2, "second"),
    (3, "third"),
    (4, "fourth"),
    (5, "fifth"),
    (-2, "second to last"),
    (-1, "last"),
];
const WORKDAYS: [bool; 7] = [true, true, true, true, true, false, false];
const WEEKEND: [bool; 7] = [false, false, false, false, false, true, true];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frequency {
    Day,
    Week,
    Month,
    Year,
}

impl Frequency {
    pub const ALL: [(Frequency, &str); 4] = [
        (Frequency::Day, "day"),
        (Frequency::Week, "week"),
        (Frequency::Month, "month"),
        (Frequency::Year, "year"),
    ];

    fn code(self) -> &'static str {
        match self {
            Frequency::Day => "DAILY",
            Frequency::Week => "WEEKLY",
            Frequency::Month => "MONTHLY",
            Frequency::Year => "YEARLY",
        }
    }

    fn name(self) -> &'static str {
        Frequency::ALL[self as usize].1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weekday {
    /// From Monday, which is 0
    One(usize),
    /// Monday to Friday
    Workday,
    /// Saturday and Sunday
    Weekend,
}

impl Weekday {
    pub const ALL: [Weekday; 9] = [
        Weekday::One(0),
        Weekday::One(1),
        Weekday::One(2),
        Weekday::One(3),
        Weekday::One(4),
        Weekday::One(5),
        Weekday::One(6),
        Weekday::Workday,
        Weekday::Weekend,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Weekday::One(day) => WEEKDAY_NAMES[day % 7],
            Weekday::Workday => "day from Monday to Friday",
            Weekday::Weekend => "day of a weekend",
        }
    }
}

/// On which days of a month
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Days {
    /// The one of the start
    Start,
    /// From 1, or from -1 for the last one
    Numbers(Vec<i64>),
    /// Such as the last Friday
    Weekday(i64, Weekday),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub frequency: Frequency,
    pub interval: u32,
    /// For weeks. None of them is the one of the start.
    pub weekdays: [bool; 7],
    /// For months and years
    pub days: Days,
    /// For years, from 1. Without one it is that of the start.
    pub month: Option<u32>,
}

/// From Monday, which is 0
pub fn weekday_of(time: &Time) -> usize {
    let day = time.date().and_then(|(y, m, d)| Time::day(y, m, d));
    // 1970 began on a Thursday
    day.map_or(0, |day| (day.value() + 3).rem_euclid(7) as usize)
}

fn month_of(time: &Time) -> u32 {
    time.date().map_or(1, |(_, month, _)| month)
}

fn weekdays(text: &str) -> Option<[bool; 7]> {
    let mut days = [false; 7];
    for name in text.split(',') {
        days[WEEKDAYS.iter().position(|day| *day == name)?] = true;
    }
    Some(days)
}

fn place(text: &str) -> Option<i64> {
    let number = text.parse().ok()?;
    let is_known = PLACES.iter().any(|(place, _)| *place == number);
    is_known.then_some(number)
}

impl Plan {
    /// The first thing that the dialog shows for an event without a rule
    pub fn new(frequency: Frequency) -> Plan {
        Plan {
            frequency,
            interval: 1,
            weekdays: [false; 7],
            days: Days::Start,
            month: None,
        }
    }

    /// `None` if the rule says anything else. Its end doesn't matter.
    pub fn read(rule: &str) -> Option<Plan> {
        let rule = rule_without_end(rule);
        let mut parts = vec![];
        for part in rule.split(';') {
            let (name, value) = part.split_once('=')?;
            if parts.iter().any(|(other, _)| *other == name) {
                return None;
            }
            parts.push((name, value));
        }
        let mut take = |name: &str| {
            let at = parts.iter().position(|(other, _)| *other == name)?;
            Some(parts.remove(at).1)
        };
        let code = take("FREQ")?;
        let mut all = Frequency::ALL.into_iter().map(|(frequency, _)| frequency);
        let mut plan = Plan::new(all.find(|frequency| frequency.code() == code)?);
        if let Some(interval) = take("INTERVAL") {
            plan.interval = interval.parse().ok().filter(|n| *n > 0)?;
        }
        // Weeks begin on Monday if nothing else is said
        if take("WKST").is_some_and(|day| day != WEEKDAYS[0]) {
            return None;
        }
        match plan.frequency {
            Frequency::Day => {
                if let Some(days) = take("BYDAY") {
                    // The same in other words
                    plan.weekdays = weekdays(days).filter(|_| plan.interval == 1)?;
                    plan.frequency = Frequency::Week;
                }
            }
            Frequency::Week => {
                if let Some(days) = take("BYDAY") {
                    plan.weekdays = weekdays(days)?;
                }
            }
            Frequency::Month | Frequency::Year => {
                if plan.frequency == Frequency::Year
                    && let Some(month) = take("BYMONTH")
                {
                    plan.month = Some(month.parse().ok().filter(|m| (1..=12).contains(m))?);
                }
                let (numbers, days, position) =
                    (take("BYMONTHDAY"), take("BYDAY"), take("BYSETPOS"));
                plan.days = match (numbers, days, position) {
                    (None, None, None) => Days::Start,
                    (Some(numbers), None, None) => Days::Numbers(month_days(numbers)?),
                    (None, Some(days), Some(position)) => {
                        let days = weekdays(days)?;
                        let day = match days.iter().filter(|is_on| **is_on).count() {
                            1 => Weekday::One(days.iter().position(|is_on| *is_on)?),
                            _ if days == WORKDAYS => Weekday::Workday,
                            _ if days == WEEKEND => Weekday::Weekend,
                            _ => return None,
                        };
                        Days::Weekday(place(position)?, day)
                    }
                    (None, Some(day), None) => {
                        let (number, name) = day.split_at_checked(day.len().checked_sub(2)?)?;
                        let day = WEEKDAYS.iter().position(|day| *day == name)?;
                        Days::Weekday(place(number)?, Weekday::One(day))
                    }
                    _ => return None,
                };
                // Without a month, these would be days of the whole year, or of every month
                let needs_month = plan.frequency == Frequency::Year && plan.days != Days::Start;
                if needs_month && plan.month.is_none() {
                    return None;
                }
            }
        }
        parts.is_empty().then_some(plan)
    }

    /// The rule without an end. What is as in the start is left out, so that it moves along with that.
    pub fn write(&self, start: &Time) -> String {
        let mut rule = format!("FREQ={}", self.frequency.code());
        if self.interval > 1 {
            rule += &format!(";INTERVAL={}", self.interval);
        }
        match self.frequency {
            Frequency::Day => {}
            Frequency::Week => {
                let mut of_start = [false; 7];
                of_start[weekday_of(start)] = true;
                if self.weekdays != [false; 7] && self.weekdays != of_start {
                    rule += &format!(";BYDAY={}", codes(&self.weekdays));
                }
            }
            Frequency::Month | Frequency::Year => {
                let month = self.month.unwrap_or(month_of(start));
                let is_as_start = self.days == Days::Start && month == month_of(start);
                if self.frequency == Frequency::Year && !is_as_start {
                    rule += &format!(";BYMONTH={month}");
                }
                match &self.days {
                    Days::Start => {}
                    Days::Numbers(numbers) => {
                        let numbers: Vec<_> = numbers.iter().map(ToString::to_string).collect();
                        rule += &format!(";BYMONTHDAY={}", numbers.join(","));
                    }
                    Days::Weekday(place, Weekday::One(day)) => {
                        rule += &format!(";BYDAY={place}{}", WEEKDAYS[day % 7]);
                    }
                    Days::Weekday(place, Weekday::Workday) => {
                        rule += &format!(";BYDAY={};BYSETPOS={place}", codes(&WORKDAYS));
                    }
                    Days::Weekday(place, Weekday::Weekend) => {
                        rule += &format!(";BYDAY={};BYSETPOS={place}", codes(&WEEKEND));
                    }
                }
            }
        }
        rule
    }

    /// Such as `Every month on the last Friday`
    pub fn describe(&self) -> String {
        let unit = self.frequency.name();
        let every = match self.interval {
            1 => format!("Every {unit}"),
            2 => format!("Every two {unit}s"),
            n => format!("Every {n} {unit}s"),
        };
        let days = match self.frequency {
            Frequency::Day => String::new(),
            Frequency::Week if self.weekdays == WORKDAYS => match self.interval {
                1 => return "Monday to Friday".to_string(),
                _ => " from Monday to Friday".to_string(),
            },
            Frequency::Week if self.weekdays == [false; 7] => String::new(),
            Frequency::Week => {
                let days = WEEKDAY_NAMES.iter().zip(self.weekdays);
                let days = days.filter(|(_, is_on)| *is_on);
                let days: Vec<_> = days.map(|(name, _)| name.to_string()).collect();
                format!(" on {}", list(&days))
            }
            Frequency::Month | Frequency::Year => match &self.days {
                Days::Start => String::new(),
                Days::Numbers(numbers) => {
                    let name = |number: &i64| match number {
                        -1 => "the last day".to_string(),
                        1.. => format!("day {number}"),
                        _ => format!("day {} from the end", -number),
                    };
                    format!(
                        " on {}",
                        list(&numbers.iter().map(name).collect::<Vec<_>>())
                    )
                }
                Days::Weekday(place, day) => {
                    let place = PLACES.iter().find(|(number, _)| number == place);
                    let place = place.map_or("", |(_, name)| name);
                    format!(" on the {place} {}", day.name())
                }
            },
        };
        let month = match (self.frequency, self.month) {
            (Frequency::Year, Some(month)) => {
                let preposition = if days.is_empty() { "in" } else { "of" };
                format!(" {preposition} {}", MONTHS[(month as usize - 1) % 12])
            }
            _ => String::new(),
        };
        format!("{every}{days}{month}")
    }
}

/// Days of a month with commas, such as `1, 15, last`
pub fn month_days(text: &str) -> Option<Vec<i64>> {
    let number = |text: &str| match text.trim() {
        "last" => Some(-1),
        text => text
            .parse::<i64>()
            .ok()
            .filter(|n| (1..=31).contains(&n.abs())),
    };
    text.split(',').map(number).collect()
}

pub fn show_month_days(days: &[i64]) -> String {
    let show = |day: &i64| match day {
        -1 => "last".to_string(),
        day => day.to_string(),
    };
    days.iter().map(show).collect::<Vec<_>>().join(", ")
}

fn codes(days: &[bool; 7]) -> String {
    let days = WEEKDAYS.iter().zip(days).filter(|(_, is_on)| **is_on);
    days.map(|(code, _)| *code).collect::<Vec<_>>().join(",")
}

fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The times of an event that isn't in the document, in order. Empty if the rule can't be read.
pub fn first_times(start: &Time, rule: &str, end: Option<&str>, count: usize) -> Vec<Occurrence> {
    let doc = Repo::new().create();
    let id = doc.transact(|tx| {
        let id = tx.add_node(EVENT, ROOT)?;
        tx.set_attribute(id, "start", start.clone())?;
        tx.set_string(id, "repeat", &with_end(rule, end))?;
        Ok(id)
    });
    let Ok(id) = id else {
        return vec![];
    };
    let view = doc.view();
    let event = Event::read(view.nodes(), id);
    event.map_or(vec![], |event| event.times().take(count).collect())
}

/// Whether the rule also means the day of the start. That is always one of the times, even if not.
pub fn fits(start: &Time, plan: &Plan) -> bool {
    let weekday = weekday_of(start);
    let Some((year, month, day)) = start.date() else {
        return true;
    };
    let next_month = match month {
        12 => Time::day(year + 1, 1, 1),
        _ => Time::day(year, month + 1, 1),
    };
    let first = Time::day(year, month, 1);
    let (Some(first), Some(next_month)) = (first, next_month) else {
        return true;
    };
    let (day, count) = (i64::from(day), next_month.value() - first.value());
    match plan.frequency {
        Frequency::Day => true,
        Frequency::Week => plan.weekdays == [false; 7] || plan.weekdays[weekday],
        Frequency::Month | Frequency::Year => {
            let is_month = plan.frequency == Frequency::Month
                || plan.month.is_none_or(|number| number == month);
            let is_day = match &plan.days {
                Days::Start => true,
                Days::Numbers(numbers) => {
                    numbers.iter().any(|n| *n == day || *n == day - count - 1)
                }
                Days::Weekday(place, kind) => {
                    let is_kind = |day: i64| {
                        let weekday = (first.value() + day - 1 + 3).rem_euclid(7) as usize;
                        match kind {
                            Weekday::One(one) => *one == weekday,
                            Weekday::Workday => WORKDAYS[weekday],
                            Weekday::Weekend => WEEKEND[weekday],
                        }
                    };
                    let days: Vec<_> = (1..=count).filter(|day| is_kind(*day)).collect();
                    let index = match place {
                        1.. => usize::try_from(place - 1).ok(),
                        _ => days.len().checked_add_signed(*place as isize),
                    };
                    index.and_then(|i| days.get(i)) == Some(&day)
                }
            };
            is_month && is_day
        }
    }
}

/// Whether something can be repeated from this time on
pub fn is_start(time: &Time) -> bool {
    matches!(time.kind(), TimeKind::Day | TimeKind::Clock)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::RULES;

    fn at(text: &str) -> Time {
        text.parse().unwrap()
    }

    #[test]
    fn the_usual_rules_are_the_same_in_words() {
        for (rule, text) in RULES {
            let plan = Plan::read(rule).unwrap();
            assert_eq!(plan.describe(), text);
            assert_eq!(plan.write(&at("2027-01-11")), rule);
        }
    }

    #[test]
    fn rules_in_words() {
        let start = at("2027-01-29T12:00[Europe/Berlin]");
        for (rule, text) in [
            ("FREQ=MONTHLY;BYDAY=-1FR", "Every month on the last Friday"),
            (
                "FREQ=MONTHLY;INTERVAL=3;BYDAY=2TU",
                "Every 3 months on the second Tuesday",
            ),
            (
                "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
                "Every month on the last day from Monday to Friday",
            ),
            (
                "FREQ=MONTHLY;BYMONTHDAY=1,15,-1",
                "Every month on day 1, day 15 and the last day",
            ),
            (
                "FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU",
                "Every year on the last Sunday of March",
            ),
            ("FREQ=YEARLY;BYMONTH=12", "Every year in December"),
            (
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE",
                "Every two weeks on Monday and Wednesday",
            ),
        ] {
            let plan = Plan::read(rule).unwrap();
            assert_eq!(plan.describe(), text);
            assert_eq!(plan.write(&start), rule);
            assert!(!first_times(&start, rule, None, 3).is_empty());
        }
        // The same in other words
        let write = |rule: &str| Plan::read(rule).unwrap().write(&start);
        assert_eq!(write("FREQ=WEEKLY;BYDAY=FR;COUNT=3"), "FREQ=WEEKLY");
        assert_eq!(
            write("FREQ=DAILY;BYDAY=SA,SU;UNTIL=20280101T000000Z"),
            "FREQ=WEEKLY;BYDAY=SA,SU"
        );
        assert_eq!(
            write("FREQ=MONTHLY;BYDAY=FR;BYSETPOS=-1"),
            "FREQ=MONTHLY;BYDAY=-1FR"
        );
        for rule in [
            "every full moon",
            "FREQ=HOURLY",
            "FREQ=MONTHLY;BYDAY=FR",
            "FREQ=MONTHLY;BYMONTH=1,7",
            "FREQ=YEARLY;BYDAY=20MO",
            "FREQ=YEARLY;BYMONTHDAY=1",
            "FREQ=WEEKLY;INTERVAL=2;WKST=SU;BYDAY=MO,SU",
            "FREQ=DAILY;INTERVAL=2;BYDAY=MO",
            "FREQ=WEEKLY;BYDAY=MO;BYDAY=TU",
            "FREQ=MONTHLY;BYMONTHDAY=13;BYDAY=5FR",
            "FREQ=MONTHLY;BYMONTHDAY=32",
        ] {
            assert_eq!(Plan::read(rule), None, "{rule}");
        }
    }

    /// The start fits if the rule has it again, as the crate for the conventions finds the times
    #[test]
    fn starts_that_fit() {
        let mut plans = vec![Plan::new(Frequency::Day)];
        let mut weekly = Plan::new(Frequency::Week);
        weekly.weekdays[1] = true;
        plans.push(weekly);
        for (place, _) in PLACES {
            for day in Weekday::ALL {
                let days = Days::Weekday(place, day);
                let plan = Plan::new(Frequency::Month);
                plans.push(Plan { days, ..plan });
            }
        }
        for numbers in [vec![1, 15], vec![-1], vec![-31, 30]] {
            let days = Days::Numbers(numbers);
            let plan = Plan::new(Frequency::Year);
            let month = Some(3);
            plans.push(Plan {
                days,
                month,
                ..plan
            });
        }
        for plan in plans {
            // From a year before, where the rule is the same. The first one is always there.
            let early = Time::day(2026, 1, 1).unwrap();
            let times = first_times(&early, &plan.write(&early), None, 600);
            let times: Vec<_> = times.into_iter().skip(1).map(|time| time.start).collect();
            for (month, day) in (1..=3).flat_map(|m| (1..=28).map(move |d| (m, d))) {
                let start = Time::day(2027, month, day).unwrap();
                let is_there = times.contains(&start);
                assert_eq!(fits(&start, &plan), is_there, "{plan:?} {start}");
            }
        }
    }
}
