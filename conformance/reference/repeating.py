"""The times of an event that repeats, as in docs/conventions/event.md

Rules are those of iCalendar (RFC 5545, section 3.3.10). This knows the parts that calendars use for days, but not
BYWEEKNO, BYYEARDAY, and those for hours and less.
"""

import calendar
import re
from datetime import date, datetime, timedelta, timezone
from zoneinfo import ZoneInfo

WEEKDAYS = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
FREQUENCIES = ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"]
YEARS_WITHOUT = 100  # then there is no other time


class UnknownRule(Exception):
    pass


def zone_named(name):
    try:
        return ZoneInfo(name) if name else None
    except (KeyError, ValueError, OSError):
        return None


def moment(time, zone):
    """The first one if the clock shows this time twice, and the offset from before if it skips it (SP16)"""
    return time.replace(tzinfo=zone, fold=0).astimezone(timezone.utc)


def numbers(text, largest, smallest=1):
    if not re.fullmatch(r"[+-]?\d{1,9}(,[+-]?\d{1,9})*", text):
        raise UnknownRule
    found = [int(n) for n in text.split(",")]
    if any(not smallest <= abs(n) <= largest for n in found):
        raise UnknownRule
    return found


class Rule:
    def __init__(self, text, start, is_day, zone_name):
        parts = [part.partition("=")[::2] for part in text.split(";")]
        rule = dict(parts)
        self.frequency = rule.pop("FREQ", None)
        if self.frequency not in FREQUENCIES or len(rule) + 1 != len(parts):
            raise UnknownRule
        self.start = start
        self.interval = numbers(rule.pop("INTERVAL", "1"), 999_999_999)[0]
        self.count = numbers(rule.pop("COUNT"), 999_999_999)[0] if "COUNT" in rule else None
        self.until = rule.pop("UNTIL", None)
        self.months = numbers(rule.pop("BYMONTH"), 12) if "BYMONTH" in rule else []
        self.month_days = numbers(rule.pop("BYMONTHDAY"), 31) if "BYMONTHDAY" in rule else []
        self.positions = numbers(rule.pop("BYSETPOS"), 366) if "BYSETPOS" in rule else []
        self.weekdays = []
        for weekday in rule.pop("BYDAY").split(",") if "BYDAY" in rule else []:
            match = re.fullmatch(r"([+-]?(?:[1-9]|[1-4]\d|5[0-3]))?(MO|TU|WE|TH|FR|SA|SU)", weekday)
            if not match or match[1] and self.frequency in ("DAILY", "WEEKLY"):
                raise UnknownRule
            self.weekdays.append((int(match[1] or 0), WEEKDAYS.index(match[2])))
        first = rule.pop("WKST", "MO")
        if rule or first not in WEEKDAYS or self.until and self.count:
            raise UnknownRule
        if min(self.interval, self.count or 1, *self.months, 1) < 1:
            raise UnknownRule
        self.first_weekday = WEEKDAYS.index(first)

        # The form depends on the start
        self.zone = zone_named(zone_name)
        if self.until:
            form = "%Y%m%d" if is_day else "%Y%m%dT%H%M%SZ" if zone_name else "%Y%m%dT%H%M%S"
            try:
                self.until = datetime.strptime(self.until, form)
            except ValueError:
                raise UnknownRule from None
            if self.zone:
                self.until = self.until.replace(tzinfo=timezone.utc)

        # What the rule doesn't say is as in the start
        if self.frequency == "WEEKLY" and not self.weekdays:
            self.weekdays = [(0, start.weekday())]
        if self.frequency in ("MONTHLY", "YEARLY") and not self.weekdays and not self.month_days:
            self.month_days = [start.day]
            if self.frequency == "YEARLY" and not self.months:
                self.months = [start.month]

    def period(self, n):
        """The first day and the number of days of the nth day, week, month or year"""
        n *= self.interval
        day = self.start.date()
        if self.frequency == "DAILY":
            return day + timedelta(n), 1
        if self.frequency == "WEEKLY":
            return day + timedelta(7 * n - (day.weekday() - self.first_weekday) % 7), 7
        if self.frequency == "MONTHLY":
            months = day.year * 12 + day.month - 1 + n
            first = date(months // 12, months % 12 + 1, 1)
            return first, calendar.monthrange(first.year, first.month)[1]
        return date(day.year + n, 1, 1), 366 if calendar.isleap(day.year + n) else 365

    def matches(self, day):
        in_month = calendar.monthrange(day.year, day.month)[1]
        if self.months and day.month not in self.months:
            return False
        if self.month_days and not {day.day, day.day - in_month - 1} & set(self.month_days):
            return False
        # Such as the second Tuesday, or the last one, of the month or of the year
        index, count = day.day, in_month
        if self.frequency == "YEARLY" and not self.months:
            index, count = day.timetuple().tm_yday, 366 if calendar.isleap(day.year) else 365
        places = {0, (index + 6) // 7, -((count - index) // 7 + 1)}
        return not self.weekdays or any(w == day.weekday() and n in places for n, w in self.weekdays)

    def is_after_end(self, time):
        if not self.until:
            return False
        return (moment(time, self.zone) if self.zone else time) > self.until

    def times(self):
        """The start, and then all others in order. There can be no end."""
        yield self.start
        count = 1
        n = 0
        last = self.start
        while count != self.count:
            try:
                first, length = self.period(n)
                days = [d for i in range(length) if self.matches(d := first + timedelta(i))]
            except (ValueError, OverflowError):
                return  # after the year 9999
            if first.year > last.year + YEARS_WITHOUT:
                return
            if self.positions:
                places = {p - 1 if p > 0 else len(days) + p for p in self.positions}
                days = [d for i, d in enumerate(days) if i in places]
            for day in days:
                time = datetime.combine(day, self.start.time())
                if time <= self.start:
                    continue
                if self.is_after_end(time):
                    return
                yield time
                last = time
                count += 1
                if count == self.count:
                    return
            n += 1
