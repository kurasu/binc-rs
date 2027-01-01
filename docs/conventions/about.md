# References between things: `about`, and a reference next to a text

Status: **accepted** by the spec owner on 2026-12-27, as proposed. Two rules for all conventions, which belong to rules [6](../conventions.md#6-references) and [7](../conventions.md#7-fields-that-several-types-have). [Places](place.md), [organizations](organization.md), [files](file.md) and [reminders](reminder.md) use them.

## `about`

| Field | Value |
|---|---|
| `about` | Reference to the thing that this node belongs to, if it isn't directly in it |

Some things belong to others: a file or a reminder to an event, a bookmark to a task. If they can be directly in it, they are, as [links](bookmark.md#in-other-things) already do. If not, `about` says what they belong to. Usually that is because the thing is in a document of somebody else, or because only
one person should see what is added to it.

```
team.binc                                          mine.binc, with team.binc as a source
  Planning  binc.event  start=…  #3                  binc.reminder  at=-PT2H  about=Planning (team#3)
```

- **A node with `about` belongs only to that,** wherever it is. Without it, it belongs to the node that it is directly in.
- **It is one reference.** What belongs to several things is there several times.
- **The program writes the name** of the thing into the reference, as for [people](person.md#references-to-people). If it can't be found any more, the name is shown, and the node stays.
- **A program doesn't look for it elsewhere.** It shows what it finds in the documents that it has open. Finding everything about a thing would mean looking through [all documents that could have it](../spec-proposals/sp17-references.md#what-it-cant-do).
- **The reference has the name of the thing in it.** So a shared document that refers to a private one tells others that name.

**What is personal** has its place with this: one's own reminders, remarks and favourites are in a document of one's own, and are about the things in shared ones. Rights are for whole documents, so nothing else keeps them private.

A new type says in its own page what it can be about. Older programs don't know the field, and show such a node as if it belonged to nothing.

schema.org has a property with [the same name and meaning](https://schema.org/about).

## A reference next to a text

The convention has a text already, such as the `location` of an event. Later, the same thing can also be a node, such as a place. Then there are two fields: the text stays what it was, and the reference is new.

There are two of these since 2027-01-01:

| Text | Reference to |
|---|---|
| `location` of an [event](event.md) | `place`: a [place](place.md) |
| `organization` of a [person](person.md) | `member-of`: an [organization](organization.md) |

- **The reference counts only if its name is the same as the text,** or if there is no text at all. Otherwise only the text counts.
- **A program writes both in one transaction,** with the name that the thing has at that moment.
- **What is shown** is what the thing is called now, if it can be found. Otherwise it is the text.
- **An empty text** means that there is none, also if there is a reference.

So a program from before can change the text without knowing about the reference. The two don't match any more, and nobody is sent to the wrong place. If the thing itself gets another name, the text and the name in the reference stay the same, so they still match.

### Why not one field

The first version of the [ideas](../conventions-ideas.md) suggested a single field that is a text or a reference. That was tried on 2026-12-27, and **it shows wrong places.** An event that repeats was in "Room 1", and one time was moved to a place, as a reference. The reader in `conformance/reference` still says "Room 1" for that time: it doesn't
know the value, treats it as missing, and takes the location of the event. `binc-conventions` does the same by its code. With two fields, the reader showed the right one for every time.

It would also have broken [rule 4](../conventions.md#4-a-convention-only-grows): what a field means never changes.

## What this needs

Nothing in the format. `binc add` and `binc set` write references in the same document without a name, so they need a way to give one, or what they write doesn't count next to a text.

## Decisions

By the spec owner on 2026-12-27:

| # | Question | Decision |
|---|---|---|
| 1 | Is there one common field `about`? | **Yes,** before the next types invent their own |
| 2 | Does `about` count more than where the node is? | **Yes.** Otherwise a reminder about an event could never be in a task, or in a list of my own. |
| 3 | A text and a reference as two fields, where the text wins if they differ? | **Yes.** One field is shorter, but shows wrong places in programs from before. |

## Changes

- 2026-12-27: The first version
- 2027-01-01: The conventions that use it are accepted
