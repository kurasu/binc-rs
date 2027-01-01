# `binc.task`

Something that somebody has to do. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | iCalendar |
|---|---|---|
| `status` | See below | `STATUS` |
| `completed` | A moment. Only counts if the status is `completed`. | `COMPLETED` |
| `due`, `start` | A planned time: a day, or a time on the clock | `DUE`, `DTSTART` |
| `assignee` | Reference to the [person](person.md) who is responsible | `ATTENDEE` |
| Nodes of type [`binc.participant`](person.md#bincparticipant) in it | Others who take part, as in an event | `ATTENDEE` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links | `URL` |
| Nodes of type [`binc.file`](file.md) directly in it | Small files | `ATTACH` |
| Nodes of type [`binc.reminder`](reminder.md) directly in it | When to tell somebody | `VALARM` |
| Nodes of type `binc.task` in it, at any depth | Smaller tasks | `RELATED-TO` |

| `status` | |
|---|---|
| Missing, or `needs-action` | Open |
| `in-process` | Open, and somebody has started |
| `completed` | Done |
| `cancelled` | Not needed any more |
| Anything else | From another program, or a later version. It is shown as it is. |

- **All fields are optional.** A completed task may have no time, for example because it came from a program that doesn't store one.
- **Tasks don't depend on each other.** One that is completed can have open ones in it. A program can have stricter rules for its own edits, but has to show what others have made.
- **A task is a part of the nearest one above it,** also if there are nodes of other types between them, such as a group without a type. A program that doesn't show the group shows its tasks as if they were directly in the larger one.
- **A value of another type is unknown,** such as a text in `due`. It is as if it was missing, but stays in the document.

Tasks were in the first version of JSCalendar, [RFC 8984](https://www.rfc-editor.org/rfc/rfc8984.html). The current draft of the next one takes them out for now, and leaves them to later work. So the basis here is `VTODO` of
iCalendar.

## Examples

[`tasks.binc`](examples/tasks.binc) and [what is in it](examples/tasks.json). It has every status, all kinds of planned times, and what is easy to get wrong:

- "Order a cake" is completed, at an unknown time, and has an open task in it.
- "Get the key" is a part of "Book a room", although it is in the group "Later".
- "Choose the music" is open, so the time from before doesn't count.
- "Tell the neighbours" has a status that is unknown.
- "Decorate" has values that aren't times.
- "Water the flowers" is in something that only another application knows.

```
Spring party  #1
  Book a room  binc.task  [urgent]  [phone]  uid=9b0d7c1a-3d5e-4f0e-8f5b-1c2d3e4f5a01  due=2027-03-01  text=For 40 people.\nWith a kitchen.  com.example.color=red  #2
    Ask for prices  binc.task  status=completed  completed=2027-01-08T09:30:00Z  #3
    Look at rooms  binc.task  status=in-process  #4
      The one at the lake  binc.task  status=needs-action  #5
    Later  #16
      Get the key  binc.task  #17
        Ask who has it  binc.task  #18
  Send invitations  binc.task  start=2027-02-01  due=2027-02-15T18:00:00[Europe/Berlin]  #6
  Buy balloons  binc.task  due=2027-03-19T12:00:00  #7
  Hire a band  binc.task  status=cancelled  #8
  Order a cake  binc.task  status=completed  #9
    Candles  binc.task  #10
  Choose the music  binc.task  completed=2027-01-05T16:00:00Z  #11
  Tell the neighbours  binc.task  status=waiting  com.example.waiting-for=an answer  #12
  Decorate  binc.task  start=true  due=tomorrow  #13
Garden  com.example.note  #14
  Water the flowers  binc.task  #15
```

[`assigned.binc`](examples/assigned.binc) has tasks with people, see [there](person.md#examples).

## Changes

- 2026-12-23: The first version
- 2026-12-24: Links
- 2027-01-01: Files and reminders
