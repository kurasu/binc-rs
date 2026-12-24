//! Rules for repeating, as in iCalendar (RFC 5545, section 3.3.10). This knows the parts that calendars use for days, but
//! not BYWEEKNO, BYYEARDAY, and those for hours and less.

use crate::zone::to_moment;
use binc::time::{Time, TimeKind};
use jiff::tz::TimeZone;
use std::collections::VecDeque;

const MS_PER_DAY: i64 = 86_400_000;
const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
/// If there is no other time for so long, there is none at all
const DAYS_WITHOUT: i64 = 100 * 366;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone)]
pub struct Rule {
    frequency: Frequency,
    interval: i64,
    count: Option<u32>,
    until: Option<Until>,
    /// One bit for each, from 1
    months: u16,
    month_days: Vec<i64>,
    /// Monday is 0. With a number, such as 2 for the second one, or -1 for the last. 0 is all of them.
    weekdays: Vec<(i64, i64)>,
    positions: Vec<i64>,
    first_weekday: i64,
}

#[derive(Debug, Clone)]
struct Until {
    /// On the clock, or in UTC with a zone
    time: i64,
    zone: Option<TimeZone>,
}

impl Until {
    fn is_before(&self, clock: i64) -> bool {
        match &self.zone {
            // No clock is changed by so much, so most times need no time zone
            Some(_) if (clock - self.time).abs() > 2 * MS_PER_DAY => clock > self.time,
            Some(zone) => to_moment(clock, zone).is_none_or(|moment| moment > self.time),
            None => clock > self.time,
        }
    }
}

