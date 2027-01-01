# `binc.place`

Somewhere: a building, a room, a restaurant, a meadow. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | iCalendar, vCard |
|---|---|---|
| Name of the node | What people call it | `NAME`, `FN` |
| `address` | String, with several lines if needed | `ADR` |
| `position` | String: where it is on a map, see [below](#position) | `GEO` |
| `text` | How to get in, where to park | `DESCRIPTION` |
| Nodes of type [`binc.contact`](person.md#binccontact) directly in it | How to reach it | `TEL`, `EMAIL`, `URL` |
| Nodes of type [`binc.bookmark`](bookmark.md#in-other-things) directly in it | Links | |
| `added`, tags | As everywhere | |
| Nodes of type `binc.place` in it, at any depth | Parts of it, such as rooms | |

- **All fields are optional.** A name alone is a place. vCard says the same about its cards for [locations](https://www.rfc-editor.org/rfc/rfc6350.html#section-6.1.4).
- **The address is one text.** It is written as on an envelope there, and no program takes it apart. JSContact has [parts in an order](https://www.rfc-editor.org/rfc/rfc9553.html#section-2.5.1.1), and also the full text for when the parts aren't known, which is most of the time when somebody types one.
- **A room without an address or a position** has those of the nearest place above it that has one. An empty address means that there is none.
- **A place is not an organization.** A company has a phone number wherever it is, and can move. For a restaurant around the corner, either one is fine.

## Position

A [`geo:` address](https://www.rfc-editor.org/rfc/rfc5870.html), as in JSCalendar and JSContact: `geo:52.5200,13.4050`.

- **Latitude first, then longitude,** in degrees, with a point. South and west are negative. A third number is the altitude in meters. It is left out if nobody knows it, and never 0 instead.
- **Each number** has digits, and can have a point with more digits after it: not `1e2`, and not `.5`.
- **After a `;`** there can be more, such as `u=40`: it is right to within 40 meters. A program keeps what it doesn't know. If there is a `crs` other than `wgs84`, the numbers mean something else, and the position is unknown. Upper and lower case are the same.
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
- A change with a `place` and without a `location` is at that place. If both are missing, it is where the event is.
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

## In the crate

`binc-conventions` has `Occurrence::location` for one time of an event, `LOCATION` to read and write both fields, `address` and `position` of a place, and `Position`, which reads a `geo:` text.

## Examples

[`places.binc`](examples/places.binc) and [what is in it](examples/places.json), where a room also has the address and the position that it has from its building. Some things are easy to get wrong:

- "Planning" takes place five times: in the small room, online, on the meadow, in the hall, and in the small room again. The second time has no place, and the fourth has no text.
- "Picnic" has a text that somebody has changed without the reference, so only "Lake" counts.
- The hall had another name when "Concert" was added. Both fields still have that name, so both count.
- "Party" has an empty text, so nobody knows where it is.
- "Reading" is in a place that was removed. Its name is still known.
- "Camp" is north of the north pole, "Crater" is on the moon, and "Station" isn't a `geo:` text. All three have no position.

```
Community hall  binc.place  address=5 Example Street\nExampletown  position=geo:52.5200,13.4050  text=The entrance is in the yard.  added=2026-12-27T10:00:00Z  #1
  binc.contact  kind=phone  value=+1 555 0101  #2
  Prices  binc.bookmark  url=https://example.org/hall  #3
  Small room  binc.place  #4
  Shed  binc.place  position=geo:52.5201,13.4062;u=40  #5
Meadow  binc.place  position=geo:-33.5,-70.25,520  #6
Buoy  binc.place  position=GEO:0,0;CRS=WGS84;x=1  #7
Camp  binc.place  position=geo:95,13  #8
Crater  binc.place  position=geo:1,2;crs=moon-2011  #9
Station  binc.place  position=52.5250, 13.3694  #10
The bench at the lake  binc.place  #11
Planning  binc.event  start=2026-03-02T18:00:00[Europe/Berlin]  location=Small room  place=Small room (#4)  repeat=FREQ=WEEKLY;COUNT=5  #12
  binc.event.change  of=2026-03-09T18:00:00  location=Online  #13
  binc.event.change  of=2026-03-16T18:00:00  location=Meadow  place=Meadow (#6)  #14
  binc.event.change  of=2026-03-23T18:00:00  place=Community hall (#1)  #15
  At last  binc.event.change  of=2026-03-30T18:00:00  #16
Picnic  binc.event  start=2026-07-04  location=Lake  place=Meadow (#6)  #17
Concert  binc.event  start=2026-07-04  location=Old hall  place=Community hall (#1)  #18
Party  binc.event  start=2026-07-04  location=  place=Community hall (#1)  #19
Reading  binc.event  start=2026-07-04  place=Library (#999)  #20
Not a place for others  place  #21
```

## Decisions

By the spec owner on 2027-01-01, all as proposed:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Does an event get `place` next to `location`? | Yes | One field for both, which shows [wrong places](about.md#why-not-one-field) in programs from before |
| 2 | Is `position` a `geo:` text? | Yes, as in the newer standards | An array of two numbers. It would also be one value, but tools show it as a table, and there is no room for how exact it is. |
| 3 | Is the address one text? | Yes | Parts such as the street and the country, which most programs would have to guess |
| 4 | Are places in a place its parts? | Yes, for rooms | A reference to the larger one |

## Changes

- 2026-12-27: The first draft
- 2027-01-01: Accepted, with example files, and how numbers in a position are written
