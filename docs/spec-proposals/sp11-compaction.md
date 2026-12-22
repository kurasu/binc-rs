# SP11: Compaction

Status: **draft**, 2026-12-22, for the spec owner to decide. Part of the [draft of v2](binc-v2.md), planned after
[SP10](sp10-binary-and-arrays.md). Format change: none. One new rule for clients of the live sync protocol. Nothing is implemented.

## Problem

A file keeps everything that was ever in it. For text that hardly matters, but every new version of a picture and every
brush stroke stays in the file forever. There is also no way to really delete something.

## Proposal

Compaction removes the history before a point, the **new beginning**, and keeps the history after it. It is a process that a
program can do, and not an operation: the result is an ordinary file that any reader can open.

### Choosing the new beginning

It is a revision between two transactions. Usually it is given as an age, such as "keep one year". The new beginning is then
right before the first transaction that is younger than that. Transactions without a time count as being as old as the one
before them. A snapshot (SP13) is another good choice, such as "keep everything since version 2". The new beginning is then right after
it. "Keep nothing" is possible as well.

### Writing the file

1. The file header.
2. The state at the new beginning, as operations in this order:
   1. All names of types, attributes and tags, by id.
   2. If the highest node id that was ever used belongs to a node that is gone: `Add Node` with that id, and `Remove Node`.
   3. The nodes, each parent before its children, and children in their order. For each one `Add Node`, then the name, the
      attributes and the tags, by id. The root has no `Add Node`, and gets a `Set Type` if it has a type.
3. All operations after the new beginning, byte for byte, except `Checkpoint` (SP12), because the hashes are different. New ones are written instead.

The operations of step 2 are a transaction, with a new id, the time of the last removed transaction, no author, and a message
such as "Earlier history was removed". So the history shows where it starts. If that would be larger than a message of the live
sync protocol, it can be split into several transactions.

**Why step 2.2:** a new node gets the id after the highest one that was ever used (SP5). Without this step, that id could
be used twice. A change that somebody made offline could then end up in another node.

The new file replaces the old one in one step, by renaming it. A crash leaves the old one or the new one.

### When it is not possible

- The part to remove has an unknown operation that may have changed the document. Its effect would be lost.
- The file is damaged. Repair it first.

### What is lost

Who changed what and when before the new beginning, the snapshots from that time, going back to it, and the old checkpoints. The
program should say so before it does it, and an application should never do it by itself unless somebody has set it up.

It also deletes: what was removed from the document before the new beginning is really gone from the file. Backups and
copies still have it.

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
3. It sends its changes. They still fit, because all ids are the same.

So clients that are connected, or were offline, lose nothing. They only have to load the
whole document again.

### The new rule: changes with an unknown answer

If the connection is lost after a change was sent, the client doesn't know if it was stored. Normally it finds out when it
gets what is new: its change is there, with its transaction id, or it isn't, and is sent again. If its change was
stored and then compacted away, it is not there either. Sending it again would do it twice.

> When the server starts from revision 0 although the client had a later one, and a change that was already sent doesn't come
> back, the client doesn't send it again by itself. It keeps it, and asks the user.

This only concerns changes that were sent and never answered, so it is rare. Changes made offline are sent as always. The same
question is right after a server was restored from an old backup. A client has to store which changes it has sent, also when the
program ends; `binc-repo` doesn't do that yet.

## In binc-rs, later

- `binc compact <path> --keep <age>`, for files, which are locked meanwhile. It prints how much smaller the file gets, and
  asks before it does it.
- For documents on a server: a setting of the server at first, such as `--keep-history 1y`, which is off unless it is given.
- Undo in the history that is kept works as before. The explorer shows where the history starts.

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
the next node id. In 102 of them, the highest node was gone, so step 2.2 was needed. What clients do was
read in the code of binc-rs, and not tried. The simulator has to cover it when this is built.

## To be decided

1. **The process,** without new operations. Suggested: yes.
2. **The document keeps its id.** Suggested: yes.
3. **Ask the user** about changes with an unknown answer, instead of a list of removed transactions on the server. Suggested: yes.
4. **Off by default,** also on the server. Suggested: yes.
