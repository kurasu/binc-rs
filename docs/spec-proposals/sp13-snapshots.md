# SP13: Snapshots

Status: **accepted** by the spec owner on 2026-12-22, and implemented in binc-rs. Part of the [draft of v1.1](binc-v1.1.md).
Format change: one optional informational operation.

## Problem

A person thinks in versions: the one that was saved yesterday, or the one that was sent to the customer. The journal has every state, but it has
transactions, and there can be thousands of them between two versions.

binc-rs had an operation `Snapshot` for that, with the id 16. SP1 replaced it with a transaction without edits, a label. That was a mistake:

- A program can't tell a version from a transaction that happened to have no edits.
- Undo treated it like an edit, and an edit after an undo removed it from the file.

Three things look similar, but have different purposes:

| | Says | Written by | Changes the document |
|---|---|---|---|
| `Transaction` (160) | These edits belong together | The program, for each change | Yes, with its edits |
| `Checkpoint` (161) | The bytes up to here are right | Whoever writes the file, by size | No |
| `Snapshot` (162) | Somebody may want to come back to this | The application or a person | No |

## Proposal

### The operation

`Snapshot`, with the id 162. It has the fields of a transaction (SP1), without the number of operations:

| Bytes | Type | Description |
|---|---|---|
| 1+ | bytes (varint length + data) | id: 16 random bytes, or empty |
| 1+ | varint | time in milliseconds since 1970-01-01 UTC, or 0 if unknown |
| 1+ | string | author, may be empty |
| 1+ | string | message, may be empty |

It marks the document as it is after everything before it. The message is the name of that version. An ordinary save has none.

- It is only a mark. It doesn't contain the document, because the journal can recreate it.
- It is informational: a reader can skip it. It is an operation like any other, so it counts as a revision.
- It is only allowed between transactions. One inside a transaction makes that transaction invalid.
- An id with another size than 0 or 16 bytes is invalid.

A transaction without edits is still valid. It has no special meaning any more.

### When to write one

The application decides. Suggested for files: when the user saves, but only if something has changed since the last snapshot. That adds about 30 bytes
each time.

### Undo

- Undo skips snapshots, since they are not changes.
- **It never removes one,** nor anything before it. What came after the last snapshot can be removed from the file, as before. To undo something
  from before it, a program adds edits that reverse it, as it always does in shared documents. So every version stays available.
- Names of types, attributes and tags that were defined before a snapshot stay defined, because no operation removes them.

This is a rule for programs that edit. A file doesn't show whether they follow it.

### Shared documents

Nobody saves there, so a snapshot is something that a person adds on purpose. The [live sync protocol](live-sync-protocol.md) doesn't
need a new message. A client puts a `Snapshot` into a `Submit` like a transaction:

- It needs an id, by which the client recognises it when it comes back.
- The server decides where it goes in the order of all changes, so changes by others may be in it that its author had not seen yet.
- For somebody who has logged in, the server sets the author, as for transactions.
- A client can't send one to a server that doesn't have 162 in its list of operations.

### Compaction

A snapshot is a natural new beginning for [SP11](sp11-compaction.md), such as "keep everything since version 2". Snapshots after the new beginning stay.
Those before it are removed with the rest of the history.

## Compatibility

- v1 readers skip the operation. So do programs that follow SP8.
- The id 16 is free. No real programs have written it, so nothing has to be converted. binc-rs treats it like any unknown operation, and only its
  command `binc repair` still converts it.

## Test vector

After adding node 1, a snapshot "v1" by "ann" at 2026-01-01T00:00:00Z, and one without any information:

| Bytes | Operation |
|---|---|
| `fe 04 01 00 00 00` | add node 1 to the root at 0 |
| `5d 21 10 000102030405060708090a0b0c0d0e0f ff0000019b76daa800 03 616e6e 02 7631` | snapshot |
| `5d 04 00 00 00 00` | snapshot |

This is revision 3. More are in the [conformance suite](../../conformance/README.md): `extensions/snapshots`, `snapshot-in-transaction` and `snapshot-id-size`,
and for the protocol `edit.exchange` and `submit-malformed.exchange`.
