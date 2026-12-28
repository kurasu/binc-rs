# SP16: Times

Status: **accepted** by the spec owner on 2026-12-23, as proposed. Part of the [draft of v1.1](binc-v1.1.md). Format change: one new operation.
Implemented in binc-rs.

## Problem

An attribute can be a number, but nothing says that it is a time. A generic tool shows `1799690400000`, and can't sort, show or edit it as a date. The
[conventions](../conventions.md) for tasks, events and people need times everywhere.

One number isn't enough for all of them, because people mean different things:

| | Example | What it depends on |
|---|---|---|
| A moment | A task was finished | Nothing. It is the same everywhere. |
| A time on the clock | A meeting at 18:00 in Berlin | The rules of the time zone, which countries change, sometimes a few weeks ahead |
| A day | Due on 20 March | Where somebody is. It has no hour. |

## Proposal

### Set Time (85)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | kind |
| 8 | int 64 | value |
| 1+ | string | time zone, or empty |

As with all others, an attribute has one value, and setting another replaces it. So the kind, the number and the zone can't come from two different edits.

| Kind | Meaning | Value |
|---|---|---|
| 1 | Moment | Milliseconds since 1970-01-01 00:00 UTC |
| 2 | Time on the clock | Milliseconds since 1970-01-01 00:00 **on that clock** |
| 3 | Day | Days since 1970-01-01 |
| 4 | Day in every year, such as a birthday | The same day in 2000, as in kind 3. That was a leap year, so 29 February exists. |
| 5 | Length | Milliseconds |
| 6 | Length in days | Days |

