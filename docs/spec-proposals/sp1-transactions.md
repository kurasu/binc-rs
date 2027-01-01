# SP1: Transactions

Status: **accepted** 2026-12-21, part of the [draft of v1.1](binc-v1.1.md). Format change: one new, optional, informational operation. Depends on SP8.

## Problem

One user action often takes several operations: add a node, name it, set two attributes. The file
doesn't record that they belong together, so:
- after a crash in the middle of a write, half an action may be kept;
- undo and history can only step through single operations;
- there is no place for who made a change, when, or why.

## Proposal

### Transaction operation

Written **before** the operations it groups.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | number of operations that follow and belong to the transaction |
| 1+ | bytes (varint length + data) | transaction id: 16 random bytes, or empty |
| 1+ | varint | time in milliseconds since 1970-01-01 UTC, or 0 if unknown |
| 1+ | string | author, may be empty |
| 1+ | string | message, may be empty |

Operation ID: 160.

- The grouped operations are written as usual, right after it.
- A transaction can't contain another transaction operation.
- An operation outside any transaction is a transaction of its own. A v1 file is therefore valid as it is.
- If a file ends before all operations of a transaction, the transaction was not completely written.
  A reader ignores all of it, and a writer removes it before appending.
- A transaction is valid only if all its operations are (SP6).
- A count of 0 is allowed, and changes nothing. Until 2026-12-22, it was meant to label the current state. That is
  now an operation of its own, `Snapshot` ([SP13](sp13-snapshots.md)).

The transaction id lets a client recognise its own change after a lost connection, and never submit it
twice. More fields can be added at the end later (SP3).

### Revision

**Revision N** is the state after the first N operations in the file, counting transaction operations.
Revision 0 is the empty document. Protocols and tools only refer to revisions between transactions.

## Alternative considered

A wrapper operation that contains the grouped operations as its data. It is a little neater: the size
covers the whole group. But a v1 reader would skip the wrapper and **lose the edits inside**, and then
fail on later operations that need them. With a header, a v1 reader skips only the metadata.

## Compatibility

- v1 readers skip the header (the Java implementation does) and get the right tree. They don't discard
  an incomplete transaction at the end of a file.
- v1 writers can append to the file. Their operations are single transactions. They should not append
  after an incomplete transaction, which they can't see; that risk only exists after a crash.
- The header takes 7 bytes with all metadata left out, and 39 bytes in the example below.

## Test vector

Node 1, named "A", added by "ann" with the message "first" at 2026-01-01T00:00:00Z:

| Bytes | Operation |
|---|---|
| `5f 25 02 10 000102030405060708090a0b0c0d0e0f ff0000019b76daa800 03 616e6e 05 6669727374` | transaction of 2 operations |
| `fe 04 01 00 00 00` | add node 1 to the root at 0 |
| `f9 03 01 01 41` | name node 1 "A" |

This is revision 3. If the last operation is cut off, the document is empty (revision 0).

A transaction without operations, by "ann" with the message "v1": `5f 0a 00 00 00 03 616e6e 02 7631`.
