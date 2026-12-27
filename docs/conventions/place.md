# `binc.place`

Status: **draft** of 2026-12-27, to be decided. No program has it yet.

Somewhere: a building, a room, a restaurant, a meadow. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | iCalendar, vCard |
|---|---|---|
| Name of the node | What people call it | `NAME`, `FN` |
| `address` | String, with several lines if needed | `ADR` |
| `position` | String: where it is on a map, see [below](#position) | `GEO` |
| `text` | How to get in, where to park | `DESCRIPTION` |
| Nodes of type [`binc.contact`](person.md#binccontact) directly in it | How to reach it | `TEL`, `EMAIL`, `URL` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links | |
| Nodes of type `binc.place` in it | Parts of it, such as rooms | |

- **All fields are optional.** A name alone is a place. vCard says the same about its cards for [locations](https://www.rfc-editor.org/rfc/rfc6350.html#section-6.1.4).
- **The address is one text.** It is written as on an envelope there, and no program takes it apart. JSContact has [parts in an order](https://www.rfc-editor.org/rfc/rfc9553.html#section-2.5.1.1), and also the full text for when the parts aren't known, which is most of the time when somebody types one.
- **A room without an address or a position** has those of the place that it is in.
- **A place is not an organization.** A company has a phone number wherever it is, and can move. For a restaurant around the corner, either one is fine.

```
Community hall  binc.place  address=5 Example Street\nExampletown  position=geo:52.5200,13.4050  text=The entrance is in the yard.
  binc.contact  kind=phone  value=+1 555 0101
  Small room  binc.place
Planning  binc.event  start=2027-01-11T18:00:00[Europe/Berlin]  location=Small room  place=→ Small room
```

## Position

A [`geo:` address](https://www.rfc-editor.org/rfc/rfc5870.html), as in JSCalendar and JSContact: `geo:52.5200,13.4050`.

- **Latitude first, then longitude,** in degrees, with a point. South and west are negative. A third number is the altitude in meters. It is left out if nobody knows it, and never 0 instead.
- **After a `;`** there can be more, such as `u=40`: it is right to within 40 meters. A program keeps what it doesn't know. If there is a `crs` other than `wgs84`, the numbers mean something else, and the position is unknown.
- **Outside of 90 and 180 degrees,** or in any other form, it is unknown as well. It stays in the document.
- **Six digits behind the point are enough.** That is about a tenth of a meter.
- **It is one text and not two numbers,** because of [rule 5](../conventions.md#5-one-attribute-for-what-belongs-together): if two people move the pin at the same time, the result would have the latitude of one and the longitude of the other.

In iCalendar, `GEO` has a `;` between the two numbers, in the same order.

## In an event

| New field of [`binc.event`](event.md) and [`binc.event.change`](event.md#binceventchange) | Value |
|---|---|
| `place` | Reference to the place, next to `location`, by the [rule for both](about.md#a-reference-next-to-a-text) |

- `location` stays as it is, and has the name of the place. Programs that don't know `place` show that.
- **In a change, `place` belongs to the `location` in the same node.** A change with a `location` and without a `place` is somewhere else, and not at the place of the event.
- Without a place, everything is as before. A program doesn't have to make one of each text.
- A place in another document is a [source](../spec-proposals/sp17-references.md), such as a list of all rooms.

## Safety

- **Nothing is loaded because a place is shown,** as for [bookmarks](bookmark.md#opening-one-safely). A map comes from a server, which learns who looks at which place. So a program shows one when somebody asks for it, or has turned maps on.
- **A position says where somebody lives,** also in an old version of the document. A program doesn't add one by itself to an address that somebody has typed.

## Not in it

| | Why |
|---|---|
| Parts of the address, country | See above. Can be added when a program needs them, such as for sending parcels. |
| Opening hours | They change, and belong to the page of the place |
| What kind of place it is | Tags. Standards have [long lists](https://www.rfc-editor.org/rfc/rfc4589.html) of kinds. |
| Its time zone | The event has one. JSCalendar has it for flights, where the end is in another one, and that is on the [list for events](event.md#not-now). |
| Several places for one event | JSCalendar has them, for example for a journey. Not now. |
| Video calls | A bookmark in the event, as today. Which of its links is for joining isn't said anywhere yet. |

## What it needs

Nothing in the format. In programs: `binc-conventions` would find the place of an event with the rule above, and the calendar and the explorer would offer places to choose from.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Does an event get `place` next to `location`? | **Yes.** One field for both shows [wrong places](about.md#why-not-one-field) in programs from before. |
| 2 | Is `position` a `geo:` text? | **Yes,** as in the newer standards. An array of two numbers would also be one value, but tools show it as a table, and there is no room for how exact it is. |
| 3 | Is the address one text? | **Yes** |
| 4 | Are places in a place its parts? | **Yes,** for rooms |

## Changes

- 2026-12-27: The first draft
