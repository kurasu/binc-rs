# Conventions for data

Status: **draft** of 2026-12-23. All of it is decided. Built so far: the attribute types
for times, [SP16](spec-proposals/sp16-times.md), and for references, [SP17](spec-proposals/sp17-references.md), and tasks and people in [`binc-todo`](#in-binc-todo). The [decisions](#decisions) are at the end.

## The idea

Applications share data, and not only files. Two calendars work on the same events. A planning application shows the tasks of one program next to
the people of another. For that, they have to agree on how a task, an event and a person are stored.

```
conventions   what a task, an event or a person looks like
protocols     how programs exchange documents
format        nodes, types, attributes, tags, history
```

Conventions only use the format. The format and the protocols never refer to them, so generic tools and servers need no change, and show such data as any other.

A document for planning a party, with all three kinds, as `binc tree` would print it (without the ids of the nodes). The times are numbers in the file:

```
People
  Walter Sobchak  binc.person  uid=a1  birthday=1980-05-01
    binc.contact  kind=email  value=walter@example.com  label=work
Spring party
  Book a room  binc.task  [urgent]  uid=t1  due=2027-03-01  assignee=→ Walter Sobchak
    Ask for prices  binc.task  uid=t2  status=completed  com.example.color=red
  Planning  binc.event  uid=e1  start=2027-01-11T18:00:00[Europe/Berlin]  duration=PT1H30M  repeat=FREQ=WEEKLY;COUNT=8
    Walter Sobchak  binc.participant  person=→ Walter Sobchak  reply=accepted
    binc.event.change  of=2027-01-25T18:00:00  status=cancelled
```

## Rules for all conventions

### 1. The type of a node says what it is

`People` and `Spring party` have no type here, so they are only for order. New ones should be a [`binc.folder`](conventions/folder.md), which says so. An application looks for the types that it knows, anywhere in the tree, and doesn't
depend on what is around them.

A node has one type. Something that is a task and an event at once is two nodes, or a task with a `start`.

### 2. Names tell who defines them

| Name | Belongs to | Example |
|---|---|---|
| Without a dot | The application that `binc.type` names, for its own data. Nobody else knows what it means. | `note` |
| `binc.` | The spec owner, as SP4 has reserved it | `binc.task` |
| A domain in reverse, and a name | Whoever owns the domain | `com.example.recipe` |

- This is for the names of types. **Attributes without a dot are defined by the type of the node:** `due` in a `binc.task` is what `binc.task` says.
- **An application that adds something of its own to such a node uses a full name,** as `com.example.color` above. Otherwise it collides sooner or later. That has happened with
  posts pinned to profiles in the [AT Protocol](https://atproto.com/blog/pinned-posts): several clients had added `pinnedPost` by themselves, and then the owner added a field with
  the same name and another kind of value.
- Long names cost nothing, because a file has each name only once.
- Tools can show only the last part.

### 3. Leave alone what you don't know

An application changes only the attributes it knows. It keeps all others, also nodes in a task whose type it doesn't know, and moves them along. If a value is one it doesn't
know, such as a new `status`, it shows it as it is, and doesn't correct it.

It has to accept what others do. `binc-todo` never has an open item in one that is done, for example. That is a rule of that program and not of the convention, so
another one can leave it that way.

### 4. A convention only grows

- Fields can be added, and are always optional. A program can't rely on one being there.
- What a field means never changes. What would be read wrongly by older programs gets a new type, such as `binc.event2`.
- So there are no version numbers. With several programs editing one document, there is no moment when all of them are new.
- What changes the meaning of the rest has to be there from the start. `repeat` is in the first version for that reason: a program that doesn't know it would show a weekly
  event once.

### 5. One attribute for what belongs together

Two people can edit at the same time, and the last one wins for each attribute. So a time and its time zone are one value. A list, such as the people who take part, is a node for each
entry, so that two people can add one without losing either.

### 6. References

How a task points to a person: with a type of attribute, [SP17](spec-proposals/sp17-references.md). The person can be in the same document, or in another one that is a *source* of it. So the people of a team can
be managed in one document, and used in many others that only read it. Tools can show and follow references without knowing the convention.

- One reference is an attribute, such as `assignee`.
- For several, there is a node for each, which can have more: `binc.participant` below.
- What belongs to a thing, but can't be in it, refers to it with [`about`](conventions/about.md).
- If there is a text for the same thing already, such as the `organization` of a person, the reference is a second field, and [counts only while its name is the same as the text](conventions/about.md#a-reference-next-to-a-text).
- What can be exchanged with other programs has a `uid`, a text that is unique everywhere. New ones are a UUID, and imported ones keep the one from their calendar or address book. It is only for recognising the same thing
  when it is imported again. A copy that goes its own way gets a new one.

### 7. Fields that several types have

| | Type of value | |
|---|---|---|
| Name of the node | | The title, or the name of a person. So generic tools show something useful. |
| `uid` | String | See above |
| `text` | String | A description, plain, with several lines |
| `added` | A moment | When it was added, for what people collect over years, such as [bookmarks](conventions/bookmark.md). The program that adds it writes this, and an import keeps the time from the other program. If it is missing, the time is unknown. It is never taken from the history. |
| `about` | Reference | What this belongs to, if it isn't directly in it, see [there](conventions/about.md). Since 2026-12-27. |
| Tags | | Labels that people choose, such as `urgent`. Never what a program needs to work, so that a label can't change the meaning. |
| Order of nodes | | The order that people have chosen |
| Comments | | Those of the format, [SP14](spec-proposals/sp14-comments.md) |

Otherwise, who made something and when isn't stored again, since the history has it. After old history was removed it is unknown, and an export has to use another time.

**Times** are used for two purposes:

- **What somebody has planned** is a day, or the time on the clock there with the name of its time zone. Without a zone, it is the same time everywhere. It isn't stored in UTC, because it
  would be wrong once a country changes its rules.
- **What has happened** is a moment, which is the same everywhere.

All are numbers, in the attribute type for times of [SP16](spec-proposals/sp16-times.md), which says which kind of time it is. It also has lengths. This page shows them as the text
that tools show, such as `2027-01-11T18:00:00[Europe/Berlin]`, and that text is never in a file.

## The first three

The meaning comes from iCalendar and vCard, because everybody has data in those. Names are those of their newer forms in JSON,
[JSCalendar](https://datatracker.ietf.org/doc/draft-ietf-calext-jscalendarbis/) and [JSContact](https://www.rfc-editor.org/rfc/rfc9553.html), where they are easier to understand.

Each has its own page, with [example files](conventions/examples):

- [`binc.task`](conventions/task.md)
- [`binc.person`](conventions/person.md), with `binc.contact` and `binc.participant`
- [`binc.event`](conventions/event.md), with `binc.event.change`

### After that

- [`binc.bookmark`](conventions/bookmark.md), an address to find again, which is also the link in a task, an event or a person. Since 2026-12-24.
- [`binc.folder`](conventions/folder.md), a group that people make, of anything. Since 2026-12-24.
- [`binc.organization`](conventions/organization.md), to which people belong. Since 2027-01-01.
- [`binc.place`](conventions/place.md), such as where an event is. Since 2027-01-01.
- [`binc.file`](conventions/file.md), a small file that is kept with something. Since 2027-01-01.
- [`binc.reminder`](conventions/reminder.md), when to be told about an event or a task. Since 2027-01-01.
- [`binc.array`](conventions/array.md), numbers with their units and axes. **Needs v1.2 of the format,** unlike all others. Since 2027-01-01.
- [`binc.recipe`](conventions/recipe.md), with `binc.ingredient`, `binc.step` and `binc.recipe.part`. Since 2027-01-01.

### Not now

[Tasks that repeat](conventions/repeating-tasks.md) and [more about a person](conventions/person-details.md), which are drafts. Priorities, groups of people, and calendars with a color. All of them can be added later without changing what is here.

## Which documents an application may edit

SP7 says that an application should not edit a document with a type it doesn't know. With conventions, that is too strict: a calendar has to be able to change the events in the document of a planning application.

**Decided:** an application may change nodes of types that it knows, in every document. New ones go next to others of the same type. It asks before it adds the first one to a document of
another application. For documents that belong to no application, such as an address book, there is a type of its own, `https://github.com/kurasu/binc#data`, which means: whoever knows a type may add nodes of it anywhere.

Rights are for whole documents. So what not everybody may see has to be in another document, and references point there.

## How conventions are written down

As text, with **example files** next to it: a document, and what a program should find in it. There is no language for schemas, as decided in SP7.

There is one page for each convention, with its own list of changes. They don't belong to binc v1.1, so that neither has to wait for the other. Only [arrays](conventions/array.md) need v1.2.

### Example files

They are in [`conventions/examples`](conventions/examples). For each `.binc` file, there is a `.json` file with all people, tasks, events, bookmarks, folders and everything else with a page here, in the order of the document. To test a program, read the first and compare what it has found:

- `node` is the id in the document. All names are those of the fields, and what is missing or unknown is left out.
- `status` is always there, and `needs-action` or `confirmed` if nothing else is known. Its other values are as in the document.
- Times are written as in [SP16](spec-proposals/sp16-times.md#text).
- A reference has the `name` to show, and also the `node` if it was found, with the address of its `document` if that is another one.
- Tags are sorted by name. A `photo`, an `icon` or a `logo` has its format and the number of bytes, and so has the `data` of a file, but without a format if it isn't an image.
- An event has `times`, the first ten at which it takes place, in the order of the times that they had before any change. Each has:
    - `start`, on the clock there. If the clock skips that time, it is the one that the clock shows instead.
    - `last`, the last day, for days. Otherwise `end`, on the same clock, if it has one.
    - `moment`, which is the start in UTC, if the time zone is known.
    - `of`, only if it isn't the same as `start`, and the fields that are different this time.
- Nodes of the same convention are in `tasks`, `participants` and `contacts` of the one that they are in. Organizations and places have those in them in `parts`, and a recipe has `ingredients`, `steps` and `parts`.
- If a text and a reference are [next to each other](conventions/about.md#a-reference-next-to-a-text), the reference is only there if it counts.
- Files and reminders have what they belong to in [`about`](conventions/about.md), also if they are directly in it. `times` of a reminder are the moments for the first ten times of an event, for the clock of `Europe/Berlin`.
- What the fields of arrays mean is [on their page](conventions/array.md#examples).
- `organizations`, `places`, `recipes`, `files`, `reminders` and `arrays` are missing if there are none, since they are newer than the first files.
- All bookmarks are in `bookmarks`, wherever they are. A task, an event or a person has the ids of those directly in it in `links`.
- `folders` has those of type `binc.folder`, without what is in them.

A program doesn't have to know all fields, but has to keep the rest when it edits something. After finishing a task, only its `status` and `completed` should be different.

`conformance/reference/conventions.py` finds the same, in about 600 lines of Python, and `repeating.py` next to it has the rules for repeating:

```bash
python3 conformance/reference/conventions.py check docs/conventions/examples/*.binc
```

The `.binc` files are made by `conformance/src/conventions.rs`, and the `.json` files are written by hand. After a change, `cargo run -p binc-conformance -- bless` writes the first ones again.

## What was tried

On 2026-12-23, with the commands of `binc` and a small program that isn't part of the repository. Planned times were still text then, and links were nodes with a `uid`:

- **A document as above,** with two tasks, two events and a person, was turned into iCalendar and vCard and back. All fields were the same, also the changed and cancelled time of a repeated event, the smaller
  task and the color of another application. Links and unknown attributes needed fields of our own (`X-`). Only that program read the files, **no real calendar was tried**, and an export for those also has to describe the time zones.
- **Imported into a document with other nodes,** everything got new ids. The links still found the person, because they use the `uid`.
- **Ids of removed nodes** are not used again, on files and on a server. For files, that was also tried after compaction. So they would be safe in one document, but not beyond.
- **Full names** work in the command line, such as `binc add plan.binc --type binc.task com.example.color=red`.

## In binc-todo

It is the first application that follows this, since 2026-12-23. Its items are of type `binc.task`, with `status` and `completed` instead of a tag, and one person can be the `assignee`. People are in the
notes, or in other documents that it only reads. `note`, its color, and the tags `pinned`, `archived` and `trashed` are its own data and stayed. `binc` could assign and finish a task in its notes without knowing
anything about it. Documents from before are converted when they are opened.

What building it has shown:

- **Finishing a task with everything in it** leaves those that are `cancelled` as they are, and reopening it doesn't bring them back.
- **When two tasks are joined** by an edit, everything that the program doesn't know goes along, but comments can't be moved to another node. If the first one is an empty line, only that is removed, so the task
  stays the same one for others.
- **A converted task has no `completed`,** because the time is unknown. So a program has to expect that.
- **Tasks in groups** are shown as if the groups weren't there. Moving a task next to one in a group puts it into that group, and a `status` of anything that isn't a task is left alone.
- **The name in a reference** should also be written for people in the same document. It is all that is left to show after they were removed.

It doesn't show `due`, `start`, `text`, or `binc.participant` yet, but keeps them. It also only shows tasks in its own documents.

## Decisions

By the spec owner on 2026-12-23. 3 was the last one.

| # | Question | Decision |
|---|---|---|
| 1 | How do names stay unique? | Dots: `binc.` for ours, a domain in reverse for others, and nothing for private ones. URIs as in SP7 would also work, but are long to type and look as if they could be opened. |
| 2 | May an application edit what it knows in the documents of others? | Yes, as described, which changes SP7 |
| 3 | How do things refer to each other? | With a type of attribute, and a list of other documents whose nodes can be used, [SP17](spec-proposals/sp17-references.md). Nodes only for lists. |
| 4 | Versions? | None: conventions only grow, and get a new type otherwise |
| 5 | Is `done` a tag or an attribute? | An attribute. Tags belong to people. |
| 6 | Times as text with the time zone, or as numbers? | Numbers, with an attribute type of their own. The details are in [SP16](spec-proposals/sp16-times.md). |
| 7 | Are these fields right for tasks, events and people? | Yes, for now. As few as possible at first. |
| 8 | Which comes first? | Tasks and people, in `binc-todo`, with somebody assigned to a task. Events after that, because repeating is most of the work. Its details have [decisions of their own](conventions/event.md#decisions). |
