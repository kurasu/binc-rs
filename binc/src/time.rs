//! Times as the values of attributes (SP16): moments, times on a clock, days, and lengths. All are numbers, and have one
//! text each, which is what people see and type.

use std::fmt::{Display, Formatter};
use std::str::FromStr;
use std::sync::Arc;

const MS_PER_DAY: i64 = 86_400_000;
/// The days 0001-01-01 and 9999-12-31, counted from 1970-01-01
const FIRST_DAY: i64 = -719_162;
const LAST_DAY: i64 = 2_932_896;

/// What the number of a `Time` means
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeKind {
    /// Milliseconds since 1970-01-01 00:00 UTC. The same everywhere, such as when something has happened.
    Moment,
    /// Milliseconds since 1970-01-01 00:00 on that clock, such as when something is planned. Which moment it is depends on
    /// the rules of the time zone, which can change.
    Clock,
    /// Days since 1970-01-01
    Day,
    /// A day in every year, such as a birthday. The number is that of the day in 2000.
    DayInEveryYear,
    /// Milliseconds, which can be negative
    Length,
    /// Days, which can be negative. It ends at the same time on the clock, also if clocks are changed in between.
    LengthInDays,
    /// From a later version of the format
    Unknown(u64),
}

impl TimeKind {
    pub fn from_number(number: u64) -> TimeKind {
        match number {
            1 => TimeKind::Moment,
            2 => TimeKind::Clock,
            3 => TimeKind::Day,
            4 => TimeKind::DayInEveryYear,
            5 => TimeKind::Length,
            6 => TimeKind::LengthInDays,
            other => TimeKind::Unknown(other),
        }
    }

    pub fn number(self) -> u64 {
        match self {
            TimeKind::Moment => 1,
            TimeKind::Clock => 2,
            TimeKind::Day => 3,
            TimeKind::DayInEveryYear => 4,
            TimeKind::Length => 5,
            TimeKind::LengthInDays => 6,
            TimeKind::Unknown(number) => number,
        }
    }
}

/// A time that is valid. Its text is as in ISO 8601 and RFC 9557, such as `2027-01-11T18:00:00[Europe/Berlin]`, and can
/// be parsed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Time {
    /// The number, because an application could make a `TimeKind::Unknown` that is known
    kind: u64,
    value: i64,
    /// `None` instead of an empty one
    zone: Option<Arc<str>>,
}

impl Time {
    /// `None` if it isn't valid: only years from 1 to 9999, and a time zone only for `TimeKind::Clock`
    pub fn new(kind: TimeKind, value: i64, zone: &str) -> Option<Time> {
        let kind = TimeKind::from_number(kind.number());
        let is_valid = match kind {
            TimeKind::Moment | TimeKind::Clock => is_day(value.div_euclid(MS_PER_DAY)),
            TimeKind::Day => is_day(value),
            TimeKind::DayInEveryYear => date_of(value).0 == 2000,
            TimeKind::Length | TimeKind::LengthInDays | TimeKind::Unknown(_) => true,
        };
        let may_have_zone = matches!(kind, TimeKind::Clock | TimeKind::Unknown(_));
        (is_valid && (may_have_zone || zone.is_empty())).then(|| Time {
            kind: kind.number(),
            value,
            zone: (!zone.is_empty()).then(|| zone.into()),
        })
    }

    /// Something that has happened, in milliseconds since 1970 UTC
    pub fn moment(milliseconds: i64) -> Option<Time> {
        Time::new(TimeKind::Moment, milliseconds, "")
    }

    /// What a clock shows, in milliseconds as if it showed UTC. The zone is a name such as `Europe/Berlin`, or empty for the
    /// same time on every clock.
    pub fn clock(milliseconds: i64, zone: &str) -> Option<Time> {
        Time::new(TimeKind::Clock, milliseconds, zone)
    }

    /// `None` if there is no such day
    pub fn day(year: i64, month: u32, day: u32) -> Option<Time> {
        Time::new(TimeKind::Day, days_of(year, month, day)?, "")
    }

    /// `None` if there is no such day in any year
    pub fn day_in_every_year(month: u32, day: u32) -> Option<Time> {
        Time::new(TimeKind::DayInEveryYear, days_of(2000, month, day)?, "")
    }

    pub fn length(milliseconds: i64) -> Time {
        Time {
            kind: TimeKind::Length.number(),
            value: milliseconds,
            zone: None,
        }
    }

