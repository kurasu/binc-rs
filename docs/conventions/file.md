# `binc.file`

Status: **draft** of 2026-12-27, to be decided. No program has it yet.

A small file that is kept with something: a ticket, an invoice, a warranty, a form. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | iCalendar |
|---|---|---|
| Name of the node | The name of the file, such as `ticket.pdf` | [`FILENAME`](https://www.rfc-editor.org/rfc/rfc8607.html#section-4.2) |
| `data` | Binary data or an image: [the contents](../spec-proposals/sp10-binary-and-arrays.md) | `ATTACH` |
| `media-type` | String, such as `application/pdf` | `FMTTYPE` |
| `added` | A moment, as for a [bookmark](bookmark.md) | |
| `text` | What somebody has written about it | |

- **Directly in a [task](task.md), an [event](event.md), a [person](person.md) or anything else, it belongs to that.** Otherwise, [`about`](about.md) can say what it belongs to. In a folder, it is just a file that somebody keeps.
- **PNG, JPEG, GIF and WebP are images,** so that all tools show them. They don't need a `media-type`, since the image has its format.
- **Without `data`, the contents aren't here.** A program shows the name and says so. This is for [large files](#large-files). Empty data is an empty file.
- **It is replaced as a whole.** If two people do that at once, the last one wins, and the other version is in the history.
- **What is on the web is a bookmark,** and not a file. iCalendar has both in one field, and prefers the address.

```
Concert  binc.event  start=2027-02-20T20:00:00[Europe/Berlin]
  ticket.pdf  binc.file  data=48000 bytes  media-type=application/pdf  added=2026-12-27T10:00:00Z
Papers  binc.folder
  Warranty of the washing machine.pdf  binc.file  data=120000 bytes  media-type=application/pdf  text=Until March 2029
```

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
- **The name is a suggestion.** When a file is saved, only what is after the last `/` or `\` counts, without control characters, and never `..` or names that the system uses itself. Nothing is overwritten. [RFC 6266](https://www.rfc-editor.org/rfc/rfc6266.html#section-4.3) has the whole list for downloads.
- **`media-type` and the ending can be wrong,** or lie. If they don't fit together, the program doesn't open it without a warning.

## Not in it

| | Why |
|---|---|
| The size | It is that of `data` |
| The time when the file was changed | It says little after it was sent around. Can be added. |
| Folders of files, versions | The history has the versions. For whole folders, there are programs that keep files in step. |

## What it needs

Nothing in the format for small ones.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Now for small files, and large ones later as another field? | **Yes** |
| 2 | Where is the limit at which a program asks? | **1 MB.** A ticket or an invoice has less, a photo or a scan of many pages more. |
| 3 | Is `data` an image if it can be? | **Yes,** so that the explorer and others show it without knowing this page |

## Changes

- 2026-12-27: The first draft
