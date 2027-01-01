# SP26: Following a folder

Status: **accepted** by the spec owner on 2027-01-01, with all recommendations. An addition to the [live sync protocol](live-sync-protocol.md), which needs no new version of it. Built on the same day, in the server, the client engine and `binc-repo`. Format change: **none.**

A client asks the server to tell it what changes in a folder, without opening the documents in it.

## Problem

A client hears about changes only in documents that it has open. For everything else, it has to ask again and again.

- **binc-chat has every channel open** to know what is unread, and asks for new channels every 20 seconds. 100 channels with 1,000 messages took 100 MB in server and client together. That is the limit of this design, and not the number of messages.
- **The explorers, the todo application and the calendar** show folders, and have to be told to look again.
- **A notification on a phone** needs somebody who notices, while the application doesn't run. That would be a service, which can't have every document open either.

## Proposal

### Messages

From the client:

| Type | Message | Fields | Reply |
|---|---|---|---|
| 10 | Follow | string path of a directory, empty for the top, bool whether also everything below it, varint [details](sp15-document-lists.md) that are wanted | Listing |
| 11 | Unfollow | varint request id of the `Follow` | Done |

From the server:

| Type | Message | Fields |
|---|---|---|
| 74 | Changed | varint request id of the `Follow`, varint count, then for each entry: bool whether it is gone, bool is a directory, string path. Then the details, as in `Listing`, of all that are not gone. |

- The `Listing` is the state at the start, and everything after it comes as `Changed`. Nothing is missed in between.
- **Paths are relative to the folder.** With everything below, they have several parts, such as `General/2027-01.binc`.
- `Changed` has what is new, what has other details now, and what is gone. A document that was moved is gone at one place, and new at the other.
- **The server collects.** It sends at most one `Changed` for a `Follow` in a second, with the last state of each entry. The first change after a quiet time is sent at once.
- If the folder doesn't exist, the `Listing` is empty, and the client hears about it once it does.
- `.trash` is never part of it, unless that is the folder that is followed.
- A connection can have at most 100 `Follow`s. More is an error, code 3.
- After a lost connection, a client follows again, and compares the new `Listing` with what it knows.
- While it was built, these details were added: what is gone comes first. A directory that is gone takes everything in it along. An empty path is the directory of the `Follow` itself.

### One more detail

Details 1 and 2 of SP15 say nothing about who has changed something. So there is a third, also for `List`:

| Number | Details |
|---|---|
| 4 | The last change |

| Field | Meaning |
|---|---|
| varint revision | The number of operations in the document. 0 for directories and other files. |
| string author | Only if that isn't 0: the author of the last transaction, or empty |
| varint time | Only if that isn't 0: the time of it, in milliseconds since 1970, or 0 |

Checkpoints and snapshots don't count as the last change.

**A program knows what is unread from that:** it remembers the revision up to which somebody has read, and there is something new if the revision is higher. To show how many messages, it opens the document, which only sends what is missing. If the revision is *lower*,
old history was removed, and the program opens it as well.

```
0a 06 04 63 68 61 74 01 04              Follow, request 6: "chat" with everything below, details 4
42 06 02                                Listing, for request 6: 2 entries
   01 07 47 65 6e 65 72 61 6c           a directory, "General"
   00 14 47 65 … 69 6e 63               a file, "General/2027-01.binc"
   04                                   details 4 follow
   00                                   General: a directory
   29 03 41 6e 6e ff 00 00 …            the file: revision 41, by "Ann", and the time
4a 00 06 01                             Changed, for request 6: 1 entry
   00 00 14 47 65 … 69 6e 63            not gone, a file, "General/2027-01.binc"
   04                                   details 4 follow
   2e 03 42 65 6e ff 00 00 …            revision 46, by "Ben", and the time
0b 07 06                                Unfollow, request 7: the one of request 6
```

## What it costs

- **For each change,** the server looks whether anybody follows the folder of the document, or one above it. That is one look for each part of the path, whatever the number of followers elsewhere.
- **For each follower,** one small message in a second at most, however fast somebody types.
- **At the start,** it is a list with details, which [was measured](sp15-document-lists.md#what-it-costs): 13 ms for 1,000 documents. Going through a large tree happens outside of the thread for documents, as for lists now. What changes meanwhile is sent after the list.
- The revision of a document that isn't open is counted while going through its operations, which happens for details 2 anyway.

**Measured on 2027-01-01,** with 1,000 programs that follow a folder with 10,000 documents and everything below it, while 250 changes come in each second. Server and programs were on the same computer with 18 cores:

| | Without followers | With 1,000 |
|---|---|---|
| Until a change is stored, median | 4.1 ms | 4.1 ms |
| The slowest of 100 | 8 ms | 32 ms |
| Until all 1,000 have heard of a change | | 0.15 s |
| The first lists for all 1,000, which ask at the same moment | | 16 s, so 16 ms for each |

`cargo test --release -p binc-server --test speed -- --ignored --nocapture followers` repeats it.

**Files that another program changes in the folder of the server** are not noticed. They aren't noticed in open documents either.

## With older programs

A server without it answers `Follow` with `Error` 5, as it does for all unknown messages. The client then asks with `List` from time to time, as today. An old client never follows, so it gets no `Changed`.

## Alternatives

| | Why not |
|---|---|
| **Asking with `List` in short intervals** | Works today, and is either late or a load for the server, and always a load for a phone |
| **Opening documents without their contents,** to only hear about changes | One request for each document, and nobody hears about new ones |
| **The changes themselves** for everything below a folder | That is opening all documents with one request. It could be added later, but what it saves is small, and the memory for the documents stays. |
| **The number of unread messages** from the server | It would have to know what a message is, and who has read what |
| **Notifications for phones in the protocol** | They only work through the services of Apple and Google, with keys of the application. A separate program can follow a folder and send them. |

## Questions for the spec owner

**All accepted on 2027-01-01.**

| # | Question | Decision |
|---|---|---|
| 1 | `Follow`, as an addition without a new version? | **Yes** |
| 2 | Also everything below a folder, with one request? | **Yes.** A chat is a folder with folders. |
| 3 | The last change as detail 4, with the author? | **Yes.** Without the author, one's own messages would look unread. |
| 4 | At most once in a second? | **Yes,** with the first one at once |