- **The time zone** is a name from the [IANA database](https://www.iana.org/time-zones), such as `Europe/Berlin`. Only kind 2 can have one. Without it, the time is the same on every clock,
  such as an alarm at 7:00.
- **Every day has 86,400,000 milliseconds** in kinds 1 and 2, without leap seconds, as in Unix time. The calendar is the Gregorian one, also before it was introduced.
- **Lengths can be negative,** such as for a reminder before something.

### What is valid

- Kinds 1 to 3 are in the years 1 to 9999, and kind 4 in 2000. Every language can show those, and nothing overflows.
- Kinds 1 and 3 to 6 have no time zone.
- A name that a program doesn't know is valid, because the database grows. The program shows the time with the name.
- **An unknown kind is valid,** with any value and zone. Programs keep and show it as numbers. So kinds can be added later, as with the formats of images. The zone is always there, even if it is empty,
  so that such a value can be copied completely.

### Finding the moment of a time on the clock

Only applications do that, for reminders, or to show a meeting to somebody elsewhere. The format needs no database of time zones.

When clocks change, a time can happen twice, or not at all. All programs have to choose the same one, and this is what iCalendar says:

- **Twice:** the first.
- **Not at all:** as if the clock had not been changed yet. 02:30 in Berlin on 2027-03-28 becomes 03:30.

A length in milliseconds is the time that really passes. A length in days ends at the same time on the clock. A party from 23:00 on 2027-03-27 in Berlin that takes 5 hours ends at 05:00, not at 04:00.

## Why like this

- **A time on the clock isn't stored in UTC.** The number is what the clock shows, counted as if it were UTC. With the real UTC time, a meeting at 18:00 would move to 17:00 or 19:00 when a country changes its
  rules after the meeting was planned. It is still only a number: comparing, sorting and adding work within one zone, and each language can turn it into a date.
- **The zone is a name,** because there are no official numbers for them, and an offset such as +1 says nothing about the summer. It is next to the number, because two attributes could be changed by two people at
  the same time.
- **Milliseconds,** as in transactions, comments and lists. Series of measurements are arrays (SP10), with a unit that the application chooses.
- **One operation and not one for each kind,** because an attribute such as `due` can be a day or a time, and new kinds don't make a document read-only for older programs. A new operation does.
- **8 bytes,** as with other numbers, and not a varint. The number of a time today would take 9.

### Alternatives

- **An int 64 with a convention for the name.** No new operation, but no generic tool could recognise it, and the zone would be a second attribute.
- **Text as in ISO 8601.** It was in the first draft of the conventions. It has many forms for the same time, has to be parsed, and nothing guarantees that it is one.
- **A moment and a zone,** as many libraries have it. It is the problem with UTC from above.
- **Zones with ids, defined once per document,** as with the names of types. It would save about 13 bytes for each time with a zone, but needs another operation, more state and more aliases.
- **Microseconds or nanoseconds.** The first would fit as well. The second only reaches from 1677 to 2262 in 64 bits.

## Text

Files only have numbers. For people, and in the JSON of the command line, there is one text for each value, from ISO 8601 and [RFC 9557](https://www.rfc-editor.org/rfc/rfc9557.html):

| Kind | Text |
|---|---|
| 1 | `2027-01-11T17:00:00Z` |
| 2 | `2027-01-11T18:00:00[Europe/Berlin]`, or without the brackets |
| 3 | `2027-03-20` |
| 4 | `--05-01` |
| 5 | `PT1H30M` |
| 6 | `P2D` |

When it is read, seconds can be left out, there can be a space instead of the `T`, and a moment can have another offset, such as `+01:00`. What is smaller than a millisecond is left
out. An unknown kind is `kind 7: 123[zone]`.

`binc set plan.binc#12 due:time=2027-03-20` sets one. Only an explicit type or an attribute that already is a time does that, so an ordinary text never becomes a time by accident.

## Examples

All set attribute 0 of the root.

| Bytes | Value |
|---|---|
| `aa 0c 00 00 01 00 00 01 a3 05 b1 42 80 00` | The moment 2027-01-11 17:00 UTC, 1799686800000 |
| `aa 19 00 00 02 00 00 01 a3 05 e8 31 00 0d 45 75 72 6f 70 65 2f 42 65 72 6c 69 6e` | 18:00 on that day in Berlin, 1799690400000 |
| `aa 0c 00 00 03 00 00 00 00 00 00 51 a1 00` | 2027-03-20, day 20897 |
| `aa 0c 00 00 04 00 00 00 00 00 00 2b 46 00` | 1 May, 11078 |
| `aa 0c 00 00 05 00 00 00 00 00 52 65 c0 00` | 1 hour 30 minutes, 5400000 |
| `aa 0c 00 00 06 00 00 00 00 00 00 00 02 00` | 2 days |

A small Python script made them, and also checked the times in Berlin above. An older `binc` opened a file with the second one, skipped it, and said that there is an operation that it doesn't know.

The [conformance suite](../../conformance/README.md) has more in the group `times`, also what is not valid. binc-rs and the Python reader agree on all of them.

## Compatibility

- v1 readers skip the operation, as they do with numbers.
- Programs built with binc-rs from before open such documents read-only, since they don't know what the operation changes.
- No file has to be converted. The times in transactions, snapshots and comments stay as they are.

## In binc-rs

`binc::time::Time` has the kinds, what is valid, and the text. The command line, the terminal and the explorer show it, and it can be typed in the first two. The command line and the terminal use the type `time`, also in JSON.
Nothing finds the moment of a time on the clock yet. That needs a library with the time zones, which only applications have.

## Decided

All as suggested, by the spec owner on 2026-12-23.

| # | Question | Decision |
|---|---|---|
| 1 | Is a planned time the number that the clock shows, with the name of the zone? | Yes. UTC with a zone goes wrong when rules change. |
| 2 | Milliseconds? | Yes, as everywhere in binc |
| 3 | Days as a kind of their own? | Yes. Midnight is a different day elsewhere. |
| 4 | Days without a year? | Yes, for birthdays, which address books often have without one |
| 5 | Lengths in the same operation? | Yes. They are numbers with the same need, and have the same layout. |
| 6 | Only the years 1 to 9999? | Yes. Programs for older history would need another kind. |
