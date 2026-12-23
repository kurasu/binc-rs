//! Time zones. All times are in milliseconds, on a clock as if that showed UTC.

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// `None` if there is none, or if nobody knows it here
pub fn find(name: &str) -> Option<TimeZone> {
    TimeZone::get(name).ok().filter(|_| !name.is_empty())
}

/// The moment when a clock shows a time. If it does that twice, it is the first one, and if it skips the time, it is as if
/// the clock had not been changed yet (SP16). `None` at the end of the year 9999.
pub fn to_moment(clock: i64, zone: &TimeZone) -> Option<i64> {
    let time = TimeZone::UTC.to_datetime(Timestamp::from_millisecond(clock).ok()?);
    let moment = zone.to_ambiguous_timestamp(time).compatible().ok()?;
    Some(moment.as_millisecond())
}

pub fn to_clock(moment: i64, zone: &TimeZone) -> Option<i64> {
    let offset = zone.to_offset(Timestamp::from_millisecond(moment).ok()?);
    Some(moment + i64::from(offset.seconds()) * 1000)
}
