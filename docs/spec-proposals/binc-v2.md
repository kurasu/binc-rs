# binc v2, draft

Started 2026-12-22. binc v1 is the published specification. Everything we add to it is collected here, as the draft of v2.
The spec owner decides what goes in, and how. This page is the overview; the details are in the proposals.

## Principles

- **Performance is a high priority,** in the format and in the protocols. No hash or compression may force everything through one serial
  stream. Large data is packed in independent parts, so that several processor cores can work on it.
  [D12](../roadmap.md#6-design-decisions-binc-rs-and-framework) has the details.
- Files stay readable: what is frozen never changes (SP9).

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
| Images and binary data as attributes, and arrays with any number of dimensions, where ranges are updated, and rows or columns inserted and removed. Integers with 24 bits. | [SP10](sp10-binary-and-arrays.md) | 80–85 |

The operations with ids, except 80–85, are frozen, like those of v1 (SP9): files that have them stay readable, whatever else v2 becomes.

## To be decided

- **The version number in the file.** Programs write 1 today. As long as v1 readers can skip everything new, it can stay 1, and
  they show what they know. With 2, they refuse the file. This has to be decided before v2 is published.
- **Id ranges** ([SP8](sp8-operation-ids.md)). On hold. binc-rs works as SP8 describes, but only 160 and 161 are settled.
- **Freezing 80–85.** They are accepted and in use, but could still change until they are declared frozen. The [measurements](../throughput.md) of phase 9 found no reason to change them, so they can be frozen.
- **Comments** with ids, as outlined in SP2.
- **References to large media** outside of the document, for applications that don't want them in the file. That they are not embedded there was decided on 2026-12-22.
  Still open: what a reference looks like. It should have a hash of the contents.
- **The document hash** (SP4) is a serial chain, against the principle above. [SP12](sp12-checkpoints.md) proposes checkpoints, where it starts again.

## Proposed

Drafts to decide on:

| What | Proposal | New ids |
|---|---|---|
| **Checkpoints,** where the document hash starts again, instead of the chain of SP4. Best decided before v2 is published. | [SP12](sp12-checkpoints.md) | 162 |
| **Compaction,** later. Removes the history before some point, and keeps the rest. | [SP11](sp11-compaction.md) | None |
