# `binc.bookmark`

An address that somebody wants to find again, usually a web page. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | In exports of browsers |
|---|---|---|
| Name of the node | The title. It can be changed, and doesn't have to be that of the page. | Text of the link |
| `url` | String: the whole address, such as `https://example.com/soup`. The only field that has to be there. | `HREF` |
| `added` | A moment | `ADD_DATE` |
| `text` | What somebody has written about it | `<DD>` |
| `icon` | Image, [in the document](../spec-proposals/sp10-binary-and-arrays.md): the small picture of the page, see [below](#icons) | `ICON` |
| Tags | Labels that people choose | `TAGS`, which only some programs write |

Browsers export bookmarks as the [Netscape bookmark file](https://learn.microsoft.com/en-us/previous-versions/windows/internet-explorer/ie-developer/platform-apis/aa753582(v=vs.85)), an HTML page that most programs for bookmarks read.

- **Without a name,** a program shows the address.
- **Without a `url`,** or with one that isn't a whole address, such as `example.com/soup`, there is nothing to open. It is shown as it is and stays in the document. A program that adds one completes it first.
- **The address is stored as it was given,** with everything after `?` and `#`. A program may offer to remove what is only for tracking, but never does it by itself, because pages can need it.
- **The same address can be there twice,** for example in two folders. A program can tell when somebody adds one again.
- **A new one doesn't need a `uid`.** Exports have none, so an import finds what it already has by the address.
- **A program that adds one sets `added`.** An import keeps the time from the other program. It is missing if nobody knows it.
- **A value of another type is unknown,** such as a day in `added`. It is as if it was missing, but stays in the document.

## Folders

A folder is a [`binc.folder`](folder.md), with bookmarks or other folders in it. Nodes without a type are shown as folders as well, if a bookmark is in them.

- The order of the nodes is the one that people have chosen.
- A bookmark can also be next to other things, such as in the notes for a trip. A program for bookmarks finds it there, and shows the nodes above it as its folders.
- What is special in one browser, such as the folder for its toolbar, is an attribute with a full name.

## Icons

- An icon is as small as it is shown, usually 32 × 32 pixels.
- Pages often have icons as ICO or SVG, which aren't [formats for images](../spec-proposals/sp10-binary-and-arrays.md) in binc. The program that adds the bookmark turns them into PNG.
- Only that program loads the icon, when somebody adds a bookmark or asks for it. The others show what is in the document, or a picture of their own.
- Every bookmark has its own copy, also if others are from the same site. That is simple, but most of the size of a large collection, see [below](#what-was-tried). An import of many can leave them out.

## In other things

**A bookmark directly in a [task](task.md), an [event](event.md) or a [person](person.md) is a link that belongs to it,** such as the page of a concert, or the form that has to be filled in. So those get links without fields of their own.
It takes the place of `URL` in [iCalendar](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.8.4.6), which is there only once, and of `links` in [JSCalendar](https://www.rfc-editor.org/rfc/rfc8984.html#section-4.2.7).

It is still a bookmark, and programs for bookmarks find it. A `binc.contact` of the kind `url` stays what it is: a way to reach somebody.

**Something to read later** that has to be done is a task with a bookmark in it. It can then have a day, and somebody who does it.

**A document of binc** can have a bookmark as well, with its `binc://` address. It is only for opening. If a program uses nodes of another document, that is a [reference](../spec-proposals/sp17-references.md).

## Opening one safely

A document can come from somebody else, and so can every address in it.

- Programs open `http`, `https` and the addresses of binc when somebody clicks. For all others, such as `mailto`, they ask first and show the whole address.
- `javascript`, `vbscript`, `data`, `blob` and `file` are never opened. They stay in the document, since browsers have such bookmarks.
- The host is shown before anything is opened, because the title can say anything. In `https://example.com@example.net`, it is `example.net`.
- Nothing is loaded from the address only because it is shown, not even a missing icon. Otherwise the server at that address learns who reads the document, and when.

For programs in Rust, `binc_conventions::bookmark` has these rules. It reads addresses as browsers do, so that line breaks or unusual letters can't hide anything.

## Not in it

| | Why |
|---|---|
| When it was last visited, and how often | Private, and different for each person. With a shared document, everybody would see it. |
| Unread, archived, favourite | Different for each person as well. Tags work for one's own bookmarks. |
| Public or private | Rights are for whole documents. |
| Copy of the page, picture of it, its own description | Large, and belongs to the page. How binc refers to large files is still open. |
| Separators between bookmarks | An import leaves them out. |

All of it can be added later without changing what is here.

## Examples

[`bookmarks.binc`](examples/bookmarks.binc) and [what is in it](examples/bookmarks.json). Some things are easy to get wrong:

- "Map of the paths" is in a group in the task, and not directly in it. So it is a bookmark, but not a link of the task.
- "A script" and "A file" are never opened. "Without a scheme" isn't a whole address.
- "Unknown values" has a number as its address, a day and not a moment in `added`, and a text as its icon.
- "Cooking" and "Empty" are folders with the type. "Bread", "Trip to the lake" and "Later" have none, but group as well.
- One address is there twice, and one bookmark has no name.

```
Cooking  binc.folder  [home]  text=Only what somebody has tried  #1
  Soup of the day  binc.bookmark  [quick]  [autumn]  url=https://example.com/soup?day=monday&for=2#salt  added=2023-11-14T22:13:21Z  text=Half the salt is enough.\nBetter on the second day.  icon=PNG, 69 bytes  com.example.color=red  #2
  Bread  #3
    binc.bookmark  url=https://example.net/bücher  #4
    What goes with bread  binc.bookmark  url=https://example.com/soup?day=monday&for=2#salt  #5
  Empty  binc.folder  #6
Trip to the lake  #7
  Book a cabin  binc.task  due=2027-02-01  #8
    Cabins with a view  binc.bookmark  url=https://example.net/cabins?beds=4  added=2026-12-21T09:30:00Z  #9
    The form  binc.bookmark  url=https://example.net/form  #10
    Later  #11
      Map of the paths  binc.bookmark  url=https://example.org/maps#north  #12
  Concert  binc.event  start=2027-02-20  #13
    Who is playing  binc.bookmark  url=https://example.org/concert  #14
  Nora Lind  binc.person  #15
    Pictures of last year  binc.bookmark  url=https://example.com/nora  #16
Garden  com.example.note  #17
  Roses  binc.bookmark  url=https://example.com/roses  #18
A script  binc.bookmark  url=javascript:alert(1)  #19
A file  binc.bookmark  url=file:///etc/hosts  #20
Write to Walter  binc.bookmark  url=mailto:walter@example.com  #21
The plan  binc.bookmark  url=binc://localhost/plans/party.binc  #22
Without a scheme  binc.bookmark  url=example.com/soup  #23
Nothing to open  binc.bookmark  #24
Unknown values  binc.bookmark  url=7  added=2026-12-21  icon=https://example.com/icon.png  #25
Not a bookmark for others  bookmark  url=https://example.com/  #26
```

## What was tried

On 2026-12-24, with the commands of `binc` and a small script that isn't part of the repository:

- **An export as browsers write it,** with folders in folders, an empty one, tags, a description, an address with `ü`, a script and a `place:` address, became a document with everything above. It was written by hand for this. **No file from a real browser was tried,** and nothing was turned back into such a file.
- **100,000 bookmarks** with two tags each, in 1000 folders, are 15.3 MB. Making them in one transaction took 0.9 s, and reading and printing them 0.36 s. `added` is 16 bytes of each, or 1.6 MB together.
- **With an icon of 1.1 KB for each,** they are 126 MB. Making them took 1.5 s, and reading and printing them 0.4 s.

## Decisions

By the spec owner on 2026-12-24:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Is `added` stored? [Rule 7](../conventions.md#7-fields-that-several-types-have) says that when something was made isn't stored again. | Yes, as an exception. The newest first is how many programs show bookmarks, and an import brings years of dates that aren't in our history. The history is also slow to ask for each one, and compaction removes it. [Pinboard](https://pinboard.in/api/), [linkding](https://linkding.link/api/) and the [AT Protocol](https://github.com/lexicon-community/lexicon/tree/main/community/lexicon/bookmarks) all have it. | Only the history. An import loses the dates. |
| 2 | Is `url` a string, or does an address get an attribute type of its own, as times did? | A string. The bookmark itself is the better form for an address: an attribute with one would soon need a title and more as well. | A type, so that tools offer to open every address without knowing the convention |
| 3 | Are folders nodes without a type? | No, they have [a type of their own](folder.md#decisions), for everything and not only bookmarks. Nodes without a type still work. This was decided the other way at first, on the same day. | Only nodes without a type |
| 4 | Is a bookmark in a task, event or person its link? | Yes. One type for all links | A `url` attribute for each of them. Shorter, but only one link, and without a title. |
| 5 | Is there a field for reading later? | Not now. A tag, or a task with the bookmark in it | `status` with `unread`, as in Pinboard and linkding. It would be the same for everybody who uses the document. |
| 6 | Are icons stored? | Yes, like the `photo` of a person. So they are there without a connection, and in web pages, which often can't load them from elsewhere. | Each program loads them and keeps them for itself. Documents with many bookmarks are much smaller. |

## Changes

- 2026-12-24: The first version, and folders with a type
- 2027-01-01: One with [`about`](about.md) belongs to that, and isn't a link of what it is in
