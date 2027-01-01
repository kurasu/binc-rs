# `binc.event`

Something that happens at a time, as in a calendar. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | iCalendar |
|---|---|---|
| `start` | A planned time: a day, or a time on the clock. The only field that has to be there. | `DTSTART` |
| `duration` | How long it takes, see below | `DURATION`, `DTEND` |
| `status` | Missing: `confirmed`. `tentative`, `cancelled`. Anything else is shown as it is. | `STATUS` |
| `location` | String | `LOCATION` |
| `place` | Reference to the [place](place.md#in-an-event), which counts [only if it has the same name as the text](about.md#a-reference-next-to-a-text) | |
| `repeat` | String: a rule as in iCalendar, such as `FREQ=WEEKLY;BYDAY=MO` | `RRULE` |
| Nodes of type [`binc.participant`](person.md#bincparticipant) directly in it | Those who take part | `ATTENDEE` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links | `URL` |
| Nodes of type [`binc.file`](file.md) directly in it | Small files | `ATTACH` |
| Nodes of type [`binc.reminder`](reminder.md) directly in it | When to tell somebody | `VALARM` |
| Nodes of type [`binc.event.change`](#binceventchange) directly in it | Single times that are different | `RECURRENCE-ID`, `EXDATE`, `RDATE` |

- **An event without a `start`** isn't in any calendar, but stays in the document. A moment, such as `2027-01-11T17:00:00Z`, isn't a planned time. An import of one uses the time zone `Etc/UTC`.
- **Events and tasks can be in each other.** A task in an event is still a task, and an event in another one is an event of its own.

## How long it takes

It isn't the end that is stored, so that moving an event changes one value.

| `start` | `duration` | |
|---|---|---|
| A day | In days, such as `P3D` | The last day is the start and two more. |
| A day | Missing | That day |
| A time on the clock | A length, such as `PT1H30M` | The time that really passes. A party that starts at 19:00 and takes 8 hours ends at 04:00 if summer time begins in that night. |
| A time on the clock | In days, such as `P1D` | Until the same time on the clock, days later |
| A time on the clock | Missing | It has no end, such as a reminder to call somebody. |

Everything else is unknown, as if it was missing: hours for something that starts on a day, and lengths that aren't more than zero.

## Repeating

`repeat` is the value of `RRULE` in [iCalendar, section 3.3.10](https://www.rfc-editor.org/rfc/rfc5545#section-3.3.10), without the name in front. Most languages have a library for it. It is text because it is a rule and not a time.

- **`start` is always the first time,** and counts for `COUNT`, even if it doesn't fit the rule. iCalendar leaves that open, so many libraries leave it out, and programs have to add it.
- **It repeats on the clock of the time zone.** A meeting at 10:00 stays at 10:00 when the clocks change. For times that don't exist or happen twice, the [rules in SP16](../spec-proposals/sp16-times.md#finding-the-moment-of-a-time-on-the-clock) apply.
- **Days that don't exist are left out,** such as 31 February, and don't count.
- **`UNTIL`** is the last time that is possible, and is included. Its form depends on `start`, as in iCalendar: a day for a day (`20270320`), a time on the clock for one without a zone (`20270320T100000`), and UTC for one with a zone (`20270320T090000Z`).
- **A rule that a program can't read** is shown as text, with the times that are known without it: `start`, and the changes. The program doesn't replace it.
- **Rules come from others,** and most have no end. A program only looks for the times that it shows, and gives up at some point, because a rule can also have no time at all, such as `FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30`.

Programs in Rust can use the crate `binc-conventions` for all of this, which also finds the times in a week or a month without looking at all before that. Its module `edit` has the changes that are easy to get wrong: another start, with everything that has to move along, the end of a rule, the node for a single time, and one time and all that follow as an event of their own.

## `binc.event.change`

One time that is different from the others, as a node in the event.

| Field | Value |
|---|---|
| `of` | When it would have been: a time of the same kind as `start` |
| `start`, `duration`, `status`, `location`, `text`, the name | What is different this time. What is missing is as in the event. An empty `location` or `text` means that there is none. |
| `place` | Belongs to the `location` here. With only one of the two, the other one of the event [doesn't count](place.md#in-an-event). |
| Nodes of type `binc.participant` in it | See below |
| Nodes of type [`binc.reminder`](reminder.md) in it | Only for this time |

- **With `cancelled`,** it doesn't take place, and isn't shown with the others.
- **If `of` isn't one of the times, it is one more.** So this is also how to add a single time, and nothing that somebody has written disappears when the rule is changed. It doesn't count for `COUNT`.
- **Only the day and the time in `of` count,** and not a time zone. It is always the one of `start`, so changing that needs no change here. A `start` in a change is a planned time as any other, with its own zone.
- **Several changes of the same time** can come from two people at once. They are applied in the order of the nodes, so the last one wins for each field.
- **Participants** are those of the event and those here. One here replaces the one with the same `person`, or with the same name if neither has a `person`. So somebody can decline a single time.
- **Without `of`,** or with one of another kind, it is unknown and has no effect.
- `repeat`, `uid` and tags are only those of the event.

Two edits of a repeated event need care:

- **Moving all of them.** The program that changes `start` or the rule moves every `of` along. If somebody else adds a change at the same moment, it is left at the old time. iCalendar has the same problem.
- **Changing this one and all that follow.** End the rule with `UNTIL`, and add a new event with a new `uid`.
  - Its `start` is the `of` of the first time that it gets. The rule stays the same, but a `COUNT` is less by the times before.
  - The changes of its times are moved into it, also those that are one more time. Fields, tags, participants, bookmarks, and [reminders with a length](reminder.md#when-an-event-is-split) are copied. Everything else, such as tasks, files and comments, stays in the old one.
  - If `UNTIL` can't say where the old one ends, because nobody knows the time zone, it ends with `COUNT`.
  - If somebody else adds a change for a later time at the same moment, it is left in the old event, as one more time.

## Not now

A second time zone for the end of a flight, several rules for one event, and whether somebody counts as busy. They can be added later, without changing what is here.

## Examples

[`events.binc`](examples/events.binc) and [what is in it](examples/events.json). Single events, with what is easy to get wrong:

- Summer time begins in the night after "Party". It takes 8 hours and ends at 04:00, but "Rent a van" takes a day and ends at the same time as it began.
- "Open day" has hours, which don't fit to a day.
- "Call the station" has a time zone that nobody knows, so there is no moment for it.
- "Webinar" and "Fireworks" have no planned time.
- "Print the plan" is a task in an event, and "Delivery" an event in a task.

```
Spring party  #1
  Planning  binc.event  [important]  start=2026-03-12T18:00:00[Europe/Berlin]  duration=PT1H30M  location=Room 1  text=Bring your ideas.\nAnd a pen.  uid=9b0d7c1a-3d5e-4f0e-8f5b-1c2d3e4f5a02  #2
    Tom  binc.participant  person=Tom (People#7)  reply=accepted  #3
    Somebody from the venue  binc.participant  #4
    Print the plan  binc.task  #5
  Party  binc.event  start=2026-03-28T19:00:00[Europe/Berlin]  duration=PT8H  #6
  Rent a van  binc.event  start=2026-03-28T09:00:00[Europe/Berlin]  duration=P1D  #7
Company trip  binc.event  start=2026-06-12  duration=P3D  status=tentative  #8
Open day  binc.event  start=2026-06-20  duration=PT5H  #9
Wake-up call  binc.event  start=2026-03-29T07:00:00  #10
Video call  binc.event  start=2026-03-20T15:00:00[America/New_York]  duration=PT1H  #11
Call the station  binc.event  start=2026-04-01T12:00:00[Example/Nowhere]  duration=PT1H  #12
Concert  binc.event  start=2026-05-02T20:00:00[Europe/Berlin]  status=cancelled  #13
Market  binc.event  start=2026-05-09  status=postponed  #14
Webinar  binc.event  start=2026-03-25T17:00:00Z  #15
Fireworks  binc.event  start=soon  com.example.color=red  #16
Ideas  com.example.note  #17
  Picnic  binc.event  start=2026-07-04  #18
Set up the tent  binc.task  #19
  Delivery  binc.event  start=2026-03-27T08:00:00[Europe/Berlin]  duration=PT30M  #20
```

[`repeating.binc`](examples/repeating.binc) and [when all of that takes place](examples/repeating.json):

- "Weekly meeting" has one time that is cancelled, one that was moved and has other people, and one more on 2 April.
- "Reading club" was changed twice at the same time. In the end it is on 13 May, `tentative`, and without a location.
- "Choir" has two changes without an effect.
- "Backup" is at 02:30. That time doesn't exist on 29 March, so it is at 03:30 once. "Maintenance" is at a time that happens twice on 25 October, and takes the first.
- "Watering", "Morning run" and "Cleaning" have the three forms of `UNTIL`.
- "Course" starts on a Thursday, and is on Tuesdays after that.
- "Pay the rent" and "Leap day" leave out days that don't exist.
- "Night walk" has a rule that no program knows, and "Never again" one that never finds another day.

```
Weekly meeting  binc.event  start=2026-03-16T10:00:00[Europe/Berlin]  duration=PT1H30M  repeat=FREQ=WEEKLY;COUNT=4  location=Room 1  #1
  Tom Reed  binc.participant  person=Tom Reed (People#7)  reply=accepted  #2
  Lena Fischer  binc.participant  reply=accepted  #3
  binc.event.change  of=2026-03-23T10:00:00  status=cancelled  #4
  Long meeting  binc.event.change  of=2026-03-30T10:00:00  start=2026-03-30T14:00:00[Europe/Berlin]  duration=PT3H  location=Room 2  #5
    Tom  binc.participant  person=Tom Reed (People#7)  reply=tentative  #6
    Lena Fischer  binc.participant  reply=declined  #7
    A guest  binc.participant  #8
  binc.event.change  of=2026-04-02T10:00:00[America/New_York]  #9
Reading club  binc.event  start=2026-05-05T19:00:00[Europe/Berlin]  duration=PT2H  repeat=FREQ=WEEKLY;COUNT=2  location=Library  #10
  binc.event.change  of=2026-05-12T19:00:00  status=tentative  location=Room 3  #11
  binc.event.change  of=2026-05-12T19:00:00  start=2026-05-13  location=  #12
Choir  binc.event  start=2026-01-07  repeat=FREQ=WEEKLY;COUNT=2  #13
  binc.event.change  status=cancelled  of=2026-01-14T10:00:00  #14
  binc.event.change  status=cancelled  #15
Backup  binc.event  start=2026-03-28T02:30:00[Europe/Berlin]  duration=PT1H  repeat=FREQ=DAILY;COUNT=3  #16
Maintenance  binc.event  start=2026-10-25T02:30:00[Europe/Berlin]  duration=PT2H  #17
  binc.event.change  of=2026-11-01T02:30:00  #18
Watering  binc.event  start=2026-10-21T10:00:00[Europe/Berlin]  repeat=FREQ=DAILY;INTERVAL=2;UNTIL=20261029T090000Z  #19
Morning run  binc.event  start=2026-01-05T07:00:00  duration=PT45M  repeat=FREQ=WEEKLY;BYDAY=MO,WE,FR;UNTIL=20260116T070000  #20
Cleaning  binc.event  start=2026-07-01  repeat=FREQ=DAILY;UNTIL=20260703  #21
Course  binc.event  start=2026-09-03T18:00:00[Europe/Berlin]  duration=PT2H  repeat=FREQ=WEEKLY;BYDAY=TU;COUNT=3  #22
Pay the rent  binc.event  start=2026-01-31  repeat=FREQ=MONTHLY;COUNT=3  #23
Leap day  binc.event  start=2024-02-29  repeat=FREQ=YEARLY  #24
Team lunch  binc.event  start=2026-01-30T12:00:00[Europe/Berlin]  repeat=FREQ=MONTHLY;BYDAY=-1FR  #25
Close the books  binc.event  start=2026-01-30  repeat=FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3  #26
Night walk  binc.event  start=2026-01-03T20:00:00  repeat=every full moon  #27
Never again  binc.event  start=2026-02-01  repeat=FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30  #28
```

## Decisions

By the spec owner on 2026-12-23, about questions that came up while writing the example files:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Does `start` count if it doesn't fit the rule? | Always, as in [JSCalendar, section 4.3.3](https://www.rfc-editor.org/rfc/rfc8984#section-4.3.3). What a person has typed as the start always takes place. | iCalendar calls the result undefined. |
| 2 | What is a change whose `of` isn't one of the times? | One more time, as in JSCalendar. It is the only way to have single times that fit no rule, and what programs don't know from the start would be missing later. | It has no effect. Then a change that somebody forgot to move disappears without a word. |
| 3 | Does the time zone in `of` count? | No. | It has to be the same, and changing the zone of an event has to change all of them. |
| 4 | Two changes of the same time? | Both, in the order of the nodes | Only the last one, which loses what the other person did |
| 5 | Participants in a change? | They are added, or replace the same person. | They replace all, as in iCalendar. Then somebody who is invited later is missing in every change. |
| 6 | In which form is `UNTIL`? | As in iCalendar, so UTC if there is a zone. Libraries need it. | The time on the clock, as in JSCalendar. It fits better to our times, but the text isn't an iCalendar rule any more. |

## Changes

- 2026-12-23: The first version
- 2026-12-24: Links
- 2027-01-01: What goes into the new event when one time and all that follow are changed, `place`, files and reminders
