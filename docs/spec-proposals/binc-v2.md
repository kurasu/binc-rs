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

Wanted, and not designed yet: lists, arrays with any number of dimensions, binary data, images, and more. Ids 77 and 96–111 were
set aside for some of it in binc-rs, but nothing uses them, so they don't bind us.

What to look at first:

- **Edit a part or replace the whole?** A list that several people edit needs operations for one element, as nodes have. For
  a matrix or an image, replacing the whole value may be enough.
- **Size.** A file keeps every earlier value, so each new version of a large image is added to the file. The live sync
  protocol also limits the size of a message, and sends a document as a whole. Storing large data next to the
  journal, and referring to it by its hash, would avoid both, but then a document is no longer one file.
- **What the format has to know.** An image can be binary data with a media type. An array needs its element type and its
  dimensions, or no generic tool can show it.
- **Old readers** skip what they don't know, and don't change a document that has it.
