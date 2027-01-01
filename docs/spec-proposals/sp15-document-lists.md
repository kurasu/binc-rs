# SP15: Lists that say what is in them

Status: **accepted** by the spec owner on 2026-12-22. Part of the [draft of v1.1](binc-v1.1.md). Format change: none. Two optional fields
in the [live sync protocol](live-sync-protocol.md), without a new version of it. Implemented in `binc-server` and `binc-repo`.

## Problem

`Listing` has a name for each entry, and whether it is a directory. A program that shows the documents on a server can't
say how large they are, when they were changed, or what they are. The todo application can't show only its own notes. To find out, a
client would have to open every document, and receive all of it.

## Proposal

A client can ask for details, and the server then adds them to its answer.

### The request

`List` gets a varint at the end, which is the sum of the details that the client wants. If it is missing, there are none, as today.

| Number | Details |
|---|---|
| 1 | Size and time |
| 2 | Kind, document id and document type |
| 4 | [The last change](sp26-following.md#one-more-detail), since SP26 |

### The answer

`Listing` gets a varint at the end: the sum of the details that follow. The server leaves out those that it doesn't know. Then there is
a block for each of them, from the lowest number to the highest. A block has all entries, in the same order as before.

For 1, each entry has:

| Field | Meaning |
|---|---|
| varint size | In bytes. 0 for directories. |
| varint time | When the file was last changed, in milliseconds since 1970, or 0 if that is not known |

For 2, each entry has:

| Field | Meaning |
|---|---|
| varint kind | 0: not known, or a directory. 1: a binc document. 2: another file, which can't be opened. |
| bytes id | Only for kind 1: `binc.id` (SP4), or empty |
| string type | Only for kind 1: `binc.type` (SP7), or empty |

- The time is that of the file. Removing old history (SP11) changes it too, and so does copying the file. It is for people, and nothing may
  depend on it.
- The id and the type are those of the document as it is now, with everything that the server has accepted.
- Kind 1 means that the file starts like a binc document. It can still be damaged.
- The names in a list are visible to everybody who may use the server, and so are these details. Rights for each path, once there are any, have to cover both.

### Why like this

- **The client asks,** because the details of a large directory cost the server something, and most programs don't need them.
- **Old programs work as before.** An old server ignores the varint in `List`, and its answer has no details. An old client doesn't ask.
- **Blocks,** and not more fields in each entry, because an old client couldn't skip those. A later version can add 4, 8 and so on.

## What it costs

The id and the type can change with any operation, so the last one counts. But the server doesn't have to build the document for that. It goes from
operation to operation, which needs only their sizes (SP3), and looks at names of attributes and at attributes of the root.

Measured on a Mac, one core, with files that the system has in memory:

| | Size and time | Going through the operations | Reading the document |
|---|---|---|---|
| 1,000 documents with 100 items, 3 kB each | 0.7 ms | 13 ms | 41 ms |
| 1 document with 300,000 items, 12 MB | 0.001 ms | 2.4 ms | 133 ms (18 cores) |

Files that have to come from a disk first take as long as reading them. So a server should

- keep the results in memory, for as long as size and time of the file are the same,
- skip the contents of large operations, such as pictures, without reading them,
- and do this **outside of the thread that handles documents.** Otherwise a list of a large directory stops everybody. The answer has the request
  id, so it can come later.

Each file can be done by another core.

## Alternatives considered

- **A MIME type.** Every document on the server is a binc file, so it would be the same for all of them. What a document is, `binc.type` says already.
  It would only help for other files, which the server doesn't store. That can come with references to large media, see [binc v1.2](binc-v1.2.md#to-be-worked-out).
- **A title.** Useful in a list, but there is no attribute for it: some applications would use the name of the root, others none. `binc.title` could be
  proposed when an application needs it. It would be a new detail, 4.
- **An index in a file next to the documents.** It can be wrong after a crash, or when another program changes a document. Going through the operations is
  fast enough without one.
- **HTTP** next to the live sync protocol. That is still an [open question](../roadmap.md#11-open-questions-for-the-spec-owner), and would need its
  own login.
- **Only the documents of one type,** chosen by the server. It has to look at all of them anyway, and the client can leave out the others.

## Not part of it

- Following a directory, so that a client hears about new documents. A program can ask again.
- Lists in parts, for directories with very many files. 10,000 entries with all details are roughly 1 MB.
- Deleting, renaming, and making directories.

## In binc-rs

`Entry` has the details as `Option`s, and `Repo::list_with` asks for them. For local directories, the same function finds the same details, so
programs show both in the same way. `Summary` in `binc` goes through the operations, and `Summaries` remembers the results. The new
[command line](../cli.md) is the first that uses it.

`binc-server` makes at most 8 lists at a time in the background. If there are more, it makes them itself, so clients that ask for many have to wait, but
then so does everybody else.

The id is left out if `binc.id` isn't a UUID, and the type if it has more than about 2000 bytes.

## Example

A directory `old`, a document `a.binc` with 97 bytes, and a text file `b.txt` with 12 bytes. The files are from 2026-01-01T00:00:00Z.

```
02 05 00 03                             List, request 5: the top directory, with details 1 + 2
42 05 03                                Listing, for request 5: 3 entries
   01 03 6f 6c 64                       a directory, "old"
   00 06 61 2e 62 69 6e 63              a file, "a.binc"
   00 05 62 2e 74 78 74                 a file, "b.txt"
   03                                   details 1 + 2 follow
   00 00                                old: no size and time
   61 ff 00 00 01 9b 76 da a8 00        a.binc: 97 bytes, and the time
   0c ff 00 00 01 9b 76 da a8 00        b.txt: 12 bytes, and the time
   00                                   old: a directory has no kind
   01 10 01…01 05 75 72 6e 3a 78        a.binc: a document, its id with 16 bytes, and the type "urn:x"
   02                                   b.txt: another file
```

## Decided

The spec owner accepted all four as suggested, on 2026-12-22.

1. **Details that a client asks for,** as optional fields at the end of `List` and `Listing`. Yes.
2. **Which ones:** size, time, kind, id and type. All five.
3. **No MIME type,** until the server stores other files. Yes.
4. **A title.** Not now.
