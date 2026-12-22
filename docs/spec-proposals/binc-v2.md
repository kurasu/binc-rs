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

## Proposed

Drafts to decide on, in the order in which they are planned:

| What | Proposal | New ids |
|---|---|---|
| **Images, binary data and arrays.** Something whole, such as the picture of a person, is stored as it is. Something that is worked on, such as the pixels in an image editor, is an array with any number of dimensions, where ranges are updated, and rows or columns inserted and removed. All of it is inside the file. | [SP10](sp10-binary-and-arrays.md) | 80–84 |
| **Compaction,** later. Removes the history before some point, and keeps the rest. | [SP11](sp11-compaction.md) | None |