    pub fn length_in_days(days: i64) -> Time {
        Time {
            kind: TimeKind::LengthInDays.number(),
            value: days,
            zone: None,
        }
    }

    pub fn kind(&self) -> TimeKind {
        TimeKind::from_number(self.kind)
    }

    /// The number, which `kind` explains
    pub fn value(&self) -> i64 {
        self.value
    }

    /// Empty if there is none. It comes from the document, so it may be one that doesn't exist.
    pub fn zone(&self) -> &str {
        self.zone.as_deref().unwrap_or_default()
    }

    /// The year, month and day that this shows. A moment has them in UTC, and a day in every year has 2000. `None` for
    /// others.
    pub fn date(&self) -> Option<(i64, u32, u32)> {
        match self.kind() {
            TimeKind::Moment | TimeKind::Clock => Some(date_of(self.value.div_euclid(MS_PER_DAY))),
            TimeKind::Day | TimeKind::DayInEveryYear => Some(date_of(self.value)),
            _ => None,
        }
    }
}

fn is_day(days: i64) -> bool {
    (FIRST_DAY..=LAST_DAY).contains(&days)
}

/// The number of days from 1970-01-01, in the Gregorian calendar. Years start in March here, so that the leap day is the
/// last one. 400 years always have 146097 days.
fn days_of(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let months = (i64::from(month) + 9) % 12;
    let years = year - i64::from(month <= 2);
    let (era, year_of_era) = (years.div_euclid(400), years.rem_euclid(400));
    let day_of_year = (153 * months + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    // The 31st of a short month would be a day in the next one
    (date_of(days) == (year, month, day)).then_some(days)
}

/// The opposite of `days_of`, for every number
fn date_of(days: i64) -> (i64, u32, u32) {
    let (era, rest) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let (era, day_of_era) = match rest + 719_468 {
        shifted if shifted >= 146_097 => (era + shifted / 146_097, shifted % 146_097),
        shifted => (era, shifted),
    };
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let months = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * months + 2) / 5 + 1;
    let month = (months + 2) % 12 + 1;
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

fn write_fraction(f: &mut Formatter<'_>, milliseconds: u64) -> std::fmt::Result {
    if milliseconds == 0 {
        return Ok(());
    }
    let digits = format!("{milliseconds:03}");
    write!(f, ".{}", digits.trim_end_matches('0'))
}

impl Display for Time {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let sign = if self.value < 0 { "-" } else { "" };
        let size = self.value.unsigned_abs();
        match self.kind() {
            TimeKind::Moment | TimeKind::Clock => {
                let (year, month, day) = date_of(self.value.div_euclid(MS_PER_DAY));
                let ms = self.value.rem_euclid(MS_PER_DAY) as u64;
                let (hours, minutes, seconds) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
                write!(f, "{year:04}-{month:02}-{day:02}T")?;
                write!(f, "{hours:02}:{minutes:02}:{seconds:02}")?;
                write_fraction(f, ms % 1000)?;
                match &self.zone {
                    Some(zone) => write!(f, "[{zone}]"),
                    None if self.kind() == TimeKind::Moment => write!(f, "Z"),
                    None => Ok(()),
                }
            }
            TimeKind::Day => {
                let (year, month, day) = date_of(self.value);
                write!(f, "{year:04}-{month:02}-{day:02}")
            }
            TimeKind::DayInEveryYear => {
                let (_, month, day) = date_of(self.value);
                write!(f, "--{month:02}-{day:02}")
            }
            TimeKind::Length => {
                if size == 0 {
                    return write!(f, "PT0S");
                }
                write!(f, "{sign}PT")?;
                let (hours, minutes, ms) = (size / 3_600_000, size / 60_000 % 60, size % 60_000);
                if hours > 0 {
                    write!(f, "{hours}H")?;
                }
                if minutes > 0 {
                    write!(f, "{minutes}M")?;
                }
                if ms > 0 {
                    write!(f, "{}", ms / 1000)?;
                    write_fraction(f, ms % 1000)?;
                    write!(f, "S")?;
                }
                Ok(())
            }
            TimeKind::LengthInDays => write!(f, "{sign}P{size}D"),
            TimeKind::Unknown(kind) => {
                write!(f, "kind {kind}: {}", self.value)?;
                match &self.zone {
                    Some(zone) => write!(f, "[{zone}]"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// Why a text is not a time. Its text continues “This is …”.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeError(&'static str);

impl Display for TimeError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for TimeError {}

const EXAMPLES: TimeError = TimeError(
    "not a time, such as 2027-03-20, 2027-01-11T18:00, 2027-01-11T18:00[Europe/Berlin], 2027-01-11T17:00Z, --05-01, PT1H30M or P2D",
);
const NO_SUCH_DAY: TimeError = TimeError("not a day that exists, from the year 1 to 9999");
const NO_SUCH_TIME: TimeError = TimeError("not a time from 00:00:00 to 23:59:59");

/// Exactly `count` digits
fn digits(text: &str, count: usize) -> Option<u32> {
    let is_number = text.len() == count && text.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| text.parse().ok())?
}

/// The digits after the point of a second, as milliseconds. What is smaller is left out, because other programs write it.
fn fraction(text: &str) -> Option<i64> {
    let is_number = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let padded: String = text.chars().chain("00".chars()).take(3).collect();
    is_number.then(|| padded.parse().ok())?
}

fn parse_date(text: &str) -> Result<i64, TimeError> {
    let parts: Vec<_> = text.split('-').collect();
    let &[year, month, day] = parts.as_slice() else {
        return Err(EXAMPLES);
    };
    let year = digits(year, 4).ok_or(EXAMPLES)?;
    let month = digits(month, 2).ok_or(EXAMPLES)?;
    let day = digits(day, 2).ok_or(EXAMPLES)?;
    days_of(year.into(), month, day).ok_or(NO_SUCH_DAY)
}

/// Hours and minutes, and seconds if there are any, in milliseconds
fn parse_clock(text: &str) -> Result<i64, TimeError> {
    let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
    let parts: Option<Vec<_>> = whole.split(':').map(|p| digits(p, 2)).collect();
    let (hours, minutes, seconds) = match parts.ok_or(EXAMPLES)?[..] {
        [hours, minutes] if !text.contains('.') => (hours, minutes, 0),
        [hours, minutes, seconds] => (hours, minutes, seconds),
        _ => return Err(EXAMPLES),
    };
    if hours > 23 || minutes > 59 || seconds > 59 {
        return Err(NO_SUCH_TIME);
    }
    let seconds = i64::from(hours) * 3600 + i64::from(minutes) * 60 + i64::from(seconds);
    Ok(seconds * 1000 + fraction(part).ok_or(EXAMPLES)?)
}

/// The offset from UTC at the end, such as `+01:00`, in milliseconds
fn split_offset(text: &str) -> Result<(&str, Option<i64>), TimeError> {
    if let Some(text) = text.strip_suffix(['Z', 'z']) {
        return Ok((text, Some(0)));
    }
    let Some(at) = text.rfind(['+', '-']) else {
        return Ok((text, None));
    };
    let (hours, minutes) = text[at + 1..].split_once(':').ok_or(EXAMPLES)?;
    let hours = digits(hours, 2).ok_or(EXAMPLES)?;
    let minutes = digits(minutes, 2).ok_or(EXAMPLES)?;
    if hours > 23 || minutes > 59 {
        return Err(NO_SUCH_TIME);
    }
    let offset = i64::from(hours * 60 + minutes) * 60_000;
    let sign = if text[at..].starts_with('-') { -1 } else { 1 };
    Ok((&text[..at], Some(sign * offset)))
}

/// After the `P`, such as `T1H30M` or `2D`
fn parse_length(text: &str, sign: i128) -> Result<Time, TimeError> {
    let in_range = |value: i128| i64::try_from(value).map_err(|_| TimeError("too long"));
    let number = |text: &str| -> Result<i128, TimeError> {
        let is_number = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        // More digits than that are too long in every unit, and could overflow below
        match text.trim_start_matches('0').len() {
            _ if !is_number => Err(EXAMPLES),
            0..=20 => text.parse().map_err(|_| EXAMPLES),
            _ => Err(TimeError("too long")),
        }
    };
    let Some(mut rest) = text.strip_prefix('T') else {
        if text.contains('T') {
            return Err(TimeError(
                "a mix of days and hours: write PT26H instead of P1DT2H",
            ));
        }
        let (count, days) = match (text.strip_suffix('D'), text.strip_suffix('W')) {
            (Some(count), _) => (count, 1),
            (_, Some(count)) => (count, 7),
            _ => return Err(EXAMPLES),
        };
        let days = in_range(sign * days * number(count)?)?;
        return Ok(Time::length_in_days(days));
    };
    if rest.is_empty() {
        return Err(EXAMPLES);
    }
    let mut total = 0;
    for (unit, ms) in [('H', 3_600_000), ('M', 60_000)] {
        if let Some((count, after)) = rest.split_once(unit) {
            total += number(count)? * ms;
            rest = after;
        }
    }
    if !rest.is_empty() {
        let seconds = rest.strip_suffix('S').ok_or(EXAMPLES)?;
        let (whole, part) = seconds.split_once('.').unwrap_or((seconds, "0"));
        total += number(whole)? * 1000 + i128::from(fraction(part).ok_or(EXAMPLES)?);
    }
    Ok(Time::length(in_range(sign * total)?))
}

impl FromStr for Time {
    type Err = TimeError;

    /// Reads the text of `Display`. Seconds can be left out, there can be a space instead of the `T`, and a moment can have
    /// another offset than `Z`.
    fn from_str(text: &str) -> Result<Time, TimeError> {
        let (text, zone) = match text.strip_suffix(']') {
            None => (text, ""),
            Some(text) => match text.split_once('[').ok_or(EXAMPLES)? {
                (_, "") => return Err(EXAMPLES),
                parts => parts,
            },
        };
        if let Some(text) = text.strip_prefix("kind ") {
            let (kind, value) = text.split_once(": ").ok_or(EXAMPLES)?;
            let kind = TimeKind::from_number(kind.parse().map_err(|_| EXAMPLES)?);
            let value = value.parse().map_err(|_| EXAMPLES)?;
            return match kind {
                TimeKind::Unknown(_) => Time::new(kind, value, zone).ok_or(EXAMPLES),
                _ => Err(EXAMPLES),
            };
        }
        if !text.is_ascii() {
            return Err(EXAMPLES);
        }
        if let Some((date, clock)) = text.split_once(['T', ' '])
            && !date.contains('P')
        {
            let days = parse_date(date)?;
            let (clock, offset) = split_offset(clock)?;
            let value = days * MS_PER_DAY + parse_clock(clock)?;
            return match offset {
                Some(_) if !zone.is_empty() => Err(TimeError(
                    "a time with both an offset from UTC and a time zone: leave out the offset",
                )),
                Some(offset) => Time::moment(value - offset).ok_or(NO_SUCH_DAY),
                None => Time::clock(value, zone).ok_or(NO_SUCH_DAY),
            };
        }
        if !zone.is_empty() {
            return Err(TimeError(
                "a time zone without a time: write it as 2027-01-11T18:00[Europe/Berlin]",
            ));
        }
        if let Some(text) = text.strip_prefix("--") {
            let (month, day) = text.split_once('-').ok_or(EXAMPLES)?;
            let month = digits(month, 2).ok_or(EXAMPLES)?;
            let day = digits(day, 2).ok_or(EXAMPLES)?;
            return Time::day_in_every_year(month, day).ok_or(NO_SUCH_DAY);
        }
        if let Some(length) = text.strip_prefix('P') {
            return parse_length(length, 1);
        }
        if let Some(length) = text.strip_prefix("-P") {
            return parse_length(length, -1);
        }
        Time::new(TimeKind::Day, parse_date(text)?, "").ok_or(NO_SUCH_DAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_day() {
        assert_eq!(days_of(1, 1, 1), Some(FIRST_DAY));
        assert_eq!(days_of(9999, 12, 31), Some(LAST_DAY));
        assert_eq!(days_of(1970, 1, 1), Some(0));
        let (mut year, mut month, mut day) = (1, 1, 1);
        for days in FIRST_DAY..=LAST_DAY {
            assert_eq!(date_of(days), (year, month, day));
            assert_eq!(days_of(year, month, day), Some(days));
            let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let length = match month {
                2 => 28 + u32::from(is_leap),
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            day += 1;
            if day > length {
                assert_eq!(days_of(year, month, day), None);
                (month, day) = (month + 1, 1);
            }
            if month > 12 {
                (year, month) = (year + 1, 1);
            }
        }
        // Any number can be in a file
        date_of(i64::MIN);
        date_of(i64::MAX);
    }

    #[test]
    fn texts() {
        for (kind, value, zone, text) in [
            (1, 1_799_686_800_000, "", "2027-01-11T17:00:00Z"),
            (1, -1, "", "1969-12-31T23:59:59.999Z"),
            (1, 1_500, "", "1970-01-01T00:00:01.5Z"),
            (
                2,
                1_799_690_400_000,
                "Europe/Berlin",
                "2027-01-11T18:00:00[Europe/Berlin]",
            ),
            (2, 1_799_690_400_000, "", "2027-01-11T18:00:00"),
            (3, 20_897, "", "2027-03-20"),
            (3, FIRST_DAY, "", "0001-01-01"),
            (4, 11_078, "", "--05-01"),
            (4, 11_016, "", "--02-29"),
            (5, 5_400_000, "", "PT1H30M"),
            (5, -900_000, "", "-PT15M"),
            (5, 172_800_050, "", "PT48H0.05S"),
            (5, 0, "", "PT0S"),
            (5, i64::MIN, "", "-PT2562047788015H12M55.808S"),
            (6, 2, "", "P2D"),
            (6, 0, "", "P0D"),
            (6, i64::MIN, "", "-P9223372036854775808D"),
            (7, -3, "", "kind 7: -3"),
            (300, 3, "a]b[", "kind 300: 3[a]b[]"),
        ] {
            let time = Time::new(TimeKind::from_number(kind), value, zone).unwrap();
            assert_eq!(time.to_string(), text);
            assert_eq!(text.parse(), Ok(time), "{text}");
        }
        for (text, same) in [
            ("2027-01-11 18:00", "2027-01-11T18:00:00"),
            ("2027-01-11T18:00[A]", "2027-01-11T18:00:00[A]"),
            ("2027-01-11T01:30+02:00", "2027-01-10T23:30:00Z"),
            ("2027-01-11T01:30:00-02:30", "2027-01-11T04:00:00Z"),
            ("2027-01-11T01:30:00.123456z", "2027-01-11T01:30:00.123Z"),
            ("P2W", "P14D"),
            ("PT90M", "PT1H30M"),
            ("-PT0S", "PT0S"),
        ] {
            assert_eq!(text.parse::<Time>().unwrap().to_string(), same, "{text}");
        }
    }

    #[test]
    fn not_times() {
        for text in [
            "",
            "P",
            "PT",
            "-",
            "--",
            "[",
            "]",
            "[]",
            "1",
            "18:00",
            "2027",
            "2027-1-1",
            "2027-02-29",
            "2027-13-01",
            "0000-01-01",
            "2027-01-11T",
            "2027-01-11T24:00",
            "2027-01-11T18",
            "2027-01-11T18:00.5",
            "2027-01-11T18:00:60",
            "2027-01-11T18:00:00.",
            "2027-01-11T18:00[]",
            "2027-01-11T18:00+01:00[Europe/Berlin]",
            "2027-01-11T18:00Z[Europe/Berlin]",
            "2027-01-11T18:00+1",
            "0001-01-01T00:00+01:00",
            "2027-01-11[Europe/Berlin]",
            "2027-01-11T18:0٣",
            "--02-30",
            "--2-3",
            "P1M",
            "P1Y",
            "P1DT2H",
            "PT1M1H",
            "PT+1H",
            "PT1.5H",
            "PT99999999999999999999999999999999999999999H",
            "P9223372036854775808D",
            "PT-1H",
            "kind 3: 1",
            "kind 7",
        ] {
            assert!(text.parse::<Time>().is_err(), "{text}");
        }
    }

    #[test]
    fn what_is_valid() {
        let new = |kind, value, zone| Time::new(TimeKind::from_number(kind), value, zone);
        let (first, last) = (FIRST_DAY * MS_PER_DAY, (LAST_DAY + 1) * MS_PER_DAY - 1);
        for kind in [1, 2] {
            assert!(new(kind, first, "").is_some() && new(kind, last, "").is_some());
            assert!(new(kind, first - 1, "").is_none() && new(kind, last + 1, "").is_none());
        }
        assert!(new(3, FIRST_DAY - 1, "").is_none() && new(3, LAST_DAY + 1, "").is_none());
        assert!(new(4, 10_956, "").is_none() && new(4, 11_323, "").is_none());
        assert!(new(4, 10_957, "").is_some() && new(4, 11_322, "").is_some());
        for kind in [1, 3, 4, 5, 6] {
            assert!(new(kind, 11_000, "UTC").is_none());
        }
        assert!(new(0, i64::MAX, "UTC").is_some());
        // It can't be used to get around the rules
        assert!(Time::new(TimeKind::Unknown(3), i64::MAX, "").is_none());
    }
}
