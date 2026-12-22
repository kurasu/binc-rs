# binc v2, draft

Started 2026-12-22. binc v1 is the published specification. Everything we add to it is collected here, as the draft of v2.
The spec owner decides what goes in, and how. This page is the overview; the details are in the proposals.

## In the draft

| What | Proposal | Ids |
|---|---|---|
| Transactions, with author, time and message | [SP1](sp1-transactions.md) | 160 |
| Remove an attribute | [SP2](sp2-reversible-operations.md) | 10 |
| Fields added to an operation later | [SP3](sp3-operation-size.md) | |
| Document id, hash and checksum | [SP4](sp4-identity-and-hash.md) | 161 |
| How ids are given out | [SP5](sp5-id-allocation.md) | |
| What each operation does, and when it is invalid | [SP6](sp6-apply-semantics.md) | |
| Document type | [SP7](sp7-document-type.md) | |
| Tags | [SP9](sp9-frozen-operations.md) | 20, 24, 25 |
| Numbers and UUIDs as attributes | [SP9](sp9-frozen-operations.md) | 66–68, 70–73, 75, 76, 78, 79 |

The operations with ids are frozen, like those of v1 (SP9): files that have them stay readable, whatever else v2 becomes.

## To be decided

- **The version number in the file.** Programs write 1 today. As long as v1 readers can skip everything new, it can stay 1, and
  they show what they know. With 2, they refuse the file. This has to be decided before v2 is published.
- **Id ranges** ([SP8](sp8-operation-ids.md)). On hold. binc-rs works as SP8 describes, but only 160 and 161 are settled.
- **Comments** with ids, as outlined in SP2.
- **24-bit integers.** Left out for now. If v2 wants them, they get new ids and no length in front.

## Later: richer data

Wanted: lists, arrays with any number of dimensions, binary data, images, and more. The direction below is from the spec owner
(2026-12-22). The operations are not designed yet. Ids 77 and 96–111 were set aside for some of it in binc-rs, but nothing uses
them, so they don't bind us.

**A document stays one file.** How data is stored depends on what it is for:

| Use | Stored as | Edited by |
|---|---|---|
| Something whole, such as the picture of a person | Binary data in a compressed format, such as PNG or JPEG, with its media type | Replacing it |
| Something that is worked on, such as the pixels in an image editor | An array with an element type and dimensions | Updating a range of it |

A range update has the start and the size in each dimension, and the new elements. That makes edits small, and they can be undone
like any other: from the history in a file, or in a shared document by a range update with the old elements. A brush stroke
of many updates is one transaction. A large array can also be sent in parts, as several updates, although the live sync
protocol limits the size of a message.

To be designed:

- The element types, and whether the elements of an update are compressed.
- Changing the size of an array.
- Two people updating the same range. Suggested: the later one wins, for each element.
- Lists. Inserting an element moves those after it, so an index can be wrong when others edit at the same time. Nodes have
  the same problem, which places solve in the live sync protocol.

## Later: compaction

A file keeps every earlier value, so it only grows. Compaction removes the history before some point, for example what is
older than a year:

1. Replay up to the new beginning, which is between two transactions.
2. Write that state as plain operations, in a single transaction, so that it is there as a whole or not at all.
3. Add the transactions after it, unchanged.

**This needs no new operations,** and any reader can read the result. What is lost is who changed what before that point, and
going back to it. Things to take care of:

- **Ids stay the same,** since the kept history uses them. New nodes get the id after the highest one *ever* used (SP5). If that
  node was removed before the new beginning, the plain state doesn't show it, and its id would be used again. The new beginning can
  add a node with that id and remove it.
- **Hashes and revisions change.** Checksums in the kept history (SP4) have to be left out or computed again.
- **Unknown operations** that may have changed the document can't be replayed. A document that has them before the new
  beginning can't be compacted by that program.

Clients of a server get the document again, but don't lose their work. If it keeps its `binc.id`, their hash doesn't match, the
server sends everything from the start, and changes that were not sent yet are kept. The protocol has this rule already
([opening a document](live-sync-protocol.md#opening-a-document)). Clients that are connected have to be disconnected first, or told.
One case needs a rule:

- A client sent a change, and lost the connection before the reply. It recognises its change by the transaction id when it gets
  it back. If that transaction was compacted away in the meantime, the client sends the change again, and it is applied twice.
  Keeping recent history makes this unlikely, but not impossible for a computer that was off for a long time. The server
  could remember the ids of the transactions that it removed.
