# Ideas for more conventions

Status: **a contemplation** of 2026-12-27, which the spec owner asked for. **Nothing here is decided or built,** except for [`about`](conventions/about.md), which was accepted on the same day. For the first seven, there are drafts. The [questions](#questions-for-the-spec-owner) are at the end.

Which other data could several applications share, beyond [tasks, events, people, bookmarks and folders](conventions.md)?

**What comes first,** by the spec owner on 2026-12-27: data that people accumulate, have on all their devices, and want to remember and organize for later, such as recipes, bookmarks and contacts. And numbers, such as an array from NumPy, that another program can plot.

## Summary

- **Seven drafts work with v1.1 as it is.** They complete contacts, add recipes and data, and have the small parts that everything needs: a place, a file, a reminder.
- **An amount needs the format.** 12.50 EUR as an exact value is a [proposal for v1.2](spec-proposals/sp21-amounts.md). Recipes and arrays don't wait for it.
- **Notes are the largest gap** for collecting, and the reason to finish the texts of v1.2.
- **Many ideas need no type.** A project is a task with tasks in it, a shopping list is a list of tasks, and a trip is a folder.

| | Candidate | Verdict | Reason |
|---|---|---|---|
| 1 | [Organization](conventions/organization.md) | **Now,** draft | Without it, an import of an address book makes people of companies |
| 2 | [Place](conventions/place.md) | **Now,** draft | Something to remember by itself, and events have one |
| 3 | [Recipe](conventions/recipe.md) | **Now,** draft | Collected for years, a good standard, and many programs |
| 4 | [Array with a meaning](conventions/array.md) | **Now,** draft | The format has the numbers. Units and axes are all that is missing to plot them elsewhere. |
| 5 | [File](conventions/file.md) | **Now,** draft, for small ones | Invoices, warranties, tickets. Large ones follow with v1.2. |
| 6 | [`about`, and a reference next to a text](conventions/about.md) | **Accepted,** two rules | 1, 2, 5 and 7 use them |
| 7 | [Reminder](conventions/reminder.md) | **Now,** draft | The first thing that a second calendar misses |
| 8 | [Notes and text documents](#8-notes-and-text-documents) | First with v1.2 | The most shared of all, but its form depends on SP19 |
| 9 | [Books, films and music](#9-books-films-and-music) | Next | What people collect most after the above. Not looked into yet. |
| 10 | [Highlights](#10-highlights) | Later | What to remember of a page or a book, with a good standard |
| 11 | [Mail and chat, as a store](#11-mail-and-chat-as-a-store) | Later | Kept and searched for years, so it fits. A large mailbox has to be split, and that has to be worked out first. |
| 12 | [Expenses](#12-expenses) | Later, after amounts | Joins people, events and files |
| 13 | [Time spent](#13-time-spent) | Later, when a program needs it | Possible today, and fits tasks and people well |
| 14 | [Groups of people](#14-groups-of-people) | Later | Tags are enough until a team is assigned to something |
| 15 | [Labels](#15-labels) | Later | A color and a meaning for a tag, for many documents |
| 16 | [Photos and other media](#16-photos-and-other-media) | Later, after references to large media | What they list isn't in the document |
| 17 | [Boards and diagrams](#17-boards-diagrams-and-presentations) | Later | Everything else can be put on one, but no program needs it yet |
| 18 | [Single measurements](#18-single-measurements) | Later, after amounts | Many at once are an array already |
| | [Forms, settings, projects, passwords and others](#not-at-all) | **Not at all** | Private to one program, unsafe here, or covered already |

## How they were judged

A convention can only grow, and stays for ever. So each candidate had to pass these:

1. **Would two programs really work on the same data?** If one only imports it from the other, an exchange format is better.
2. **Does it meet the existing types,** by a reference or by being in them?
3. **Is there a standard that people have data in?** Then the fields are known, and there is something to share from the first day.
4. **Does it work with v1.1?** What needs SP19 has to wait for it.
5. **Is it the same for everybody who uses the document?** What was read, liked or dismissed isn't.

## What collections have in common

Bookmarks, contacts, recipes, places and files are used in the same way: added one by one over years, or thousands at once by an import, and looked for later. What they need is mostly there:

| | |
|---|---|
| **When it was added** | `added`, so far only for bookmarks, as an exception. The [reasons](conventions/bookmark.md#decisions) for it are the same for all of them: the newest first is how people look for things, an import brings dates that our history doesn't have, and compaction removes the history. Can the history tell instead? [Only sometimes.](#when-something-was-added) |
| **Where it is from** | A bookmark in it. Works today. |
| **Imported again,** without having everything twice | `uid`. Works today. |
| **Order** | Folders and tags. Works today. |
| **A small picture** | `icon`, `photo` and `logo`. They are most of the size: 100,000 bookmarks have [15 MB without icons and 126 MB with them](conventions/bookmark.md#what-was-tried). |
| **What only I think of it** | In a document of one's own. If the collection is shared, [`about`](conventions/about.md) refers to it. |

### When something was added

The spec owner asked whether `added` can be inferred from the time of the operation. **Sometimes,** and so it should be, but not only. Tried on 2026-12-27:

| | What the history knows |
|---|---|
| Added with the command line | The time |
| Added by `binc-todo` or another application that uses `transact` | **Nothing.** The library writes no time unless it is given one. |
| Imported, or copied to another document | The time of the import, for everything |
| After old history was removed | One time for everything that is older: that of the last change that was removed. With `--keep-history 1y`, that is every recipe that is older than a year. |

The first gap can be closed in the library. An import has to store the original time in any case. The last one hurts collections most, since they are the data that is kept for longer than its history.

**Suggested:**

- `added` is a field for what people collect: bookmarks, people, places, recipes, files. It takes 16 bytes. A program that adds one writes it.
- **If it is missing, a program may use the time in the history,** and shows nothing if there is none, or if that is the beginning after old history was removed.
- Everything else, such as tasks and events, stays with the history alone, as in [rule 7](conventions.md#7-fields-that-several-types-have).

The other way is that removing history keeps the time at which each node was added. Then the field would only be for imports. That would change [SP11](spec-proposals/sp11-compaction.md), and was not worked out.

## Not drafted yet

### 8. Notes and text documents

A note is a name, a text, and whatever is put into it: tasks, bookmarks, files. [`binc-todo`](conventions.md#in-binc-todo) has such notes, with a type of its own.

- **Why it waits:** people expect headings, lists and links, which are paragraphs as nodes in [SP19](spec-proposals/sp19-texts.md). If a `binc.note` starts with a plain `text` and gets paragraphs later, older programs show it empty. By
  [rule 4](conventions.md#4-a-convention-only-grows), that needs another type, and there are two kinds of notes for ever.
- **So it should be the first convention on top of v1.2,** with the types of paragraphs and the names of formats, which SP19 leaves open. A note and a text document are then the same type. binc-rs has SP19 already, so it can be tried now.
- **Until then,** a remark fits in `text`, and a discussion in comments.
- A diary is a note with a day, as [`VJOURNAL`](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.6.3) in iCalendar.

**Spreadsheets** ([text-and-tables.md](text-and-tables.md)) come after that. A second program can only use one if it calculates in the same way, so most of that convention is the formulas. A simple table in a text comes first.

### 9. Books, films and music

What somebody has, wants to read, or has seen: a title, who made it, the year, a picture of the cover, a number such as the ISBN, and `added`. A bookmark has the title and a link, but a program can't sort bookmarks by author.

To find out is whether one type is enough for all, and which exports people have. The work itself isn't in the document, so nothing is missing in the format. **Playlists** belong here too: a list in order, with the fields of [XSPF](https://www.xspf.org/spec).

### 10. Highlights

What somebody marked on a page or in a book, with a remark. The [Web Annotation model](https://www.w3.org/TR/annotation-model/) finds the place again by the quoted words and those around them. It would be a small node in a `binc.bookmark`, or in a book.

### 11. Mail and chat, as a store

Not the service, but what is left of it: an archive or an inbox that is on all devices, can be searched without a connection, and stays readable when the provider is gone. The spec owner suggested this on 2026-12-27, and it fits what comes first here.

- **It fits because** a message never changes, it only gets added, and a mailbox has one owner. So `read` can be stored in it, unlike in a document that is shared. It also joins people, files, and tasks with `about`.
- **Mail and chat could be one type:** `binc.message` with `sent` (a moment), a text, files in it, and a node for each address with its role and a reference to the person. The name is the subject. An answer refers to the message before.
- **Standards:** [JMAP](https://www.rfc-editor.org/rfc/rfc8621.html) has the fields for mail, and `uid` would be the Message-ID. For chat, each service has its own export.
- **The original of a mail** should be kept as a file next to it, since signatures and unusual mails need every byte. That at least doubles the size. HTML in mails is shown without loading anything, or the sender learns when it was read.

**The size is what has to be worked out,** since a document is opened as a whole. Measured on 2026-12-27, with random texts of about 300 words, two addresses each, and no attachments:

| Messages | File | Open and read one | Memory |
|---|---|---|---|
| 2,000 | 4.3 MB | 0.01 s | 38 MB |
| 100,000 | 218 MB | 0.5 s | 1.4 GB |

So a year or a month for each document works well, and one for everything is too much for a phone. Then somebody has to say how a program finds the right document, how it searches in all of them, and where an answer to a message of last year goes. That is the same question for every large collection, so it is worth its
own page. Removed messages also stay in the history until it is compacted.

A single mail that belongs to something is possible today: a small `.eml` [file](conventions/file.md), or a bookmark with its [`mid:` address](https://www.rfc-editor.org/rfc/rfc2392.html).

### 12. Expenses

Somebody paid something for others. Shared by programs that split costs, planners for trips, and budgets. It joins much of what exists: who paid, for whom, for what (`about`), and the receipt (a file). It is the best test for [amounts](spec-proposals/sp21-amounts.md), and waits for them.

**Bookkeeping** is something else: accounts, two sides for each entry, and rules by law. Those programs exchange files, and don't share a document.

### 13. Time spent

Somebody worked on something, from a moment on. Shared by timers, lists of tasks, and programs for invoices. It isn't an event, which is planned. As a node: a moment as `start`, `duration`, `person` and `text`, in a task or with `about`. I know of no standard that people have data in, so it is better to
learn from the first program.

### 14. Groups of people

For sorting an address book, tags are enough. For a team that is assigned or invited, there would be a `binc.group`, with a node for each member that refers to the person, because somebody can be in several. vCard has `MEMBER` for this. Then every program that shows an `assignee` has to expect a group.

### 15. Labels

A tag is only a name in one document. A `binc.label` node with that name could add a color and a meaning, and documents that have it as a source would offer the same ones. **The color itself** may come first: notes in `binc-todo` have one, and calendars want one.

### 16. Photos and other media

The files are large and elsewhere, so this waits for the planned reference with a hash. Photos also meet people, places and events, but most of what is known about them is in the files.

### 17. Boards, diagrams and presentations

[JSON Canvas](https://jsoncanvas.org/spec/1.0/) shows how little a board needs: boxes with a position and a size, lines between them, and groups. In binc, a box could refer to a task or a person and show what that is now. Its texts should be those of SP19.

**Presentations** are boards with pages that have to look alike everywhere, with fonts and layouts. That is the work of an office suite. Not before texts and boards.

### 18. Single measurements

Weight, or the electricity meter, typed in by hand once a week: a node with a moment and an amount. From a device, it is an [array](conventions/array.md). [Health Connect](https://developer.android.com/health-and-fitness/guides/health-connect/plan/data-types) has a type for each kind of quantity, since a program
that only knows "a number with a name" can show it, but doesn't know what it means.

## Not at all

| Candidate | Why not |
|---|---|
| **Projects** | A task with tasks in it has a day, a status and somebody responsible. A board with columns is a view of `status` or tags. |
| **Shopping lists** | Tasks, which a program can make from the ingredients of a recipe |
| **Habits** | Tasks that repeat, which is a missing field and not a type |
| **Trips** | A folder with events, places, files and tasks: the best example of why the small parts matter |
| **Mail and chat as a service** | Sending, delivering, notifying and an account are the work of a server. What is kept of it is [another matter](#11-mail-and-chat-as-a-store). |
| **Forms and polls** | Whoever can add an answer can read all others, because rights are for whole documents. To find a day for a meeting, there are `tentative` events and replies. |
| **Projects for music and audio** | Nearly everything is private to one program: devices, their settings, the sound. Moving one to another program is an exchange, for which [DAWproject](https://github.com/bitwig/dawproject) exists. |
| **Settings of applications** | Private by definition, and often different for each computer |
| **Passwords and keys** | Only for security. Otherwise they would fit very well: collected for years, and needed on all devices. But the history keeps every old value, everybody with the document can read it, and nothing in the file is encrypted. The spec owner agreed on 2026-12-27. |

## Gaps in what exists

Fields and not types:

- **Contacts,** which come first now: a job title, a nickname, other days than the birthday, relations between people, and a name to sort by. vCard has all of them, so an import loses them today.
- **Tasks that repeat.** By rule 4, this should come soon: a program that doesn't know it completes the task for good. Less urgent are a priority, how long a task will take, and [which one comes first](https://www.rfc-editor.org/rfc/rfc9253.html).
- **"Which one of these people am I?"** Time spent, expenses and replies want to know. Each program has to ask once, until the protocol [can tell](conventions/person.md).

## Questions for the spec owner

Each draft has its own. These are about the whole:

| # | Question | Recommendation |
|---|---|---|
| 1 | Which drafts are accepted, and in which order? | `about` is. Next **organization, place and recipe,** then array, file and reminder. |
| 2 | Is [`added`](#when-something-was-added) stored for what people collect, and taken from the history where it is missing? | **Yes** |
| 3 | Are the missing fields for contacts the next draft? | **Yes,** together with a try to import a real address book |
| 4 | Does `binc.note` wait for the texts of v1.2? | **Yes,** as the same type as a text document. The other way is a plain note now, and a second type later. |
| 5 | Should it be worked out how a large collection is split into documents? | **Yes,** before messages get a type. Photos and long series of measurements need it as well. |
| 6 | [Set Amount, or a unit for any attribute](spec-proposals/sp21-amounts.md#another-way-a-unit-for-any-attribute)? | **The unit,** and an exact decimal number when a program for money needs it. To be decided before the array, which has a field for its unit so far. |
| 7 | When does something get a name with `binc.`? | **When two programs want it, or there is a standard that people have data in.** Until then, whoever needs it uses their own domain. |

## What this is based on

The conventions, the roadmap and the proposals in this repository. For organization, place, file and reminder, the sections of the standards were read. For the rest, some were only read in summaries, and what is said about exports of other programs is from memory. **No real data was imported.** What was
tried is in the drafts.

The first version of this page, on the same day, had recipes and measurements later, and suggested one field that is a text or a reference. That one turned out to [show wrong places](conventions/about.md#why-not-one-field).