/// Numbers with commas. Their size must be between 1 and `largest`.
fn numbers(text: &str, largest: i64) -> Option<Vec<i64>> {
    let number = |text: &str| {
        let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
        let is_number =
            (1..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
        let number: i64 = is_number.then(|| text.parse().ok())??;
        (1..=largest).contains(&number.abs()).then_some(number)
    };
    text.split(',').map(number).collect()
}

fn positive(text: &str) -> Option<i64> {
    let is_digits = text.bytes().all(|b| b.is_ascii_digit());
    let found = numbers(text, i64::MAX).filter(|_| is_digits)?;
    found.first().copied()
}

fn weekday(text: &str) -> Option<(i64, i64)> {
    let (number, name) = text.split_at_checked(text.len().checked_sub(2)?)?;
    let number = match number {
        "" => 0,
        _ => *numbers(number, 53).filter(|n| n.len() == 1)?.first()?,
    };
    let day = WEEKDAYS.iter().position(|d| *d == name)?;
    Some((number, day as i64))
}

/// Year, month and day
fn date_of(day: i64) -> Option<(i64, u32, u32)> {
    Time::new(TimeKind::Day, day, "")?.date()
}

fn day_of(year: i64, month: u32, day: u32) -> Option<i64> {
    Time::day(year, month, day).map(|t| t.value())
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in(year: i64, month: u32) -> i64 {
    match month {
        2 => 28 + i64::from(is_leap(year)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn weekday_of(day: i64) -> i64 {
    // 1970 began on a Thursday
    (day + 3).rem_euclid(7)
}

impl Rule {
    /// `None` if it is unknown. `start` is a day or a time on the clock, and `zone` its time zone, if that is known.
    pub fn parse(text: &str, start: &Time, zone: Option<&TimeZone>) -> Option<Rule> {
        let mut frequency = None;
        let mut rule = Rule {
            frequency: Frequency::Daily,
            interval: 1,
            count: None,
            until: None,
            months: 0,
            month_days: vec![],
            weekdays: vec![],
            positions: vec![],
            first_weekday: 0,
        };
        let mut seen = vec![];
        for part in text.split(';') {
            let (name, value) = part.split_once('=')?;
            if seen.contains(&name) {
                return None;
            }
            seen.push(name);
            match name {
                "FREQ" => {
                    frequency = Some(match value {
                        "DAILY" => Frequency::Daily,
                        "WEEKLY" => Frequency::Weekly,
                        "MONTHLY" => Frequency::Monthly,
                        "YEARLY" => Frequency::Yearly,
                        _ => return None,
                    });
                }
                "INTERVAL" => rule.interval = positive(value)?,
                "COUNT" => rule.count = Some(positive(value)?.try_into().ok()?),
                "UNTIL" => rule.until = Some(parse_until(value, start, zone)?),
                "BYMONTH" => {
                    for month in value.split(',') {
                        let month = positive(month).filter(|m| *m <= 12)?;
                        rule.months |= 1 << month;
                    }
                }
                "BYMONTHDAY" => rule.month_days = numbers(value, 31)?,
                "BYSETPOS" => rule.positions = numbers(value, 366)?,
                "BYDAY" => rule.weekdays = value.split(',').map(weekday).collect::<Option<_>>()?,
                "WKST" => {
                    let (number, day) = weekday(value)?;
                    rule.first_weekday = (number == 0 && value.len() == 2).then_some(day)?;
                }
                _ => return None,
            }
        }
        rule.frequency = frequency?;
        let has_numbers = rule.weekdays.iter().any(|(n, _)| *n != 0);
        let is_short = matches!(rule.frequency, Frequency::Daily | Frequency::Weekly);
        if has_numbers && is_short || rule.count.is_some() && rule.until.is_some() {
            return None;
        }

        // What it doesn't say is as in the start
        let (_, month, day) = start.date()?;
        let has_days = !rule.weekdays.is_empty() || !rule.month_days.is_empty();
        match rule.frequency {
            Frequency::Weekly if rule.weekdays.is_empty() => {
                rule.weekdays = vec![(0, weekday_of(day_number(start)))];
            }
            Frequency::Monthly if !has_days => rule.month_days = vec![day.into()],
            Frequency::Yearly if !has_days => {
                rule.month_days = vec![day.into()];
                if rule.months == 0 {
                    rule.months = 1 << month;
                }
            }
            _ => {}
        }
        Some(rule)
    }

    /// The start, and then all other times from `from` on, in order. All in milliseconds on the clock. It ends at the latest
    /// when a time would be after `until`.
    pub fn times(&self, start: i64, from: i64, until: i64) -> Times<'_> {
        let day = start.div_euclid(MS_PER_DAY);
        let mut next = 0;
        // With COUNT, the times from before have to be counted
        if self.count.is_none() {
            let days = (from.div_euclid(MS_PER_DAY) - day).max(0);
            // The longest that each can be, so that this is never too late
            let length = match self.frequency {
                Frequency::Daily => 1,
                Frequency::Weekly => 7,
                Frequency::Monthly => 31,
                Frequency::Yearly => 366,
            };
            next = (days / length / self.interval - 1).max(0);
        }
        Times {
            rule: self,
            start,
            from,
            until,
            next,
            last_day: day.max(from.div_euclid(MS_PER_DAY)),
            count: 0,
            days: VecDeque::new(),
            is_started: false,
            is_done: false,
        }
    }

    fn is_in_months(&self, month: u32) -> bool {
        self.months == 0 || self.months & (1 << month) != 0
    }

    /// Add the days of a month that the rule means
    fn add_month(
        &self,
        year: i64,
        month: u32,
        first: i64,
        first_of_year: i64,
        days: &mut VecDeque<i64>,
    ) {
        if !self.is_in_months(month) {
            return;
        }
        let count = days_in(year, month);
        let in_year = self.frequency == Frequency::Yearly && self.months == 0;
        for day in 1..=count {
            let is_day = |d: &i64| *d == day || *d == day - count - 1;
            if !self.month_days.is_empty() && !self.month_days.iter().any(is_day) {
                continue;
            }
            let number = first + day - 1;
            // Such as the second Tuesday, or the last one, of the month or of the year
            let (index, count) = match in_year {
                true => (number - first_of_year, 365 + i64::from(is_leap(year))),
                false => (day - 1, count),
            };
            let place = |n: i64| match n {
                0 => true,
                1.. => n == index / 7 + 1,
                _ => -n == (count - 1 - index) / 7 + 1,
            };
            let weekday = weekday_of(number);
            let is_weekday = |(n, w): &(i64, i64)| *w == weekday && place(*n);
            if self.weekdays.is_empty() || self.weekdays.iter().any(is_weekday) {
                days.push_back(number);
            }
        }
    }

    /// Whether a rule for days or weeks means a day
    fn is_day(&self, number: i64) -> Option<bool> {
        let weekday = weekday_of(number);
        if !self.weekdays.is_empty() && !self.weekdays.iter().any(|(_, w)| *w == weekday) {
            return Some(false);
        }
        if self.months == 0 && self.month_days.is_empty() {
            return Some(true);
        }
        let (year, month, day) = date_of(number)?;
        let (day, count) = (i64::from(day), days_in(year, month));
        let is_day = |d: &i64| *d == day || *d == day - count - 1;
        let is_month_day = self.month_days.is_empty() || self.month_days.iter().any(is_day);
        Some(self.is_in_months(month) && is_month_day)
    }
}

fn day_number(start: &Time) -> i64 {
    match start.kind() {
        TimeKind::Day => start.value(),
        _ => start.value().div_euclid(MS_PER_DAY),
    }
}

/// The parts that say on which days it repeats, such as `BYDAY=MO`. Without them, it is as in the start.
pub fn days_of_rule(text: &str) -> Vec<&str> {
    text.split(';').filter(|p| p.starts_with("BY")).collect()
}

/// The rule for a start that is some days later, where every time is later by the same. `None` if no rule says that, such
/// as for the day after each second Tuesday of a month, or if this one can't be read.
pub fn move_days(text: &str, start: &Time, days: i64) -> Option<String> {
    if days == 0 || days_of_rule(text).is_empty() {
        return Some(text.to_string());
    }
    let rule = Rule::parse(text, start, None)?;
    let is_short = matches!(rule.frequency, Frequency::Daily | Frequency::Weekly);
    if !is_short || rule.months != 0 || !rule.month_days.is_empty() {
        return None;
    }
    let days = days.rem_euclid(7);
    let name = |day: i64| WEEKDAYS[((day + days) % 7) as usize];
    let mut parts: Vec<_> = text.split(';').map(str::to_string).collect();
    for part in parts.iter_mut().filter(|p| p.starts_with("BYDAY=")) {
        let names: Vec<_> = rule.weekdays.iter().map(|(_, day)| name(*day)).collect();
        *part = format!("BYDAY={}", names.join(","));
    }
    // Some days could get into another week than the others. That only matters if weeks are left out or have positions.
    let is_in_next = |day: i64| (day - rule.first_weekday).rem_euclid(7) + days >= 7;
    let with_start = is_in_next(weekday_of(day_number(start)));
    let is_split = rule
        .weekdays
        .iter()
        .any(|(_, d)| is_in_next(*d) != with_start);
    let has_weeks = rule.interval > 1 || !rule.positions.is_empty();
    if rule.frequency == Frequency::Weekly && has_weeks && is_split {
        parts.retain(|p| !p.starts_with("WKST="));
        let first = name(rule.first_weekday);
        // Weeks begin on Monday if nothing else is said
        if first != WEEKDAYS[0] {
            parts.push(format!("WKST={first}"));
        }
    }
    Some(parts.join(";"))
}

/// The form depends on the start: a day, a time on the clock, or a time in UTC if there is a time zone
fn parse_until(text: &str, start: &Time, zone: Option<&TimeZone>) -> Option<Until> {
    let (day, clock) = match text.split_once('T') {
        Some((day, clock)) => (day, Some(clock)),
        None => (text, None),
    };
    let digits = |text: &str, length: usize| -> Option<i64> {
        let is_number = text.len() == length && text.bytes().all(|b| b.is_ascii_digit());
        is_number.then(|| text.parse().ok())?
    };
    let date = digits(day, 8)?;
    let day = day_of(
        date / 10_000,
        (date / 100 % 100) as u32,
        (date % 100) as u32,
    )?;
    let clock = match (start.kind(), clock) {
        (TimeKind::Day, None) => 0,
        (TimeKind::Clock, Some(clock)) => {
            let clock = match start.zone() {
                "" => clock,
                _ => clock.strip_suffix('Z')?,
            };
            let number = digits(clock, 6)?;
            let (hours, minutes, seconds) = (number / 10_000, number / 100 % 100, number % 100);
            if hours > 23 || minutes > 59 || seconds > 59 {
                return None;
            }
            (hours * 3600 + minutes * 60 + seconds) * 1000
        }
        _ => return None,
    };
    Some(Until {
        time: day * MS_PER_DAY + clock,
        zone: zone.cloned(),
    })
}

pub struct Times<'a> {
    rule: &'a Rule,
    start: i64,
    from: i64,
    until: i64,
    /// The day, week, month or year that comes next, counted from the one with the start
    next: i64,
    /// The last day that was found, or where the search began
    last_day: i64,
    count: u32,
    days: VecDeque<i64>,
    is_started: bool,
    is_done: bool,
}

impl Times<'_> {
    /// Find the days in the next period. `None` if there can't be any more.
    fn find_days(&mut self) -> Option<()> {
        let rule = self.rule;
        let start = self.start.div_euclid(MS_PER_DAY);
        let next = self.next.checked_mul(rule.interval)?;
        self.next += 1;
        let first = match rule.frequency {
            Frequency::Daily => {
                let day = start.checked_add(next)?;
                if rule.is_day(day)? {
                    self.days.push_back(day);
                }
                day
            }
            Frequency::Weekly => {
                let in_week = (weekday_of(start) - rule.first_weekday).rem_euclid(7);
                let first = start.checked_add(next.checked_mul(7)?)? - in_week;
                for day in first..first + 7 {
                    // The first week can begin before the year 1, and the last one end after 9999
                    if rule.is_day(day).unwrap_or(false) {
                        self.days.push_back(day);
                    }
                }
                first
            }
            Frequency::Monthly => {
                let (year, month, _) = date_of(start)?;
                let months = (year * 12 + i64::from(month) - 1).checked_add(next)?;
                let (year, month) = (months / 12, (months % 12 + 1) as u32);
                let first = day_of(year, month, 1)?;
                rule.add_month(year, month, first, 0, &mut self.days);
                first
            }
            Frequency::Yearly => {
                let year = date_of(start)?.0.checked_add(next)?;
                let first = day_of(year, 1, 1)?;
                let mut day = first;
                for month in 1..=12 {
                    rule.add_month(year, month, day, first, &mut self.days);
                    day += days_in(year, month);
                }
                first
            }
        };
        if !rule.positions.is_empty() {
            let count = self.days.len() as i64;
            let mut index = 0;
            self.days.retain(|_| {
                index += 1;
                rule.positions
                    .iter()
                    .any(|p| *p == index || *p == index - count - 1)
            });
        }
        let is_over = first > self.until.div_euclid(MS_PER_DAY)
            || first > self.last_day.saturating_add(DAYS_WITHOUT);
        if is_over {
            return None;
        }
        date_of(first.max(start)).map(|_| ())
    }
}

impl Iterator for Times<'_> {
    type Item = i64;

    fn next(&mut self) -> Option<i64> {
        if !self.is_started {
            self.is_started = true;
            self.count = 1;
            return Some(self.start);
        }
        let clock = self.start.rem_euclid(MS_PER_DAY);
        while !self.is_done && self.rule.count.is_none_or(|count| self.count < count) {
            let Some(day) = self.days.pop_front() else {
                if self.find_days().is_none() {
                    self.is_done = true;
                }
                continue;
            };
            let time = day * MS_PER_DAY + clock;
            if time <= self.start {
                continue;
            }
            if time > self.until || self.rule.until.as_ref().is_some_and(|u| u.is_before(time)) {
                break;
            }
            self.count += 1;
            self.last_day = self.last_day.max(day);
            if time >= self.from {
                return Some(time);
            }
        }
        self.is_done = true;
        None
    }
}
