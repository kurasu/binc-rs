# Ideas for more conventions

Status: **a contemplation** of 2026-12-27, which the spec owner asked for. **Nothing here is decided or built,** and no existing convention was changed. The [questions](#questions-for-the-spec-owner) are at the end.

Which other data could several applications share, beyond [tasks, events, people, bookmarks and folders](conventions.md)?

## Summary

- **Small parts matter more than new kinds of documents.** What is missing most belongs *in* a task, an event or a person: a place, a file, a reminder, an organization. All of that works with v1.1 as it is.
- **Two things in the format hold back most of the rest:** texts (SP19, for v1.2), and exact numbers with a unit, such as 12.50 EUR, which nobody has proposed yet.
- **Many ideas need no type.** A project is a task with tasks in it, a shopping list is a list of tasks, and a trip is a folder.

| | Candidate | Verdict | Reason |
|---|---|---|---|
| 1 | [Place](#1-place) | **Now** | Events, people and organizations all have one. It changes how `location` is stored, which gets harder with every program that reads events. |
| 2 | [File](#2-file) | **Now,** for small ones | The ticket, the invoice, the form. Large ones follow with v1.2. |
| 3 | [Reminder](#3-reminder) | **Now** | The first thing that a second calendar misses, and the times for it exist |
| 4 | [Organization](#4-organization) | **Now** | Without it, an import of an address book makes people of companies |
| 5 | [What something is about](#5-what-something-is-about) | **Now,** as a field | One name for a reference that many later types need |
| 6 | [Notes and text documents](#6-notes-and-text-documents) | Later, first with v1.2 | The most shared of all, but its form depends on SP19 |
| 7 | [Amounts](#7-amounts-of-money-and-other-units) | Later, a question for the format | Money, recipes and measurements wait for it |
| 8 | [Time spent](#8-time-spent) | Later, when a program needs it | Possible today, and fits tasks and people well |
| 9 | [Expenses](#9-expenses) | Later, after amounts | Joins people, events and files |
| 10 | [Recipes](#10-recipes) | Later, after texts and amounts | A good standard, and many programs |
| 11 | [Groups of people](#11-groups-of-people) | Later | Tags are enough until a team is assigned to something |
| 12 | [Labels](#12-labels) | Later | A color and a meaning for a tag, for many documents |
| 13 | [Boards and diagrams](#13-boards-diagrams-and-presentations) | Later | Everything else can be put on one, but no program needs it yet |
| 14 | [Media and playlists](#14-media-and-playlists) | Later, after references to large media | The list is easy, but what it lists isn't in the document |
| 15 | [Measurements](#15-measurements) | Later, after amounts | One general type may not be enough |
| 16 | [Highlights](#16-highlights) | Later | Small, with a good standard, but no program needs it yet |
| | [Mail, chat, forms, settings, projects and others](#not-at-all) | **Not at all** | Private to one program, unsafe here, or covered already |

## How they were judged

A convention can only grow, and stays for ever. So each candidate had to pass these:

1. **Would two programs really work on the same data?** If one only imports it from the other, an exchange format is better.
2. **Does it meet the existing types,** by a reference or by being in them?
3. **Is there a standard that people have data in?** Then the fields are known, and there is something to share from the first day.
4. **Does it work with v1.1?** What needs SP19 has to wait for it.
5. **Is it the same for everybody who uses the document?** What was read, liked or dismissed isn't.

## Worth a convention now

None of these needs anything new in the format. The sketches only show the idea.

### 1. Place

Somewhere: a room, a restaurant, an office. Shared by calendars, maps, address books and planners for trips.

```
Community hall  binc.place  address=5 Example Street\nExampletown  position=geo:52.5200,13.4050
  binc.contact  kind=phone  value=+1 555 0101
  Plan of the rooms  binc.bookmark  url=https://example.com/hall
Party  binc.event  start=2027-03-20T19:00:00[Europe/Berlin]  location=→ Community hall
```

- **Standards:** iCalendar began with a text, and got a [component for places](https://www.rfc-editor.org/rfc/rfc9073.html) much later. [JSCalendar](https://www.rfc-editor.org/rfc/rfc8984.html#section-4.2.5) and [JSContact](https://www.rfc-editor.org/rfc/rfc9553.html) write coordinates as one `geo:` address.
- **So `position` is one text,** as in [RFC 5870](https://www.rfc-editor.org/rfc/rfc5870.html), latitude first. With two numbers, two people who move the pin at once could end up at a place that neither of them chose ([rule 5](conventions.md#5-one-attribute-for-what-belongs-together)).
- **An address is not a type of its own.** It stays one text with several lines, as in `binc.contact`. JSContact splits it into parts, and still has a field for the whole text. A `country` can be added when somebody needs it.
- **How an event points to a place is the real question.** With two fields, `location` and `place`, an older program changes one, and they contradict each other. Better: **`location` is a text, or a reference whose name is that text.**
  Existing programs take the reference for an unknown value and show no location. That is acceptable while there are few of them.
- Nothing is loaded only because a place is shown, not even a map.

### 2. File

Something small attached to a task, an event or a person. Shared by all programs that show those.

```
Concert  binc.event  start=2027-02-20
  ticket.pdf  binc.file  data=(48 kB)  media-type=application/pdf
```

- **Standards:** iCalendar allows the file itself or an address, and [prefers the address](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.1.3). Here, an address on the web is a `binc.bookmark`, as today.
- **Only small files,** since everybody who opens a document gets all of it. **Removing one doesn't make the document smaller** until it is compacted, because the history keeps it. A program should ask above some size, such as 1 MB.
- **`data` is binary data or an image,** so that generic tools can show pictures.
- **Large files** need the reference with a hash that is planned for [v1.2](spec-proposals/binc-v1.2.md#to-be-worked-out). It can be added as another field, if the first version already says: without `data`, a program shows the name, and that the contents aren't here.
- Programs never open one by themselves, and don't trust `media-type`.

### 3. Reminder

When somebody wants to be told about an event or a task. Shared by the calendars and lists of tasks on all devices of a person.

```
Planning  binc.event  start=2027-01-11T18:00:00[Europe/Berlin]  repeat=FREQ=WEEKLY
  binc.reminder  at=-PT15M
```

- **Standards:** `VALARM` in iCalendar, and [alerts in JSCalendar](https://www.rfc-editor.org/rfc/rfc8984.html#section-4.5): some time before the start or the end, or at a fixed moment.
- **`at` is one value:** a length before or after the `start` of an event or the `due` of a task, which SP16 allows, or a planned time. A length counts each time that an event repeats.
- **The hard part is for whom.** A document is shared, and a program can't know [which person somebody is](conventions/person.md). So a reminder in an event is for everybody who uses the document, and each program lets people turn those off. One's own reminders are
  in one's own document, and [refer](#5-what-something-is-about) to the event.
- **That it was dismissed isn't stored in the shared document,** or one person would silence all others.

### 4. Organization

A company, a school, a club. Shared by address books, and by everything that plans with others or writes to them.

```
Example Events  binc.organization  logo=PNG, 900 bytes
  binc.contact  kind=email  value=office@example.com
Walter Sobchak  binc.person  organization=→ Example Events
```

- **Standards:** vCard and JSContact have one card for both, with a `kind`. Here the type of a node says what it is, so it is a type.
- **Why now:** an import of a real address book finds companies, and has to make a `binc.person` of each. Nobody can tell them apart later.
- `binc.contact` and links work in it as they are, which shows what small parts are worth.
- **`organization` of a person** becomes a text or a reference, as `location` above. People aren't put into the organization, since they already have a place in the tree.

### 5. What something is about

Not a type, but one more field for all types ([rule 7](conventions.md#7-fields-that-several-types-have)): **`about`, a reference to the thing that a node belongs to, if it can't be in it.**

```
Mine, a document of my own
  binc.reminder  at=-PT2H  about=→ Party (Team#12)
```

- My reminder is about an event of the team. So are the hours for a task, a note about a person, an expense for a trip. SP17 describes the pattern, but without a common name, every type invents another one, and no program can ask "what do I have about this task?".
- **It is also the answer for what is personal:** read, favourite, my remarks. That doesn't belong in a shared document, and has a place now where several programs of one person find it.
- If a node has the field, that counts, and not where it is. schema.org has a property with [the same name and meaning](https://schema.org/about).

## Later

### 6. Notes and text documents

**Notes are the most shared of all.** A note is a name, a text, and whatever is put into it: tasks, bookmarks, files. [`binc-todo`](conventions.md#in-binc-todo) has such notes, with a type of its own.

- **Why not now:** people expect headings, lists and links, which are paragraphs as nodes in [SP19](spec-proposals/sp19-texts.md). If a `binc.note` starts with a plain `text` and gets paragraphs later, older programs show it empty. By
  [rule 4](conventions.md#4-a-convention-only-grows), that needs another type, and there are two kinds of notes for ever.
- **So it should be the first convention on top of v1.2,** with the types of paragraphs and the names of formats, which SP19 leaves open. A note and a text document are then the same type.
- **Until then,** a remark fits in `text`, and a discussion in comments.
- A diary is a note with a day, as [`VJOURNAL`](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.6.3) in iCalendar.

**Spreadsheets** ([text-and-tables.md](text-and-tables.md)) come after that. A second program can only use one if it calculates in the same way, so most of that convention is the formulas. A simple table in a text comes first.

### 7. Amounts of money, and other units

12.50 EUR, 200 g, 21.5 °C. Not a type, but a value.

- **What is missing:** a floating-point number can't hold 0.10 exactly. A whole number of cents needs the currency in a second attribute, and if two people edit at once, 100 JPY can become 100 EUR.
- **As text,** `12.50 EUR` works today and is exact, but generic tools can't sort or add it.
- **As a type of attribute,** like times in SP16: a whole number, the digits behind the point, and a unit. **Suggested, as a proposal for v1.2.** It is the same choice as for [times](conventions.md#decisions), and four candidates here need it.

### 8. Time spent

Somebody worked on something, from a moment on. Shared by timers, lists of tasks, calendars that show the past, and programs for invoices. It isn't an event, which is planned.

As a node: `binc.time-spent` with `start` (a moment), `duration`, `person` and `text`, in a task or with `about`. Nothing is missing for it. I know of no standard that people have data in, so it is better to wait for the first program and learn from it.

### 9. Expenses

Somebody paid something for others. Shared by programs that split costs, planners for trips, and budgets. It joins much of what exists: who paid, for whom, for what (`about`), and the receipt (a file). It waits for amounts, and is the best test for them.

**Bookkeeping** is something else: accounts, two sides for each entry, and rules by law. Those programs exchange files, and don't share a document.

### 10. Recipes

Shared by collections of recipes, shopping lists and plans for meals. Many web pages have them in the form of [schema.org](https://schema.org/Recipe), so an import is easy. An ingredient there is a text, or has a value and a unit, so programs have to expect both.

As nodes: `binc.recipe`, a `binc.ingredient` for each, and the steps as paragraphs. So it waits for texts and amounts.

### 11. Groups of people

For sorting an address book, tags are enough. For a team that is assigned or invited, there would be a `binc.group`, with a node for each member that refers to the person, because somebody can be in several. JSContact has `members` for this. Then every program that shows
an `assignee` has to expect a group.

### 12. Labels

A tag is only a name in one document. A `binc.label` node with that name could add a color and a meaning, and documents that have it as a source would offer the same ones. Nothing is missing for it, and no program has asked.

**The color itself** may come first: notes in `binc-todo` have one, and calendars want one. With a second program, it should be a field for all types.

### 13. Boards, diagrams and presentations

[JSON Canvas](https://jsoncanvas.org/spec/1.0/) shows how little a board needs: boxes with a position and a size, lines between them, and groups. In binc, a box could refer to a task or a person and show what that is now. It would be one list, whose order says what covers
what, and lines with two references. Its texts should be those of SP19, so it comes after them.

**Presentations** are boards with pages that have to look alike everywhere, with fonts and layouts. That is the work of an office suite. Not before texts and boards.

### 14. Media and playlists

A playlist is an ordered list with title, artist, length and address, as in [XSPF](https://www.xspf.org/spec). But the files are elsewhere, and on another computer nothing is found. The planned reference with a hash solves that, so it waits for it. **Photos** also meet
people, places and events, but most of what is known about them is in the files. **Books and films** to remember are bookmarks or tasks.

### 15. Measurements

Weight, temperature, the electricity meter. [Health Connect](https://developer.android.com/health-and-fitness/guides/health-connect/plan/data-types) has a type for each kind of quantity, and tells a moment, a span and a series apart. All programs could show a general
"number with a name", but none would know what it means. A few by hand could be nodes with an amount. Many from a device belong in arrays (SP10), and those are private to a program so far.

### 16. Highlights

What somebody marked on a page, with a remark. The [Web Annotation model](https://www.w3.org/TR/annotation-model/) finds the place again by the quoted words and those around them. It would be a small node in a `binc.bookmark`, when a program for reading wants it.

## Not at all

| Candidate | Why not |
|---|---|
| **Projects** | A task with tasks in it has a day, a status and somebody responsible. A board with columns is a view of `status` or tags. |
| **Shopping lists** | Tasks. They can get an amount later. |
| **Habits** | Tasks that repeat, which is a missing field and not a type |
| **Trips** | A folder with events, places, files and tasks: the best example of why the small parts matter |
| **Mail** | The mail server has the truth, and a [protocol](https://www.rfc-editor.org/rfc/rfc8621.html) for programs to share it. A document of binc is opened whole, which doesn't fit 100,000 messages. A single one can be a small file, or a bookmark with its [`mid:` address](https://www.rfc-editor.org/rfc/rfc2392.html). |
| **Chat** | Comments are the discussion about a thing. A chat without a thing is a service, with rights, notifications and an endless history. |
| **Forms and polls** | Whoever can add an answer can read all others, because rights are for whole documents. To find a day for a meeting, there are `tentative` events and replies. |
| **Projects for music and audio** | Nearly everything is private to one program: devices, their settings, the sound. Moving one to another program is an exchange, for which [DAWproject](https://github.com/bitwig/dawproject) exists. |
| **Settings of applications** | Private by definition, and often different for each computer |
| **Passwords and keys** | **Dangerous here:** the history keeps every old value, and nothing in the file is encrypted |

## Gaps in what exists

Fields and not types, but worth more than most of the list above:

- **Tasks that repeat.** By rule 4, this should come soon: a program that doesn't know it completes the task for good. Less urgent are a priority, how long a task will take, and [which one comes first](https://www.rfc-editor.org/rfc/rfc9253.html).
- **"Which one of these people am I?"** Reminders, time spent, expenses and replies all want to know. Each program has to ask once, until the protocol [can tell](conventions/person.md).

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Which of the first five should be written as conventions? | **All five,** starting with `about` and the place |
| 2 | May a field be **a text, or a reference whose name is that text**, first for `location` and `organization`? | **Yes, and soon.** One field can't contradict itself, but existing programs show nothing there. The other way is a second field next to each. |
| 3 | Is a reminder in a shared document for everybody, and one's own in one's own document? | **Yes.** The other way is a `person` in each reminder, and programs that ask who somebody is. |
| 4 | Small files in the document now, and large ones by reference with v1.2? | **Yes,** and programs ask above 1 MB. The other way is to do both with v1.2. |
| 5 | Does `binc.note` wait for the texts of v1.2? | **Yes,** as the same type as a text document. The other way is a plain note now, and a second type later. |
| 6 | Do exact numbers with a unit get a type of attribute? | **Yes, as a proposal for v1.2,** and money waits for it. The other way is a text such as `12.50 EUR`, today. |
| 7 | When does something get a name with `binc.`? | **When two programs want it, or there is a standard that people have data in.** Until then, whoever needs it uses their own domain. |
| 8 | Do tasks that repeat come before all of this? | **Yes, if `binc-todo` should replace other programs for tasks.** It is more work than any of the five. |

## What this is based on

The conventions, the roadmap and the proposals in this repository. The standards were looked up on 2026-12-27, partly in summaries of long pages, and what is said about vCard and `VALARM` is from memory. **So their details have to be read again before a convention is
written.** Nothing was measured, and no real data was imported.
