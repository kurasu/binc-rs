# `binc.reminder`

When somebody wants to be told about an [event](event.md) or a [task](task.md). The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply.

| Field | Value | iCalendar |
|---|---|---|
| `at` | When, see below. The only field that has to be there. | `TRIGGER` |
| `relative-to` | `start` or `end`, only for a length | `RELATED` |
| [`about`](about.md) | Reference to the event, a change of it, or the task, if it isn't directly in it | |
| Name of the node | What to show. Missing: the name of the event or task. | `DESCRIPTION` |

## When

| `at` | |
|---|---|
| A length, such as `-PT15M` | That long before, or after if it isn't negative. `PT0S` is at that moment. |
| A length in days, such as `-P1D` | At the same time on the clock, days before |
| A time on the clock, or a moment | Then, and only once, also if the event repeats |
| Anything else, also a day | Unknown. Nothing happens, but it stays in the document. |

- **A length counts from the `start` of an event, or the `due` of a task.** `relative-to` can say otherwise: `end` is the end of an event or the `due` of a task, as in iCalendar and JSCalendar. If that time is missing, or the value is unknown, nothing happens.
- **A day begins at 0:00** on the clock of whoever looks. So `-PT15H` for a birthday is 9:00 on the day before. The end of a day is 0:00 of the next one.
- **The clock is that of the event or the task.** If it has no time zone, or one that nobody knows, it is the clock of whoever looks.
- **If an event repeats,** a length counts for each time, with its own start if that was moved. One in a [change](event.md#binceventchange), or about it, is only for that time.
- **Nothing happens** for what is `cancelled`, and for a task that is `completed`.
- **Nothing happens without an event or a task,** also for one with a time of its own. If it was removed, or can't be opened, nobody knows if it still takes place. To be told something at a time, make a task, and put the reminder into it.
- An import from iCalendar only takes the time. How often it rings, with which sound, and sending mail are left out.

## For whom

**A document is shared, and a reminder is personal.** A program also can't find out [which person somebody is](person.md). So:

- **A reminder in an event or a task is for everybody who uses the document,** such as "the room closes in ten minutes".
- **One's own reminders for the events of others** are in a document of one's own, with [`about`](about.md). Nobody else sees them, and they work on all devices that have that document.
- **Each program asks once for each document** if its reminders may ring here, unless the document was made in it. iCalendar advises [the same](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.6.6): alarms that somebody hasn't set themselves are ignored, or need a yes.
- **Never more than showing something and a sound.** A document can't make a program send mail, open an address, or start anything.

**That somebody has seen it isn't in the document.** Otherwise one person silences all others. [RFC 9074](https://www.rfc-editor.org/rfc/rfc9074.html#section-6) stores it, but for calendars that have one owner. Each program remembers it for itself, so a phone and a computer both ring.

## When an event is split

If [one time and all that follow](event.md#binceventchange) are changed, the new event gets a copy of each reminder with a length. Those with a time of their own stay in the old one. One's own reminders, in other documents, are still about the old event, so a program that splits it can't bring them along. It tells
nobody about the later times then, which is the price of reminders that only one person can see.

## Not in it

| | Why |
|---|---|
| Seen, and "again in ten minutes" | See above. Could be added for reminders with `about`, which belong to one person. |
| A default for all events | A setting of the program |
| Reminders at a place | Needs to know where somebody is, all the time |

## In the crate

`binc-conventions` has `Reminder`, which finds all reminders between two moments, without looking at all times of an event before that.

## Examples

[`reminders.binc`](examples/reminders.binc) and [what is in it](examples/reminders.json), where `about` is what a reminder belongs to, and `times` are the moments for the first ten times of the event, for somebody with the clock of `Europe/Berlin`. Some things are easy to get wrong:

- "Planning" is cancelled once and moved once. The reminders go along with the time that was moved, and the one in the change is there as well.
- The clock changes in the night before "Breakfast". A day before is at the same time on the clock, and 24 hours before is an hour earlier.
- "Birthday" starts at midnight, so 15 hours before is 9:00 on the day before. It ends at the next midnight.
- "Video call" is in New York, and "Morning run" wherever somebody is.
- "Breakfast" has no end and "Send invitations" no start, so reminders relative to those do nothing. Neither do those of "Concert" and "Book a room", which are cancelled and done.
- The last four of "Morning run" have a `relative-to` that is unknown, a day, a text, and nothing at all.
- Three reminders in "Mine" are about something, one of them in `events.binc`. The last two belong to something that was removed, and to nothing. One in "Send invitations" is about "Morning run".

```
Planning  binc.event  start=2027-01-11T18:00:00[Europe/Berlin]  duration=PT1H30M  repeat=FREQ=WEEKLY;COUNT=4  #1
  binc.reminder  at=-PT15M  #2
  Print the plan  binc.reminder  at=-P1D  relative-to=start  #3
  Close the windows  binc.reminder  at=PT0S  relative-to=end  #4
  Order the food  binc.reminder  at=2027-01-08T12:00:00  #5
  binc.event.change  of=2027-01-18T18:00:00  status=cancelled  #6
    binc.reminder  at=-PT1H  #7
  Planning, in the morning  binc.event.change  of=2027-01-25T18:00:00  start=2027-01-26T10:00:00[Europe/Berlin]  #8
    binc.reminder  at=-PT1H  #9
    Get the key  binc.reminder  at=2027-01-25T09:00:00Z  added=2026-12-27T10:00:00Z  #10
Breakfast  binc.event  start=2027-03-28T09:00:00[Europe/Berlin]  #11
  Same time on the clock  binc.reminder  at=-P1D  #12
  24 hours  binc.reminder  at=-PT24H  #13
  binc.reminder  at=PT0S  relative-to=end  #14
Birthday  binc.event  start=2027-05-01  repeat=FREQ=YEARLY;COUNT=2  #15
  Call  binc.reminder  at=-PT15H  #16
  It was yesterday  binc.reminder  at=PT0S  relative-to=end  #17
Video call  binc.event  start=2027-03-20T15:00:00[America/New_York]  duration=P1D  #18
  binc.reminder  at=-PT10M  #19
  binc.reminder  at=-P1D  relative-to=end  #20
Morning run  binc.event  start=2027-06-01T07:00:00  #21
  binc.reminder  at=PT0S  #22
  binc.reminder  at=-PT1H  relative-to=middle  #33
  binc.reminder  at=2027-06-01  #34
  binc.reminder  at=-PT1H  #35
  binc.reminder  #36
Concert  binc.event  start=2027-02-20T20:00:00[Europe/Berlin]  status=cancelled  #23
  binc.reminder  at=-PT1H  #24
  binc.reminder  at=2027-02-20T12:00:00  #25
Send invitations  binc.task  due=2027-02-15  #26
  binc.reminder  at=2027-02-13T10:00:00  #27
  binc.reminder  at=-P1D  #28
  binc.reminder  at=PT18H  relative-to=end  #29
  binc.reminder  at=-PT1H  relative-to=start  #30
  binc.reminder  at=-PT3H  about=Morning run (#21)  #41
Book a room  binc.task  status=completed  due=2027-02-15  #31
  binc.reminder  at=-P1D  #32
Mine  binc.folder  #37
  binc.reminder  at=-PT2H  about=Birthday (#15)  #38
  binc.reminder  at=-PT2H  about=Planning (Events#2)  #39
  binc.reminder  at=-PT30M  about=Planning, in the morning (#8)  #40
  binc.reminder  at=2027-01-10T10:00:00  about=Old (#999)  #42
  binc.reminder  at=2027-01-10T10:00:00  #43
Not a reminder for others  reminder  #44
```

## Decisions

By the spec owner on 2027-01-01, all as proposed:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Is a reminder in a shared document for everybody, and one's own in one's own document? | Yes | A `person` in each, and programs that ask who somebody is |
| 2 | Is it left out who has seen it? | Yes, for now. The price is that all devices of a person ring. | A field for reminders with `about`, which belong to one person |
| 3 | Is `relative-to` there from the start? | Yes. It changes what `at` means, so it [can't be added later](../conventions.md#4-a-convention-only-grows). | Only the start |

## Changes

- 2026-12-27: The first draft
- 2027-01-01: Accepted, with example files. New are whose clock counts, reminders about a change, those that belong to nothing, and what happens when an event is split.
