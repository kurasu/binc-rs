# SP22: References to large media

Status: **proposal** of 2027-01-01, for the spec owner. For the [draft of v1.2](binc-v1.2.md). Nothing is built. Format change: one new operation. It also needs a second protocol, for files.

A document can have a picture, a video or a recording that is not in the document itself, but next to it.

## Problem

Everybody who opens a document gets all of it, with its history. Twenty photos in a text are 100 MB before anybody can read the first line, and each photo that was replaced stays in the history. That media are not embedded in such documents was decided on 2026-12-22. What a reference looks like is open.

An address as a text, such as `photos/harbor.jpg`, is not enough:

- **Nobody knows what has to be kept.** A server can't tell which files a document still uses, and a program that copies or moves a document leaves them behind.
- **The file can change or be another one,** and then an old version of the document shows a new picture.

## Proposal

### Set Media

One more type of attribute value. Its id changes what a node has, so it is one of those from 10 to 159, next to the other values.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | format, as in `Set Image`: 1 PNG, 2 JPEG, 3 GIF, 4 WebP, or 0 for anything else |
| 1+ | varint | size in bytes |
| 32 | bytes | BLAKE3 of the contents |

- **The hash is the name.** The contents for a hash never change, so an old version of the document always shows the right picture, every copy can be kept for ever, and the same picture is stored once. BLAKE3 is a tree, so a large file is hashed by all cores, and parts of it can be checked alone.
- **The size** lets a program ask before it loads 2 GB, and shows how far it is.
- **The document is valid without the contents.** A program shows a place for them, and says that they are missing. It never reports damage.
- **Nothing says where they are.** That depends on where the document is, and would be wrong after it was moved.
- **Names, media types, width and height** are attributes next to it, by convention, such as in [`binc.file`](../conventions/file.md). A text needs the width and height to leave room before a picture is there.
- **A small preview** is an ordinary image in another attribute, so it is there at once and without a connection.

About 40 bytes for each picture.

### Where the contents are

| The document is | The contents are |
|---|---|
| a file, `plan.binc` | in the folder `plan.binc.media`, each in a file that is named after its hash in hex |
| on a server | wherever the server wants: a folder, or the object storage of a cloud provider |

- **For files, the folder belongs to the document.** Whoever sends somebody the file has to send the folder as well. A program can offer to put everything into one file, with `Set Image` or `Set Binary` instead.
- **A program checks the hash** of what it has loaded before it shows it.

### Getting them from a server

**With HTTP, and not in the messages of the live sync protocol:**

```
GET  https://example.com/binc-media/team/plan.binc/<hash>
PUT  https://example.com/binc-media/team/plan.binc/<hash>
```

- A large video doesn't hold up the edits of others. Several files load at once, and a part of a video with `Range`.
- Web pages, caches and proxies can do it already. A server in a cloud can answer with a redirect to its storage, so the contents don't go through it.
- The token is the same as for the live sync protocol, in the header `Authorization`.
- **The path of the document is in the address,** because the right to read a document is the right to its media. A hash alone must not be enough: it would tell whether a server has some file, and give it to everybody who knows the hash.
- **`GET` only works if the document has the hash,** in its history or now. For others, the answer is the same as for a file that doesn't exist.
- The server computes the hash while it receives a file, and refuses a wrong one, and one that is too large.

This would also be the plain protocol for files that the roadmap asks about.

### In which order

1. The program stores the contents on this computer, and makes the edit. Both work without a connection.
2. With a connection, it sends the contents first, and then the edit. So others can load them as soon as they see them.
3. If it is the other way round, for example because a large file takes long, others see that it isn't there yet, and try again later.

### When contents are removed

- **A server keeps what any operation in the document still has,** also in the history, or undo and old versions would show nothing. [Removing old history](sp11-compaction.md) is what makes them go.
- What was sent without an edit that uses it goes after a day.
- Moving a document, deleting it and putting it back take the media along.

### Editing, undo and copies

- Setting another value replaces it, and the last one wins, as for an image. Undo sets the old one again.
- Copying a node to another document copies the reference, and the program has to copy the contents as well.

### In older programs

They don't know the operation, so they show the rest and open the document read-only ([SP8](sp8-operation-ids.md)).

**Could it be one that they may ignore,** like [units](sp21-units.md)? No: setting a value that they know removes the media for everybody else, without anybody noticing.

## Alternatives

| | Why not |
|---|---|
| **A convention, with the hash in a text** | Nothing new in the format, and older programs can edit. But a server would have to know all conventions to tell what it can remove, and it would be wrong about one that it doesn't know. |
| **An address** | It breaks when something is moved, and the contents can change. Something on the web is a [bookmark](../conventions/bookmark.md). |
| **A document of its own for each picture,** as a [source](sp17-references.md) | Works today. But each has an id, a history and a connection, and the contents can change. Good for a picture that several people draw. |
| **Loading only a part of the document** | It would help large tables as well, but needs a new kind of document on the server. And everything would still be in one file. |
| **Encrypted contents,** which the server can't read | Possible later, since the server only needs the hash |

## What it costs

- A value with 40 bytes in all five libraries. Nothing in it is serial.
- HTTP in `binc-server` for files, with rights, sizes and removing. That is most of the work.
- In `binc-repo` and `BincSync`: a store on this computer, sending and loading in the background, and events for what has arrived.
- Every application has to show what is missing or still loading.

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | An operation of its own, or a convention? | **An operation,** or no server can know what it may remove |
| 2 | Is the format a number, as in `Set Image`, with 0 for everything else? | **Yes.** A media type is a text next to it, where it is needed. |
| 3 | HTTP for the contents, or messages in the live sync protocol? | **HTTP.** `binc+tcp://` then has no media, unless it gets messages for it later. |
| 4 | A folder next to the file, `plan.binc.media`? | **Yes.** One folder for several documents would save space, but nobody would know what belongs to what. |
| 5 | Are media kept as long as the history has them? | **Yes,** and removed with it |
| 6 | Is a part of a large file checked as it arrives? | **Later.** BLAKE3 allows it, and nothing has to change for it. |
