# Only the tail of a chat

Status: **a contemplation** of 2027-01-01, which the spec owner asked for. **Nothing here is decided or built,** and nothing was changed in the format, the protocol, the crates or the chat. The [questions](#questions-for-the-spec-owner) are at the end.

**Recommendation: keep splitting a channel into documents, but cut by size instead of by month, and write that down as a convention.** Then the last document *is* the tail, and nothing in the format or the protocol changes. Put photos outside of the documents ([SP22](spec-proposals/sp22-large-media.md)), because they are what really makes a channel slow to open. Later, and for long texts rather than for chats, let `Open` send the state instead of the history, in a form that can also send a part of a document. Never make files that are read from their end, and never add a second kind of thing next to documents.

The main reason: **even if a client could open a part of a document, the server would still have all of it.** A channel with a million messages takes 1.7 GB of memory there. So a chat that goes on for years has to be split in any case, and once it is split, the tail is solved as well.

## What "tail" has to mean

| The user | Needs | With a document for each part of the channel |
|---|---|---|
| opens a channel | The last 50 messages, with their reactions, files and answers | The last document, and the one before if that has fewer |
| sees an answer to an old message | A line of that message | Is in the reference already, as its name ([SP17](spec-proposals/sp17-references.md)). If the old message was edited, the line is the old one. |
| scrolls back | The messages before | The document before |
| jumps to an old message | That one, and some around it | Its document. Those in between can wait, if the list can show a gap. |
| wants to know what is unread | Whether something is new, and how many | [`Follow`](spec-proposals/sp26-following.md) for the first, the last document for the second |
| searches | Everything | Everything, see [below](#what-none-of-this-solves) |
| has no connection | What was there before, and a place for new messages | The stored copies, and the last document |
| gets a reaction to an old message | Nothing, unless it is on the screen | It goes to the old document. Who doesn't have that open doesn't hear of it, and doesn't miss it. |
| undoes something | The old value, and whether others have changed it since | Undo of that document, as today |

Only the first row has to be fast. But **the others decide what is possible,** because a tail that can't be edited, or that is wrong after an old message changes, is only a picture.

## Two different problems

- **The history** has operations that don't matter any more, such as the first version of an edited message. [Compaction](spec-proposals/sp11-compaction.md) removes it.
- **The state** is what is there now. In a chat, that is every message. Nothing can remove it, apart from deleting messages.

"A forever-history that isn't built to tail" is both. For a chat, the history is the smaller part: of 1.80 MB for 10,000 messages, **1.30 MB are state.** Most of the rest are the headers of the transactions, with their ids, times and authors. A typed text is the opposite: its history can be [15 times as large](text-and-tables.md#the-history-that-typing-makes) as its state.

## What was measured

On a Mac with 18 cores, with a throwaway program on `binc` at `362c038`. Each message has 78 characters, a `from` and a `sent`, and is a transaction with id, time and author. Every fifth has a reaction, every fiftieth was edited. 95 % of those changes are on one of the last 50 messages, and the rest anywhere, which is a guess.

| Messages in one document | 1,000 | 10,000 | 100,000 | 1,000,000 |
|---|---|---|---|---|
| File | 0.18 MB | 1.8 MB | 18.4 MB | 185 MB |
| The same without history | 0.13 MB | 1.3 MB | 13.4 MB | 135 MB |
| **Open the file, Rust** | 1.2 ms | 10 ms | 95 ms | 0.94 s |
| Open the file, Swift | 0.8 ms | 9 ms | 87 ms | 0.94 s |
| Open it without history, Rust | 0.7 ms | 8 ms | 74 ms | 0.74 s |
| Memory in Rust, with the history | 1.7 MB | 17 MB | 170 MB | 1.7 GB |
| Open it on a server on the same computer | 9 ms | 51 ms | 0.34 s | 3.2 s |
| Time for the bytes at 50 Mbit/s (calculated) | 0.03 s | 0.3 s | 3 s | 30 s |
| **One more message arrives,** in the client (`Replica`) | 0.1 ms | 0.9 ms | 11 ms | 129 ms |

| | |
|---|---|
| The last 50 messages with everything that they need, as a document of their own | 6.7 kB |
| To make that from an open document, and to open it | 0.06 ms and 0.03 ms, for every size above |
| To make the state of 100,000 messages without the history | 0.28 s |
| A million messages in 100 documents: read all of them and look for a word in every text | **0.12 s,** on all cores |

- **Up to 10,000 messages, nothing is wrong.** Reading takes 10 ms, and the network a third of a second, once for each computer. After that, only what is new is sent, because clients keep a copy.
- **At 100,000, it is the network, the memory and every new message.** For each change by others, the client copies all nodes. That is the code and not the design (D7 in the [roadmap](roadmap.md#6-design-decisions-binc-rs-and-framework)), but it hurts all day, and not only when the channel is opened.
- **A million messages in 100 documents are read in an eighth of the time of one document,** because documents don't depend on each other. Splitting is also what several cores like best.
- Photos aren't in these numbers. The chat allows 1 MB for each file. **A hundred photos in a month are up to 100 MB for everybody who opens it:** more than half a million messages.

## The alternatives

### 1. A document for each part of the channel, as now

binc-chat has `channels/<name>/<YYYY-MM>.binc`. This works, and has four weaknesses:

- **On the first of a month, a channel looks empty.** There is one message, and a link "Load December". A quiet channel looks like that all year. Discord has [the same problem](https://discord.com/blog/how-discord-stores-billions-of-messages) with its parts of ten days, and goes on with older ones until there are enough messages.
- **A month is no size.** One has 20 messages, and another one 50,000 or 100 MB of photos.
- **Jumping to an old message loads every month in between.**
- **The link `next` is set in the old document** by whoever makes the new one. With the right `add` of [SP28](spec-proposals/sp28-own-nodes.md), nobody could.

**All four are rules for applications, and no change in binc:**

- **A new part begins when the last one has 1 MB,** and not with a month. That is about 5,500 messages, or a few photos. A quiet channel then has one document for years.
- **Its name is the day on which it begins,** such as `2027-01-15.binc`, in UTC. A second one on that day is `2027-01-15-02.binc`. Without the ending, names are in the right order, also after the old `2026-12.binc`. Two people who make the same part at once collide, and the second one uses that of the first, as today.
- **It has an attribute `previous`,** a reference to the root of the part before, which is a source (SP17). Whoever makes the part sets it, and nothing in the old one changes. So generic tools can go back through a chat, and a folder that is moved keeps its links. Which part is the last one, `Follow` and lists say.
- **An application shows at least 50 messages,** and opens earlier parts by itself until it has them.
- **A message is never moved.** Answers go to the last part. Reactions and edits go to where the message is.
- Without a connection, messages go into the last part that is known, also if it is full.

| | |
|---|---|
| The user notices | That a channel always shows something. While jumping far back, a gap in the list. |
| Format, protocol, server | Nothing. `Follow` exists since today. |
| Rust and Swift libraries | Nothing at first. Later perhaps one type for "a series of documents", if a second application needs it. |
| Gets harder | The application has a list out of several documents. The chat has that already. An edit can't touch two parts in one transaction, and a chat has no such edit. |
| Work | Small: two files in the chat, and a page in `docs/conventions` |
| Helps others | Logs, measurements, diaries, old years of a calendar. Not a long text or a sheet, where one thing would be cut. |

### 2. The state instead of the history

`Open` could say "I only need what is there now". The server answers with the state at a revision, as compaction writes it, and with everything after that as always. The history stays on the server for those who want it. This is open in the [protocol](spec-proposals/live-sync-protocol.md#not-covered-yet) since the beginning.

- **It works without changing what is valid.** The state is a few ordinary transactions. The client remembers revision and hash as the server said them, and sends them the next time. It doesn't have to compute the hash since [SP12](spec-proposals/sp12-checkpoints.md).
- **For a chat, it saves 28 % of the bytes** and a quarter of the time. For a text, up to 93 % of the bytes.
- **Who wrote a message is then only in `from`,** since the history had the name that the server had checked. For a chat with logins, that is a step back. SP28 has the same problem after compaction.
- It costs the server 0.28 s for 100,000 messages. So it must happen outside of its thread for documents, and be kept for the next one who asks. It can be written in pieces of 1 MB, so nothing is serial.

| | |
|---|---|
| The user notices | Faster first opening of texts that were typed. The history says "not loaded", and has to be asked for. |
| Format | Nothing |
| Protocol and server | A field at the end of `Open` and `Opened`. An old server ignores it and sends everything. The server needs a cache for states. |
| Rust and Swift | `Document` and its counterpart get a first revision that isn't 0. Everything that compares revisions has to know that: history, timeline, arrays, `KnownPoint`. Stored copies too. |
| Gets harder | Two clients have the same document with different journals. "Save as" gives a file without history, and has to say so. |
| Work | Medium, like moving and deleting (SP18), and mostly tests |
| Helps others | **Texts most of all,** then sheets and paintings. Chats the least. |

### 3. A part of a document

The client asks for the last N children of a node. It gets these with everything below them, all names of types, attributes and tags, and the attributes of the root. When the user scrolls, it asks for more.

**What is easier than it looks:**

- **Ids stay real.** The specification doesn't require that they are contiguous, although it advises it. The 50 messages above were read by today's `Document::read` as a valid document, with ids near a million.
- **Adding and editing fit what `Submit` has today.** The server replaces aliases, and it computes the index from the [place](spec-proposals/live-sync-protocol.md#places), "last" or "after node 812". So a client doesn't have to know how many messages there are. (By reading the rules. It wasn't tried.)
- **References to nodes that aren't there are valid,** and have a name to show.
- **Undo** only needs the nodes that were changed here, and those are there.

**What is hard:**

| | |
|---|---|
| **The rule that a document is always valid** | A reaction to a message that the client doesn't have is invalid for it. So the server has to leave it out, and remember for each client which nodes it has. Today it sends everybody the same bytes. |
| **Indexes** | "At 99,950" means nothing if there are only 50. The client can't correct it alone, since it can't know when an earlier message is removed. So the server sends places here as well. |
| **Moving** | A node that moves from outside into the part has to arrive with everything that it has. One that moves out is gone for this client. |
| **The hash** | It stands for all operations, so a client with a part can't compute it. It can only trust the server and repeat its hash. It loses the check for its own mistakes. |
| **Coming back** | The same revision and hash work. But after compaction, the client can't look for the point that it knew ([SP11](spec-proposals/sp11-compaction.md#clients)), so it has to ask the user about unanswered changes more often. |
| **Copies on the computer** | A new kind of file, a part. It must never become a document by accident: whoever saves it or uploads it would replace 100,000 messages with 50, under the same `binc.id`. |
| **Everything that means "all"** | History, comparing, snapshots, search, export, "delete all", statistics. Each has to say that it doesn't know, or load the rest. |
| **Unknown operations** | The server can't tell which nodes they change. Then it has to send the whole document. |

And **it doesn't help the server,** which reads and keeps the whole document: 95 ms and 170 MB for 100,000 messages, if nobody has it open, before it can send 6.7 kB.

| | |
|---|---|
| The user notices | A very large document opens at once, wherever somebody wants to look. Search and history are missing until the rest is there. |
| Format | Nothing |
| Protocol | The field of 2 with a part: node, how many, before which child. A request for more. Changes with places instead of indexes. |
| Server | A set of nodes for each such client, and a filter for everything that is sent |
| Rust and Swift | A `Replica` that knows what it doesn't know, and an API in which every application has to ask "is this all?" |
| Gets harder | Everything above, and the simulation has to cover all of it with lost connections, crashes and compaction |
| Work | **Large:** the largest step since texts (SP19), in two languages |
| Helps others | A long text, a log, a sheet with very many rows. Not a calendar, which needs "all events in May", and the server doesn't know what an event is. |

**A small piece of it is cheap: a look without editing.** One request, "the last N children of this node", and one answer that is an ordinary small document. It has no channel, no changes, and nothing is stored. That is enough for a preview in a search result or in a notification. It doesn't touch `Replica`.

### 4. Reading the file from its end

A journal can't be read backwards, because the size of an operation comes before it. But checkpoints are places to start, and **they can be found without an index:** look for their two bytes from the end, and check that the next one has the hash of what is between them. A simple program did this with 2.5 MB at the end of both large files. In 60 to 80 ms, it had the last 10,000 messages.

What came out isn't a document:

- **No names.** Types and attributes are defined at the start of the file, so the first piece has to be read as well. And a name can be defined or changed anywhere in between.
- **Changes to messages that aren't there,** about 5 % of reactions and edits here. They can be ignored, if the program knows that this is a chat.
- **Nobody knows what is missing,** such as an attribute of the root that was set in the middle.

An index at the end would make it faster, but no more complete. A complete state inside of the file was [turned down before](operation-ideas.md#not-at-all), for a good reason: reading everything takes 95 ms for 100,000 messages. For local files, there is no problem to solve. For servers, the client has no file.

| | |
|---|---|
| The user notices | Nothing with files of a usual size |
| Format | Nothing with checkpoints as they are. An index would be one more operation, in the ids that can be ignored. |
| Protocol, server | Nothing. A server could start faster, but can't check a change to an old message with it. |
| Rust and Swift | A second way to read files, with results that are only right for some documents |
| Work | Small to begin with, and never finished |
| Helps others | Logs that only grow, and for those, `tail` on parts does the same |

### 5. A stream of messages next to documents

The server numbers messages, and clients ask for "the last 50" or "50 before number 812". This is C in the chat's own comparison (`docs/protocol.md` in binc-chat), and what Slack has. It scales the furthest.

**What is lost is nearly everything that makes this chat interesting:** typed data that every tool can read and change, references from and to other documents, reactions as nodes, writing without a connection, undo, the history, and the explorer and the command line as clients. Each has to be built again for the stream, or is missing. And files would be a third thing: local documents, documents on servers, and streams.

| | |
|---|---|
| The user notices | A chat that is fast with any size, and that other programs can't take part in |
| Format | Nothing, or a document that the server writes behind the stream |
| Protocol, server, Rust, Swift | A second protocol, with its own queue, rights, storage and tests |
| Work | **Large,** and it doesn't get smaller with time |
| Helps others | No |

### 6. Old messages move to an archive

The channel stays one document, and somebody moves what is older than a year into another one.

- **The server can't do it,** since it doesn't know what a message is, or whether an open question should stay.
- **References break.** A moved message gets a new id in the other document, and [SP17](spec-proposals/sp17-references.md#what-it-cant-do) can't follow that. An attribute with the old id would be a rule for each application.
- **Two documents can't change in one transaction.** After a crash, messages are there twice or not at all.
- **The channel only gets smaller after compaction,** and then everybody has to load it again. The author of each message, as the server wrote it, is gone.

It is alternative 1 with more work and worse results: **a message should be written where it stays.**

| | |
|---|---|
| The user notices | Broken answers, and a channel that loads again from time to time |
| Format, protocol, server | Nothing, or a server that knows chats |
| Work | Medium, mostly for what goes wrong |
| Helps others | "Archive" in a task list, as a thing that a person does on purpose |

### 7. Contents outside of the document

[SP22](spec-proposals/sp22-large-media.md): a photo is 40 bytes in the document, and a program loads it when it is on the screen. It isn't a tail, but **it can remove more bytes from a chat than all of the others together.** The user sees the messages first, and then the pictures, which is what every chat does. It needs one operation (for v1.2), HTTP in the server, and a store in both libraries. Texts, calendars and recipes need it as well.

## Compared

| | Opening 100,000 messages | Server memory for them | Format | Protocol | Can everything still be edited? | Work | Helps others |
|---|---|---|---|---|---|---|---|
| Today, one document | 18 MB | 170 MB | | | Yes | | |
| **1. Parts by size** | **1 to 2 MB** | 9 MB for each open part | Nothing | Nothing | Yes | **Small** | Logs, diaries |
| 2. State without history | 13 MB | 170 MB, and the state | Nothing | One field | Yes | Medium | **Texts,** sheets |
| 3. Part of a document | 7 kB | 170 MB, and a set for each client | Nothing | Several | Only what is there | Large | Long texts, sheets |
| 3a. A look without editing | 7 kB | 170 MB | Nothing | One request | No | Small | Previews |
| 4. From the end of the file | Local only: 2.5 MB | | Nothing, or an index | Nothing | No | Small, never finished | Logs |
| 5. A stream | 7 kB | Little | Nothing | A second one | Only through the stream | Large | No |
| 6. Archives | 1 MB, and all of it again after each time | Little | Nothing | Nothing | Yes, references break | Medium | No |
| 7. Photos outside | Without photos: as before | As before | One operation | HTTP | Yes | Medium to large | **All** |

All of them keep to the rule that nothing forces everything through one serial stream. 1 is the best there, because parts are independent, and 3 the worst, because the server makes other bytes for each client. None touches v1. Only 7 is for v1.2, and 1 doesn't depend on it.

## How others do it

| | |
|---|---|
| [Discord](https://discord.com/blog/how-discord-stores-billions-of-messages) | Messages of a channel are stored in parts of ten days, so that none gets larger than 100 MB |
| [Slack](https://docs.slack.dev/reference/methods/conversations.history) | Pages of a channel by time. The answers in a thread are [another request](https://docs.slack.dev/reference/methods/conversations.replies). |
| [Matrix](https://spec.matrix.org/latest/client-server-api/) | A client that comes back gets the newest events, the changes to the state of the room, and a token to ask for what is in the gap. So the state and the messages are two things there. |
| [Yjs](https://docs.yjs.dev/api/subdocuments) | Documents in documents, which are empty until somebody loads them. Each is a whole document. |
| [Automerge](https://automerge.org/docs/cookbook/modeling-data/) | Hundreds of documents are fine, and keeping thousands of very small ones in step costs too much. A document is for what a few people work on together. |
| [Event sourcing](https://event-driven.io/en/closing_the_books_in_practice/) | "Closing the books": a new stream for each period, such as a month in accounting, which begins with a summary of the last one. [Snapshots](https://www.kurrent.io/blog/snapshots-in-event-sourcing/) count as an optimization, for when short streams are not enough. |

- **Whoever stores something without an end splits it.** The services do it behind their API, and the libraries leave it to the application.
- **Neither of the two libraries describes how to open half a document.** They take documents whole, and advise how large to make them.
- Matrix can send a part because it is a protocol for messages, where the server knows what a reaction is.

## What none of this solves

- **Search through everything.** On one computer, 0.12 s for a million messages is fast enough, once all parts are there. Loading them is the cost. A search on the server, "which documents in this folder have this word in a text", would be useful for every application. It would be a proposal of its own.
- **A line of an old message that was edited since.** References only have the old one, until somebody opens the other document.

## Recommendation, in steps

**Now:**

1. **The chat cuts by size,** sets `previous`, opens earlier parts until it has 50 messages, and jumps to a part directly. It goes on reading months.
2. **A page in the conventions** about a series of documents, after the chat has tried it.
3. **The chat uses `Follow`,** so that it only has the channels open that somebody looks at.
4. **[SP22](spec-proposals/sp22-large-media.md) is decided.** Until then, photos count for the 1 MB of a part.

**Later, and not because of chats:**

5. **The state instead of the history** (2), as a proposal for the live sync protocol, when somebody writes long texts on a server. Its field in `Open` should be made so that a part (3) fits in later.
6. **A view that isn't a copy of all nodes** in `Replica`, for large documents that change all the time. That is code only.
7. **A look without editing** (3a), when notifications or a search on the server need it.
8. **A part that can be edited** (3), only if there is an application with a document that can't be split and is too large to load. That begins at about 100,000 nodes.

**Never:** files that are read from their end (4), a second protocol for messages (5), and moving messages (6).

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Is a chat a series of documents for good, and not one document with a tail? | **Yes.** The server needs it as much as the client. |
| 2 | Cut by size instead of by month? | **Yes,** at 1 MB. Only then is there a limit for what everybody loads. |
| 3 | `previous` in the new part, instead of `next` in the old one? | **Yes.** It is set once, by whoever makes the part, and works with the rights of SP27 and SP28. |
| 4 | Does the series become a convention, with `binc.previous`? | **Yes,** after the chat has used it for a while. Logs and diaries need the same. |
| 5 | Is SP22 next, before anything about the tail? | **Yes.** One photo can be as large as 5,500 messages. |
| 6 | Should `Open` offer the state instead of the history? | **Yes, as a proposal,** when a program for texts needs it. Keep the field open for parts. |
| 7 | Is a part of a document that can be edited a goal? | **Not now.** It is the largest of all changes, and no application needs it yet. |
| 8 | A search on the server over all documents in a folder? | **Think about it** separately, with SP27 in mind |

## What this is based on

The proposals, the code of `binc` and the server, the chat, and the program for the measurements, which isn't in the repository. Other work ran on the same Mac in between, so the times can be a bit too long. **Not tried:** parts by size in the chat, everything in 2 and 3 apart from making and reading a document with the last messages, a real network, photos, a phone, and the memory of a server with many people. The sizes of the work are estimates from comparing with what was built before.
