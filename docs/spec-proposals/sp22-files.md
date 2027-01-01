# SP22: Files next to a document

Status: **proposal** of 2027-01-01, for the spec owner, [rewritten](#changes) after their remarks. For the [draft of v1.2](binc-v1.2.md). Nothing is built. Format change: one new operation. It also needs HTTP in the server, for the files.

A document can have a photo, a recording, a PDF or any other file that is not in the document itself, but next to it.

## Problem

Everybody who opens a document gets all of it, with its history. Twenty photos in a text are 100 MB before anybody can read the first line, and each photo that was replaced stays in the history. In a chat, [one photo is as large as 5,500 messages](../chat-tail.md). So large files are not embedded, which was decided on 2026-12-22. What a reference looks like is open.

A path in an ordinary text, such as `photos/harbor.jpg`, is not enough. Nobody can tell which files a document still uses, so a server can never remove any, and a program that copies or moves the document leaves them behind.

## Two kinds of reference

What should happen when the file changes? There are two answers, and both are needed.

| | **Exactly these contents** | **Whatever is there** |
|---|---|---|
| The reference has | the checksum and the size | an address |
| For example | a photo in a text, a receipt, a message in a chat | a drawing that somebody works on in another program, a video on the web |
| If the file is changed on purpose | The program stores the new contents, and sets the reference to them. **That is an edit like any other:** it is in the history, everybody gets it at once, and undo brings the old contents back. | The document doesn't change, and doesn't know about it. Everybody sees the new contents the next time they load it. |
| If it is changed by accident | Everybody notices, because the checksum doesn't fit | Nobody notices |
| An old version of the document shows | what was there then | what is there now |
| Who looks after the file | the document: it is kept, moved, copied and removed with it | somebody else |

So the checksum isn't required. It is what makes the difference between the two.

**Suggested: the first one for everything that a program adds.** The second is for files with a life of their own.

## Proposal

### Set File

One more type of attribute value. Its id changes what a node has, so it is one of those from 10 to 159, next to the other values.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1 | uint 8 | 1: exactly these contents, 2: whatever is there |
| 1+ | string | 1: the name of the file, such as `harbor.jpg`, or empty. 2: the address. |
| 1+ | varint | only for 1: the size in bytes |
| 32 | bytes | only for 1: the checksum, BLAKE3 of the contents |

- **There is no number for the format.** The first draft had one for PNG, JPEG, GIF and WebP, as in `Set Image`. But these can be any files, and there would never be enough numbers. The ending of the name is a hint, a convention can have a [`media-type`](../conventions/file.md) next to it, and a program that shows pictures looks at the first bytes anyway. All three can be wrong or lie, and only the last one is what counts.
- **The size** lets a program ask before it loads 2 GB, and shows how far it is.
- **BLAKE3 is a tree,** so a large file is checked by all cores, and parts of it can be checked alone.
- **The document is valid without the file.** A program shows a place for it, and says that it is missing. It never reports damage.
- **Width and height, and a small preview,** are attributes next to it, by convention. The preview is an ordinary image, so it is there at once, also without a connection.
- **The file can be a binc document as well,** such as the [old history](../operation-ideas.md#6-earlier-history) that was removed from this one.

A photo is about 50 bytes in the document.

### Addresses

For the second kind, the address is as for a [source](sp17-references.md): relative to the document, such as `drawings/plan.svg`, or a whole one, such as `https://example.com/film.mp4`.

- **What is in the same folder as the document, or below it, can be loaded by itself.** Anything else only after the user has agreed, because loading it tells its server who reads the document, and when.
- A document from a server never leads to a file on this computer.

## Where the contents are

Only for the first kind. **In a folder next to the document, which belongs to it,** both here and on a server:

```
team/plan.binc
team/plan.binc.files/3f9a…c2      named after the checksum, in hex
team/plan.binc.files/a071…5e
```

- **A name for a checksum never has other contents.** Every copy can be kept for ever, the same photo is there once for each document, and two people can never overwrite the file of each other.
- **Whoever sends somebody the document has to send the folder as well.** A program can offer to put everything into one file, with `Set Image` or `Set Binary` instead.
- **Small things stay in the document.** An avatar, an icon or anything up to about 64 KB is better there: one file, and nothing to load.

## What the server does

`binc-server` looks after these files, so that nobody has to think about them:

| | |
|---|---|
| **Storing** | It computes the checksum while it receives a file, and refuses a wrong one. The file is synced before it says yes, as for changes. |
| **Rights** | Those of the document ([SP27](sp27-rights.md)). Who may read it can load its files, and who may write can add some. Nobody else learns that a file exists. |
| **Moving, deleting, putting back** | The folder goes along, also to the trash and back |
| **Removing** | **A file stays as long as anything in the document has it,** also in its history. Otherwise undo and old versions would show nothing. When [old history is removed](sp11-compaction.md), the files that only it had go as well. Files that no edit has used after a day go too. |
| **Lists** | Leave these folders out. How much space they take can be a detail of a list. |
| **Limits** | The largest file, and how much one document may have. Both are settings. |

- **It never has to read a document for that,** except when it removes old history and has it in memory anyway. Whether somebody may load a file depends on the path and the rights, and whether it exists on the folder.
- **Backups** are as simple as before: everything is in the folder of the server.
- **The same photo in ten documents takes its space ten times.** Storing it once would save that, but then the server has to count who uses it in all documents, and a mistake loses files. File systems such as APFS, Btrfs and XFS can share the space of copies without that.

### Getting and sending them

**With HTTP, on the port that the server has already,** and not in the messages of the live sync protocol:

```
GET  https://example.com/files/team/plan.binc/<checksum>
PUT  https://example.com/files/team/plan.binc/<checksum>
```

- A large video doesn't hold up the edits of others. Several files load at once, and a part of a video with `Range`.
- Caches and proxies can do it already. A server in a cloud can answer with a redirect to its storage, so the contents don't go through it.
- The token is the same as for the live sync protocol, in the header `Authorization`.
- **The path of the document is in the address.** A checksum alone must not be enough: it would tell whether a server has some file, and give it to everybody who knows it.
- **Everything is sent as a download,** with `nosniff` and a policy that runs nothing. Otherwise, a file with a script that somebody has added to a document could act as whoever opens it, if web pages and files come from the same server.
- **The tags `<img>` and `<video>` of a web page can't send a token.** For pictures, the page loads the file itself. For long videos, the server can later give out addresses that work for a few minutes.
- **A connection that breaks at 1.9 of 2 GB** starts again at first. Going on where it stopped can be added without changing anything here.

### In which order

1. The program stores the contents on this computer, and makes the edit. Both work without a connection.
2. With a connection, it sends the contents first, and then the edit. So others can load them as soon as they see them.
3. If it is the other way round, for example because a large file takes long, others see that it isn't there yet, and try again later.

## Files of their own on the server

"Whatever is there" is only useful if something can be there. Today, `binc-server` only has binc documents, so `drawings/plan.svg` would have to be on another server, or be copied there by hand.

The server could store such files as well: in the same folders, in the same lists, and with the same rights, trash and news about changes ([SP26](sp26-following.md)). Reading and writing would be the same HTTP, with the path of the file instead of a checksum. Whoever replaces a file says which version they had, and is refused if somebody else was faster.

That turns it into a server for all files of a team, and not only for what applications on binc write. It is useful, but a step of its own, and nothing above needs it. **Suggested: afterwards,** and until then the second kind is for addresses elsewhere and for files without a server.

## Editing, undo and copies

- Setting another value replaces it, and the last one wins, as for an image. If two people replace a photo at once, both versions are in the history.
- **For a large file that changes all the time,** such as a recording that is being edited, each version would be the whole file again. An [array](sp10-binary-and-arrays.md) only stores what has changed.
- Copying a node to another document copies the reference, and the program has to copy the contents as well.

## In older programs

They don't know the operation, so they show the rest and open the document read-only ([SP8](sp8-operation-ids.md)).

**Could it be one that they may ignore,** like [units](sp21-units.md)? No: setting a value that they know removes the file for everybody else, without anybody noticing.

## Alternatives

| | Why not |
|---|---|
| **A convention, with the checksum in a text** | Nothing new in the format, and older programs can edit. But a server would have to know all conventions to tell what it can remove, and it would be wrong about one that it doesn't know. |
| **Always an address, with a checksum if somebody wants one** | One kind less. But then it isn't clear who looks after the file, and two people who add `photo.jpg` overwrite each other. |
| **A document of its own for each file,** as a [source](sp17-references.md) | Works today. But each has an id, a history and a connection. Good for a picture that several people draw. |
| **Loading only a part of the document** | It would help large tables as well, but needs a new kind of document on the server. And everything would still be in one file. |
| **Encrypted contents,** which the server can't read | Possible later, since the server only needs the checksum |

## What it costs

- A value in all five libraries. Nothing in it is serial.
- HTTP in `binc-server`, with rights, limits and removing. That is most of the work.
- In `binc-repo` and `BincSync`: a store on this computer, sending and loading in the background, and events for what has arrived.
- Every application has to show what is missing or still loading.

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Two kinds: exactly these contents with a checksum, and whatever is at an address? | **Yes.** What a program adds is of the first kind, and changing it on purpose is an edit. |
| 2 | No number for the format? | **Yes.** The name and the contents say it. |
| 3 | A folder next to the document, `plan.binc.files`, here and on the server? | **Yes.** The server then never has to count what is used where. |
| 4 | Are files kept as long as the history has them? | **Yes,** and removed with it |
| 5 | HTTP for the contents? | **Yes.** `binc+tcp://` then has no files. |
| 6 | Should the server also have files that don't belong to a document? | **Afterwards,** as a step of its own |

## Changes

- 2027-01-01: The first draft was about media only, had a number for the format, and always a checksum. The spec owner doubted all three, and asked what happens if a file is changed on purpose, and that `binc-server` manages the files.
