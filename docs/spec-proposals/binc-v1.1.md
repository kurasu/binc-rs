# binc v1.1, draft

Started 2026-12-22. binc v1 is the published specification. Everything we add to it is collected here, as the draft of v1.1.
The spec owner decides what goes in, and how. This page is the overview; the details are in the proposals.

Until 2026-12-27, v1.1 was called v2, and [v1.2](binc-v1.2.md) was called v3. Older commits still say that. The [live sync protocol](live-sync-protocol.md) has version numbers of its own.

**The text of the specification** is drafted in [specification-v1.1.md](../specification-v1.1.md), without texts and without the protocol. [Questions about it](specification-questions.md) are for the spec owner.

## Principles

- **Performance is a high priority,** in the format and in the protocols. No hash or compression may force everything through one serial
  stream. Large data is packed in independent parts, so that several processor cores can work on it.
  [D12](../roadmap.md#6-design-decisions-binc-rs-and-framework) has the details.
- v1 is stable. Everything else is decided or proposed, and can change until v1.1 is published, by the spec owner's decision (SP9). Then existing files are converted.

## In the draft

| What | Proposal | Ids |
|---|---|---|
| Transactions, with author, time and message | [SP1](sp1-transactions.md) | 160 |
| Remove an attribute | [SP2](sp2-reversible-operations.md) | 10 |
| Fields added to an operation later | [SP3](sp3-operation-size.md) | |
| Document id | [SP4](sp4-identity-and-hash.md) | |
| Checkpoints, and the hash of the document | [SP12](sp12-checkpoints.md) | 161 |
| Snapshots, which mark versions of a document | [SP13](sp13-snapshots.md) | 162 |
| The version number in the file, which stays 1 | [SP20](sp20-file-version.md) | |
| What a program does with unknown operations: it ignores 160 to 191, and with all others, it opens the document read-only | [SP8](sp8-operation-ids.md) | |
| How ids are given out | [SP5](sp5-id-allocation.md) | |
| What each operation does, and when it is invalid | [SP6](sp6-apply-semantics.md) | |
| Document type | [SP7](sp7-document-type.md) | |
| Tags | [SP9](sp9-frozen-operations.md) | 20, 24, 25 |
| Numbers and UUIDs as attributes | [SP9](sp9-frozen-operations.md) | 66–68, 70–73, 75, 76, 78, 79 |
| Images and binary data as attributes, and arrays with any number of dimensions, where ranges are updated, and rows or columns inserted and removed. Integers with 24 bits, also unsigned ones. | [SP10](sp10-binary-and-arrays.md) | 69, 74, 80–84 |
| Times as attributes: moments, times on the clock with a time zone, days, and lengths | [SP16](sp16-times.md) | 85 |
| Other documents as sources, and references to nodes as attributes, in the same document and in sources | [SP17](sp17-references.md) | 33, 86 |
| Comments, with answers, next to the nodes | [SP14](sp14-comments.md) | 163–166 |
| The unit of an attribute with a number or an array, and exact numbers with digits behind the point | [SP21](sp21-units.md), [SP24](sp24-decimal.md) | 167 |
| Compaction: removing the history before some point, and keeping the rest | [SP11](sp11-compaction.md) | |
| Lists of documents on a server with their size, time, id and type | [SP15](sp15-document-lists.md) | |
| Moving and deleting documents on a server, with a trash | [SP18](sp18-move-and-delete.md) | |

All of them are decided and in use, but only v1 is stable until v1.1 is published (SP9).

**Not in v1.1:** texts that several people edit ([SP19](sp19-texts.md)). They take longer to decide, so the spec owner moved them to the [draft of v1.2](binc-v1.2.md) on 2026-12-27. Their ids, 87 to 90, are not used for anything else in v1.1.

**References to large media** outside of the document are for [v1.2](binc-v1.2.md#to-be-worked-out) as well, since 2026-12-27.

## To be decided

The [questions about the text of the specification](specification-questions.md) were decided on 2027-01-01. Nothing else has to be decided before v1.1 is published.

- **Ids for experiments** ([SP8](sp8-operation-ids.md)): whether 192 to 204 are set aside for that. It is on hold, and v1.1 doesn't need to wait for it.
