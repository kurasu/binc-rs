# `binc.bookmark`

Status: **proposal** of 2026-12-24. Nothing here is decided or built yet. The [questions](#questions) are at the end.

An address that somebody wants to find again, usually a web page. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for [names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value | In exports of browsers |
|---|---|---|
| Name of the node | The title. It can be changed, and doesn't have to be that of the page. | Text of the link |
| `url` | String: the whole address, such as `https://example.com/soup`. The only field that has to be there. | `HREF` |
| `added` | A moment | `ADD_DATE` |
| `text` | What somebody has written about it | `<DD>` |
| Tags | Labels that people choose | `TAGS`, which only some programs write |

Browsers export bookmarks as the [Netscape bookmark file](https://learn.microsoft.com/en-us/previous-versions/windows/internet-explorer/ie-developer/platform-apis/aa753582(v=vs.85)), an HTML page that most programs for bookmarks read.

- **Without a name,** a program shows the address.
- **Without a `url`,** or with one that isn't a whole address, such as `example.com/soup`, there is nothing to open. It is shown as it is and stays in the document. A program that adds one completes it first.
- **The address is stored as it was given,** with everything after `?` and `#`. A program may offer to remove what is only for tracking, but never does it by itself, because pages can need it.
- **The same address can be there twice,** for example in two folders. A program can tell when somebody adds one again.

## Folders

A folder is a node without a type, with bookmarks or other folders in it. That is what [rule 1](../conventions.md#1-the-type-of-a-node-says-what-it-is) says about nodes that are only for order, so nothing new is needed.

- The order of the nodes is the one that people have chosen.
- A bookmark can also be next to other things, such as in the notes for a trip. A program for bookmarks finds it there, and shows the nodes above it as its folders.
- An empty folder is only shown in documents that are for bookmarks. Anywhere else, a node without a type can be anything.
- What is special in one browser, such as the folder for its toolbar, is an attribute with a full name.

## In other things

**A bookmark directly in a [task](task.md), an [event](event.md) or a [person](person.md) is a link that belongs to it,** such as the page of a concert, or the form that has to be filled in. So those get links without fields of their own.
It takes the place of `URL` in [iCalendar](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.8.4.6), which is there only once, and of `links` in [JSCalendar](https://www.rfc-editor.org/rfc/rfc8984.html#section-4.2.7).

It is still a bookmark, and programs for bookmarks find it. A `binc.contact` of the kind `url` stays what it is: a way to reach somebody.

**Something to read later** that has to be done is a task with a bookmark in it. It can then have a day, and somebody who does it.

**A document of binc** can have a bookmark as well, with its `binc://` address. It is only for opening. If a program uses nodes of another document, that is a [reference](../spec-proposals/sp17-references.md).

## Opening one safely

A document can come from somebody else, and so can every address in it.

- Programs open `http`, `https` and the addresses of binc when somebody clicks. For all others, such as `mailto`, they ask first and show the whole address.
- `javascript`, `data` and `file` are never opened. They stay in the document, since browsers have such bookmarks.
- The host is shown before anything is opened, because the title can say anything.
- Nothing is loaded from the address only because it is shown, not even an icon, unless the person has turned that on. Otherwise the server at that address learns who reads the document, and when.

## Not in it

| | Why |
|---|---|
| Icon of the page | It belongs to the page, and is the same for all of its bookmarks. A program can load it and keep it for itself. With 1 KB each, 100,000 bookmarks would be 100 MB larger, instead of 15 MB in all. |
| When it was last visited, and how often | Private, and different for each person. With a shared document, everybody would see it. |
| Unread, archived, favourite | Different for each person as well. Tags work for one's own bookmarks. |
| Public or private | Rights are for whole documents. |
| Copy of the page, picture of it, its own description | Large, and belongs to the page. How binc refers to large files is still open. |
| Separators between bookmarks | An import leaves them out. |

All of it can be added later without changing what is here.

## Example

```
Trip to the lake
  Links
    Map of the paths  binc.bookmark  [maps]  url=https://example.org/maps#north  added=2026-12-20T18:04:00Z  text=The one on the north side is closed in winter
    https://example.com/boats  binc.bookmark  url=https://example.com/boats
  Book a cabin  binc.task  due=2027-02-01
    Cabins with a view  binc.bookmark  url=https://example.net/cabins?beds=4  added=2026-12-21T09:30:00Z
```

Example files, with what a program should find in them, come once the questions are answered. They need the list `bookmarks` in the `.json` files, also in the tasks, events and people that have some.

## What was tried

On 2026-12-24, with the commands of `binc` and a small script that isn't part of the repository:

- **An export as browsers write it,** with folders in folders, an empty one, tags, a description, an address with `ü`, a script and a `place:` address, became a document with everything above. It was written by hand for this. **No file from a real browser was tried,** and nothing was turned back into such a file.
- **100,000 bookmarks** with two tags each, in 1000 folders, are 15.3 MB. Making them in one transaction took 0.9 s, and reading and printing them 0.36 s. `added` is 16 bytes of each, or 1.6 MB together.

## Questions

For the spec owner:

| # | Question | Suggested | What else is possible |
|---|---|---|---|
| 1 | Is `added` stored? [Rule 7](../conventions.md#7-fields-that-several-types-have) says that when something was made isn't stored again. | **Yes, as an exception.** The newest first is how many programs show bookmarks, and an import brings years of dates that aren't in our history. The history is also slow to ask for each one, and compaction removes it. [Pinboard](https://pinboard.in/api/), [linkding](https://linkding.link/api/) and the [AT Protocol](https://github.com/lexicon-community/lexicon/tree/main/community/lexicon/bookmarks) all have it. | Only the history. An import loses the dates. |
| 2 | Is `url` a string, or does an address get an attribute type of its own, as times did? | **A string.** Times had to be numbers to be compared and to have a zone. An address is text in every program, and a tool can recognise it by its beginning. | A type, so that tools offer to open every address without knowing the convention. It needs a new operation or value in the format. |
| 3 | Are folders nodes without a type? | **Yes,** as for tasks and people | `binc.folder`, which could have a `text` or a color. It would be the first type that is only for order, and others would want it too. |
| 4 | Is a bookmark in a task, event or person its link? | **Yes.** One type for all links | A `url` attribute for each of them. Shorter, but only one link, and without a title. |
| 5 | Is there a field for reading later? | **Not now.** A tag, or a task with the bookmark in it | `status` with `unread`, as in Pinboard and linkding. It would be the same for everybody who uses the document. |
| 6 | Are icons stored? | **No,** see above | An `icon` as an image, like `photo` of a person. It also works without a connection, and in web pages, which often can't load it from elsewhere. |

## Changes

- 2026-12-24: Proposed
