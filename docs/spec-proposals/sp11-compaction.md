# SP11: Compaction

Status: **accepted** by the spec owner on 2026-12-22, and implemented in binc-rs. Part of the [draft of v2](binc-v2.md).
Format change: none. One new rule for clients of the live sync protocol. What was added or changed while it was built is
[listed below](#changed-while-it-was-built).

## Problem

A file keeps everything that was ever in it. For text that hardly matters, but every new version of a picture and every
brush stroke stays in the file forever. There is also no way to really delete something.

## Proposal

Compaction removes the history before a point, the **new beginning**, and keeps the history after it. It is a process that a
program can do, and not an operation: the result is an ordinary file that any reader can open.

### Choosing the new beginning

It is a revision between two transactions. Usually it is given as an age, such as "keep one year". The new beginning is then
right before the first transaction that is younger than that. A transaction without a time may be as new as the next one that has
one, so it is kept if that is. If no transaction has a time, nothing is removed. A snapshot (SP13) is another good choice, such as "keep everything since version 2". The new beginning is then right after
it. "Keep nothing" is possible as well.

### Writing the file

1. The file header.
2. The state at the new beginning, as operations in this order:
   1. All names of types, attributes and tags, by id.
   2. If the highest node id that was ever used belongs to a node that is gone: `Add Node` with that id, and `Remove Node`.
   3. The nodes, each parent before its children, and children in their order. For each one `Add Node`, then the name, the
      attributes and the tags, by id. The root has no `Add Node`, and gets a `Set Type` if it has a type.
   4. The comments, see [SP14](sp14-comments.md#compaction).
3. All operations after the new beginning, byte for byte, except `Checkpoint` (SP12), because the hashes are different. New ones are written instead.

The operations of step 2 are a transaction, with a new id, the time of the last removed transaction, no author, and a message
such as "Earlier history was removed". So the history shows where it starts. Large documents need several transactions of about 1 MB, with
checkpoints between them, so that they can be read in parallel (SP12). A large array is written as `Set Array` with zeros and an
`Update Array` for each part.

**Why step 2.2:** a new node gets the id after the highest one that was ever used (SP5). Without this step, that id could
be used twice. A change that somebody made offline could then end up in another node.

The new file replaces the old one in one step, by renaming it. A crash leaves the old one or the new one.

### When it is not possible

- The document has an operation that the program doesn't know, or a known one with fields that it doesn't know (SP3), before or after the
  new beginning. The effect of one before it would be lost, and one after it may need something that is left out.
- The file is damaged. Repair it first.

### What is lost

Who changed what and when before the new beginning, the snapshots from that time, going back to it, and the old checkpoints. The
program should say so before it does it, and an application should never do it by itself unless somebody has set it up.

It also deletes: what was removed from the document before the new beginning is really gone from the file, unless the history that is
kept still needs it, such as a comment that is restored there. Backups and copies still have it.

## Shared documents

The document keeps its `binc.id`, since it is still the same document. Revisions and hashes are different.

### On the server

Only the server can do it. It closes the connections of all clients that have the document open, replaces the file, and
opens it again. The protocol has the same rule for when writing fails.

### Clients

What happens is in the protocol already:

1. The client connects again and opens the document with its last revision and hash. They don't match, so it gets
   everything from the start.
2. It keeps its changes that were not sent, and what the user sees, until it has everything.
3. It looks for the point that it knew in what it has received: the revision with its last hash, or else the last transaction that
   it had. What comes after that is new to it. So it knows which elements of arrays others have moved, and can still
   send its changes to the others.
4. It sends its changes. They still fit, because all ids are the same.

So clients that are connected, or were offline, lose nothing. They only have to load the
whole document again.

### The new rule: changes with an unknown answer

If the connection is lost after a change was sent, the client doesn't know if it was stored. Normally it finds out when it
gets what is new: its change is there, with its transaction id, or it isn't, and is sent again. If its change was
stored and then compacted away, it is not there either. Sending it again would do it twice.

> When the server starts from revision 0 although the client had a later one, the point that the client knew is not in the
> history any more, and a change that was already sent doesn't come back, then the client doesn't send it again by itself. It keeps it,
> and asks the user.

If the point is still there, a change that doesn't come after it was not stored, and is sent again as always. So this only concerns changes
that were sent and never answered, by a client that then was away until everything that it knew was old. Changes made offline are sent as
always, but only once the user has decided, because they may build on the others. The same question is right after a
server was restored from an old backup.

A change that the user wants to send again gets a new transaction id. Otherwise the history could have the same id twice.
A client has to store which changes it has sent, and the point that it knew, also when the program ends.

## In binc-rs

- `binc compact <path> --keep <age>`, for files, which are locked meanwhile. It prints how much smaller the file gets, and
  asks before it does it. `--keep-since <snapshot>` keeps everything after a snapshot. In the API, it is `DocHandle::compact`.
- `binc-server --keep-history 1y`, for all documents on a server. It is off unless it is given. The server then looks once an hour, and when a
  document is opened. It waits until something is a quarter older than that, because everyone has to load the whole document again.
- **The server adds the time** to transactions that have none, if it removes history. Otherwise nobody would know how old they are.
- Undo in the history that is kept works as before, and stops at the beginning. The explorer shows where the history starts, and asks what
  to do with changes that have an unknown answer.

## Changed while it was built

The four decisions are as they were accepted. These details are new or different:

| Detail | Before | Now | Why |
|---|---|---|---|
| Transactions without a time | As old as the one before | As new as the next one that has a time | Keeps too much instead of too little |
| Unknown operations | Only in the part to remove, and only if they changed something | Anywhere, and also unknown fields | They may need what is left out |
| Comments | | Written after the nodes. Removed ones stay if later history needs them. | SP14 |
| Large documents | Can be split | Pieces of about 1 MB with checkpoints | Reading in parallel |
| The point that a client knew | | It looks for it in the new history | Changes in arrays stay possible, and the user is asked less often |
| Sending again | | With a new transaction id | An id must not be there twice |
| Times on the server | | It fills them in if it removes history | Ordinary edits have none |

## Alternatives considered

- **The server remembers the ids of all removed transactions,** instead of the new rule. Nobody is ever asked, but it takes 16
  bytes for each one, forever, and a second file next to the document that must not be lost.
- **A new id for the document.** Clients would then reject all their unsent changes, as for a document that was replaced.
- **An operation that marks the new beginning.** Tools could recognise it without reading the message. But nothing depends on
  it, and it would need an id from the informational range of SP8, which is on hold.
- **Merging edits inside the history,** such as many updates of one array. It saves more, but changes what the history says.

## Compatibility

v1 readers can read a compacted file as well as they could read it before.

## Evidence

A throwaway prototype in Python compacted 1,500 random documents of 60 operations at a random point, using the
[reference reader](../../conformance/README.md#the-reference-reader). The document was the same afterwards each time, and so was
the next node id. In 102 of them, the highest node was gone, so step 2.2 was needed.

In binc-rs, a property test compares random documents before and after. The simulator of the live sync protocol has servers that
remove history all the time, while clients lose connections, crash, and start again with older copies. In 10,000 runs, documents were compacted
10,551 times, and no change was lost or made twice without the user's decision. It found that changes that are sent again need a new id.
It also found an older mistake of binc-rs: after a crash, edits in arrays could be shown at a wrong position until the document was
open again. The test file is `extensions/compacted`.

## Decided

The spec owner accepted all four as suggested, on 2026-12-22.

1. **The process,** without new operations. Yes.
2. **The document keeps its id.** Yes.
3. **Ask the user** about changes with an unknown answer, instead of a list of removed transactions on the server. Yes.
4. **Off by default,** also on the server. Yes.
