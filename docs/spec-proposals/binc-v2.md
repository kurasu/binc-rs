# binc v2, draft

Started 2026-12-22. binc v1 is the published specification. Everything we add to it is collected here, as the draft of v2.
The spec owner decides what goes in, and how. This page is the overview; the details are in the proposals.

## Principles

- **Performance is a high priority,** in the format and in the protocols. No hash or compression may force everything through one serial
  stream. Large data is packed in independent parts, so that several processor cores can work on it.
  [D12](../roadmap.md#6-design-decisions-binc-rs-and-framework) has the details.
- v1 is stable. Everything else is decided or proposed, and can change until v2 is published, by the spec owner's decision (SP9). Then existing files are converted.

## In the draft

| What | Proposal | Ids |
|---|---|---|
| Transactions, with author, time and message | [SP1](sp1-transactions.md) | 160 |
| Remove an attribute | [SP2](sp2-reversible-operations.md) | 10 |
| Fields added to an operation later | [SP3](sp3-operation-size.md) | |
| Document id | [SP4](sp4-identity-and-hash.md) | |
| Checkpoints, and the hash of the document | [SP12](sp12-checkpoints.md) | 161 |
| Snapshots, which mark versions of a document | [SP13](sp13-snapshots.md) | 162 |
| How ids are given out | [SP5](sp5-id-allocation.md) | |
| What each operation does, and when it is invalid | [SP6](sp6-apply-semantics.md) | |
| Document type | [SP7](sp7-document-type.md) | |
| Tags | [SP9](sp9-frozen-operations.md) | 20, 24, 25 |
| Numbers and UUIDs as attributes | [SP9](sp9-frozen-operations.md) | 66–68, 70–73, 75, 76, 78, 79 |
| Images and binary data as attributes, and arrays with any number of dimensions, where ranges are updated, and rows or columns inserted and removed. Integers with 24 bits. | [SP10](sp10-binary-and-arrays.md) | 74, 80–84 |
| Times as attributes: moments, times on the clock with a time zone, days, and lengths | [SP16](sp16-times.md) | 85 |
| Other documents as sources, and references to nodes as attributes, in the same document and in sources | [SP17](sp17-references.md) | 33, 86 |
| Texts with formats, and edits of ranges in texts, strings and names, which several people can make at the same time | [SP19](sp19-texts.md) | 87–90 |
| Comments, with answers, next to the nodes | [SP14](sp14-comments.md) | 163–166 |
| Compaction: removing the history before some point, and keeping the rest | [SP11](sp11-compaction.md) | |
| Lists of documents on a server with their size, time, id and type | [SP15](sp15-document-lists.md) | |
| Moving and deleting documents on a server, with a trash | [SP18](sp18-move-and-delete.md) | |

All of them are decided and in use, but only v1 is stable until v2 is published (SP9).

## To be decided

- **Details of texts** that were chosen while they were built, marked with † in [SP19](sp19-texts.md).
- **The version number in the file.** Programs write 1 today. As long as v1 readers can skip everything new, it can stay 1, and
  they show what they know. With 2, they refuse the file. This has to be decided before v2 is published.
- **Id ranges** ([SP8](sp8-operation-ids.md)). On hold. binc-rs works as SP8 describes, but only 160 to 166 are settled.
- **References to large media** outside of the document, for applications that don't want them in the file. That they are not embedded there was decided on 2026-12-22.
  Still open: what a reference looks like. It should have a hash of the contents.
