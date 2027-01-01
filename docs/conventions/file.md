# `binc.file`

A small file that is kept with something: a ticket, an invoice, a warranty, a form. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | iCalendar |
|---|---|---|
| Name of the node | The name of the file, such as `ticket.pdf` | [`FILENAME`](https://www.rfc-editor.org/rfc/rfc8607.html#section-4.2) |
| `data` | Binary data or an image: [the contents](../spec-proposals/sp10-binary-and-arrays.md) | `ATTACH` |
| `media-type` | String, such as `application/pdf` | `FMTTYPE` |
| `added` | A moment | |
| `text` | What somebody has written about it | |

- **All fields are optional.**
- **Directly in a [task](task.md), an [event](event.md), a [person](person.md) or anything else, it belongs to that.** Otherwise, [`about`](about.md) can say what it belongs to. In a folder or in a node without a type, it is just a file that somebody keeps.
- **PNG, JPEG, GIF and WebP are images,** so that all tools show them. They don't need a `media-type`, since the image has its format.
- **Without `data`, the contents aren't here.** A program shows the name and says so. This is for [large files](#large-files). Empty data is an empty file.
- **It is replaced as a whole.** If two people do that at once, the last one wins, and the other version is in the history.
- **What is on the web is a bookmark,** and not a file. iCalendar has both in one field, and prefers the address.

## Only small ones

Everybody who opens a document gets all of it, with its history. So:

- **A program asks before it adds more than 1 MB,** and says why.
- **Removing a file doesn't make the document smaller.** Tried on 2026-12-27: a document with a file of 5 MB still had 5 MB after it was removed, and 148 bytes after `binc compact --keep nothing`. That is also how to get rid of something that nobody should have seen.
- A photo from a camera is made smaller before, unless somebody wants the original.

### Large files

They will be references with a hash, which is planned for [v1.2](../spec-proposals/binc-v1.2.md#to-be-worked-out). They become another field here, next to `data` or instead of it. Programs from before find no `data`, and say that the contents aren't here, which is right.

## Safety

A document can come from somebody else, and so can every file in it.

- **Nothing is opened by itself.** Pictures may be shown, everything else is only opened when somebody asks. For programs and scripts, a program warns, or only saves them.
- **The name is a suggestion.** When a file is saved, only what is after the last `/` or `\` counts. Control characters are left out, and also those that change the direction of the text, with which `gpj.exe` can look like `exe.jpg`. So are points at the beginning, and characters and names that a system uses itself, such as `:` and `NUL`, are changed. Nothing is overwritten. [RFC 6266](https://www.rfc-editor.org/rfc/rfc6266.html#section-4.3) has the whole list for downloads.
- **`media-type` and the ending can be wrong,** or lie. If they don't fit together, the program doesn't open it without a warning.

## Not in it

| | Why |
|---|---|
| The size | It is that of `data` |
| The time when the file was changed | It says little after it was sent around. Can be added. |
| Folders of files, versions | The history has the versions. For whole folders, there are programs that keep files in step. |

## In the crate

`binc-conventions` has `name_to_save`, which turns the name into one that is safe on every system, and `ASK_ABOVE`, the size at which a program asks.

## Examples

[`files.binc`](examples/files.binc) and [what is in it](examples/files.json), where `about` is what a file belongs to, also if it is directly in it. Some things are easy to get wrong:

- "invoice.txt" and "form.txt" belong to the concert, although they are elsewhere. So does the bookmark "How to get there", which isn't a link of the task that it is in.
- "scan" belongs to something that was removed. Its name is still known.
- "film.mp4" has no contents here, and "empty.txt" is an empty file.
- "plan.csv" has a text instead of a reference in `about`, which is unknown, so it belongs to the task.
- "note.txt" is in a group and not directly in the task, so it belongs to nothing.
- "../../start.sh" has only values of other types, and a name that must not say where it is saved.

```
Concert  binc.event  start=2027-02-20T20:00:00[Europe/Berlin]  #1
  ticket.pdf  binc.file  [print]  data=15 bytes  media-type=application/pdf  added=2026-12-27T10:00:00Z  text=For two people  #2
  poster.png  binc.file  data=PNG, 69 bytes  #3
Papers  binc.folder  #4
  film.mp4  binc.file  media-type=video/mp4  #5
  empty.txt  binc.file  data=0 bytes  #6
  invoice.txt  binc.file  data=5 bytes  media-type=text/plain  about=Concert (#1)  #7
  scan  binc.file  data=1 bytes  about=Old contract (#999)  #8
Buy a lamp  binc.task  #9
  The lamp  binc.bookmark  url=https://example.com/lamp  #10
  How to get there  binc.bookmark  url=https://example.org/way  about=Concert (#1)  #11
  form.txt  binc.file  data=5 bytes  about=Concert (#1)  #12
  plan.csv  binc.file  data=4 bytes  about=Concert  #13
  Group  #16
    note.txt  binc.file  data=3 bytes  #17
Walter Sobchak  binc.person  #14
  ../../start.sh  binc.file  data=rm  media-type=true  added=2026-12-27  #15
Not a file for others  file  #18
```

## Decisions

By the spec owner on 2027-01-01, all as proposed:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Now for small files, and large ones later as another field? | Yes | Wait for the references to large media |
| 2 | Where is the limit at which a program asks? | 1 MB. A ticket or an invoice has less, a photo or a scan of many pages more. | A limit in the format, which would make documents invalid |
| 3 | Is `data` an image if it can be? | Yes, so that the explorer and others show it without knowing this page | Always binary data, with the media type |

## Changes

- 2026-12-27: The first draft
- 2027-01-01: Accepted, with example files, and which characters are left out of a name
