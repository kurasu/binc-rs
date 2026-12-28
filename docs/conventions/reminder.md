# `binc.reminder`

Status: **draft** of 2026-12-27, to be decided. No program has it yet.

When somebody wants to be told about an [event](event.md) or a [task](task.md). The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply.

| Field | Value | iCalendar |
|---|---|---|
| `at` | When, see below. The only field that has to be there. | `TRIGGER` |
| `relative-to` | `start` or `end`, only for a length | `RELATED` |
| [`about`](about.md) | Reference to the event or task, if it isn't directly in it | |
| Name of the node | What to show. Missing: the name of the event or task. | `DESCRIPTION` |

```
Planning  binc.event  start=2027-01-11T18:00:00[Europe/Berlin]  repeat=FREQ=WEEKLY
  binc.reminder  at=-PT15M
  Print the plan  binc.reminder  at=-P1D
Send invitations  binc.task  due=2027-02-15
  binc.reminder  at=2027-02-13T10:00:00
```

## When

| `at` | |
|---|---|
| A length, such as `-PT15M` | That long before, or after if it isn't negative. `PT0S` is at that moment. |
| A length in days, such as `-P1D` | At the same time on the clock, days before |
| A time on the clock, or a moment | Then, and only once |
| Anything else, also a day | Unknown. Nothing happens, but it stays in the document. |

- **A length counts from the `start` of an event, or the `due` of a task.** `relative-to` can say otherwise: `end` is the end of an event or the `due` of a task, as in iCalendar and JSCalendar. If that time is missing, or the value is unknown, nothing happens.
- **A day begins at 0:00** on the clock of whoever looks. So `-PT15H` for a birthday is 9:00 on the day before. The end of a day is 0:00 of the next one.
- **If an event repeats,** a length counts for each time, with its own start if that was moved. One in a [change](event.md#binceventchange) is only for that time.
- **Nothing happens** for what is `cancelled`, and for a task that is `completed`.
- An import from iCalendar only takes the time. How often it rings, with which sound, and sending mail are left out.

## For whom

**A document is shared, and a reminder is personal.** A program also can't find out [which person somebody is](person.md). So:

- **A reminder in an event or a task is for everybody who uses the document,** such as "the room closes in ten minutes".
- **One's own reminders for the events of others** are in a document of one's own, with [`about`](about.md). Nobody else sees them, and they work on all devices that have that document.
- **Each program asks once for each document** if its reminders may ring here, unless the document was made in it. iCalendar advises [the same](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.6.6): alarms that somebody hasn't set themselves are ignored, or need a yes.
- **Never more than showing something and a sound.** A document can't make a program send mail, open an address, or start anything.

**That somebody has seen it isn't in the document.** Otherwise one person silences all others. [RFC 9074](https://www.rfc-editor.org/rfc/rfc9074.html#section-6) stores it, but for calendars that have one owner. Each program remembers it for itself, so a phone and a computer both ring.

## Not in it

| | Why |
|---|---|
| Seen, and "again in ten minutes" | See above. Could be added for reminders with `about`, which belong to one person. |
| A default for all events | A setting of the program |
| Reminders at a place | Needs to know where somebody is, all the time |

## What it needs

Nothing in the format. [SP16](../spec-proposals/sp16-times.md) has negative lengths for this. In programs: `binc-conventions` would find the next reminders without looking at all events for ever, as it does for the times of events.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Is a reminder in a shared document for everybody, and one's own in one's own document? | **Yes.** The other way is a `person` in each, and programs that ask who somebody is. |
| 2 | Is it left out who has seen it? | **Yes, for now.** The price is that all devices of a person ring. |
| 3 | Is `relative-to` there from the start? | **Yes.** It changes what `at` means, so it [can't be added later](../conventions.md#4-a-convention-only-grows). |

## Changes

- 2026-12-27: The first draft
