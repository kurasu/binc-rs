# Spec proposals

## Round 1

**All accepted by the spec owner on 2026-12-21,** with the recommendations as written. They are not in the
published specification yet; the spec owner updates that.
Written against [SPECIFICATION.md](https://github.com/kurasu/binc/blob/main/SPECIFICATION.md) at
`82c3cae`, and checked against the Java implementation and binc-rs.

### Decisions

| # | Proposal | Question | Decision | New bytes in files? |
|---|---|---|---|---|
| 1 | [SP6](sp6-apply-semantics.md) Apply semantics | Is a `Move Node` index counted before or after the node is removed? | After removal, as in Java | No |
| 2 | [SP6](sp6-apply-semantics.md) | Is an invalid operation an error, or silently adjusted? | Error | No |
| 3 | [SP8](sp8-operation-ids.md) Operation ids | How does a reader know if an unknown operation is safe to ignore? | An id range for informational operations. It was on hold until round 13. | No |
| 4 | [SP1](sp1-transactions.md) Transactions | How are operations grouped? | A header operation before the group | Yes, optional |
| 5 | [SP5](sp5-id-allocation.md) Id allocation | How do several clients create nodes without colliding? | The server assigns the ids; files stay contiguous | No |
| 6 | [SP4](sp4-identity-and-hash.md) Identity | How is a document identified, and drift detected? | A root attribute. The hash was replaced by SP12. | Yes, optional |
| 7 | [SP3](sp3-operation-size.md) Operation size | What if the size of a *known* operation doesn't match its fields? | Later fields: skip them, keep them when copying | No |
| 8 | [Live sync protocol](live-sync-protocol.md) | Is the outline the right shape to write out in full? | Yes; the full text is now a draft to decide on | No |

## Round 2

From phase 7. **All accepted by the spec owner on 2026-12-22,** and not in the published specification yet either.

| Proposal | Question | Decision |
|---|---|---|
| [SP2](sp2-reversible-operations.md) Reversible operations | Add `Remove Attribute` with id 10? | Yes |
| [SP2](sp2-reversible-operations.md) | Are tags a set, and do comments get ids? | Yes. Tags are a set now, and comments got ids in SP14. |
| [SP7](sp7-document-type.md) Document type | A root attribute `binc.type` with a URI, and no schema? | Yes |
| [Presence](live-sync-protocol.md#presence) | Add two messages to the live sync protocol? | Yes |

## Round 3

**Accepted by the spec owner on 2026-12-22:** [SP9](sp9-frozen-operations.md), the operations that are decided. Only v1 is stable. Everything beyond it
is now the [draft of binc v1.1](binc-v1.1.md), which also lists what is still to be decided, and the richer data types for later.

## Round 4

**Accepted by the spec owner on 2026-12-22:** [SP10](sp10-binary-and-arrays.md), images, binary data and arrays. Four details were chosen while
it was implemented, and confirmed on the same day. Int 24 got the id 74 then.

## Round 5

**Accepted by the spec owner on 2026-12-22,** from phase 9, which measured the [throughput](../throughput.md): [SP12](sp12-checkpoints.md), checkpoints in
the file, where the document hash starts again, instead of the chain of SP4. The live sync protocol has version 2 since then.

[SP13](sp13-snapshots.md), snapshots, which mark versions of a document, such as when it was saved. SP1 had replaced them with transactions without
edits, which was corrected.

## Round 6

**Accepted by the spec owner on 2026-12-22:** [SP14](sp14-comments.md), comments, with ids from 163 to 166. A program never removes operations that it doesn't know since then.

## Round 7

**Accepted by the spec owner on 2026-12-22:** [SP11](sp11-compaction.md), compaction, which removes old history from a file without a change to the format. Several details were
[added or changed](sp11-compaction.md#changed-while-it-was-built) while it was implemented.

## Round 8

**Accepted by the spec owner on 2026-12-22:** [SP15](sp15-document-lists.md), lists of documents with their size, time, id and type. Implemented.

## Round 9

**Accepted by the spec owner on 2026-12-23,** for the [conventions](../conventions.md): [SP16](sp16-times.md), an attribute type for times, with the id 85. Implemented. On the same day, SP7 was changed:
applications may edit what they know in the documents of others.

## Round 10

**Accepted by the spec owner on 2026-12-23,** also for the conventions: [SP17](sp17-references.md), documents that use the nodes of other documents: a list of sources, with the id 33, and an
attribute type for references, with the id 86. Implemented.

## Round 11

**Accepted by the spec owner on 2026-12-23:** [SP18](sp18-move-and-delete.md), moving, renaming and deleting documents on a server, with a trash. It only adds to the live sync protocol, and not to the format. Implemented, with
[four details changed](sp18-move-and-delete.md#changed-while-it-was-built).

## Round 12

[SP19](sp19-texts.md), texts with formats that several people edit at the same time, with the ids 87 to 90. Paragraphs are nodes. The spec owner answered the questions on 2026-12-26 and 2026-12-27, and then moved it to the
[draft of binc v1.2](binc-v1.2.md), because it takes longer to decide than v1.1 should wait. Implemented in binc-rs, where it still counts as a part of the v1.1 draft.

## Round 13

**Accepted by the spec owner on 2026-12-27:** [SP20](sp20-file-version.md), the version number in the file, which stays 1. With it, the rule of [SP8](sp8-operation-ids.md) for unknown operations: 160 to 191 can be ignored, and with
any other one, a program opens the document read-only. binc-rs already did both.

## Round 14

**Accepted by the spec owner on 2026-12-27:** [SP21](sp21-units.md), the unit of an attribute with a number or an array, as an operation of its own, with the id 167. It was in the draft of v1.2 until [round 16](#round-16). Implemented in binc-rs and the other four libraries, with [two rules changed](sp21-units.md#changed-while-it-was-built).

The full text of the live sync protocol is accepted as well, with all of its [additions](live-sync-protocol.md#decisions), since 2027-01-01.

## Round 15

**Accepted by the spec owner on 2027-01-01,** both as additions to the live sync protocol that need no new version:

- [SP26](sp26-following.md), following a folder: the server tells what changes there. Built.
- [SP27](sp27-rights.md), rights for each folder, and names that belong to one person. Built. The right to only add things waits for SP28.

## Round 16

**Accepted by the spec owner on 2027-01-02:** [SP24](sp24-decimal.md), exact numbers, such as amounts of money. The unit has one more field that says how many digits are behind the point. With it, units ([SP21](sp21-units.md)) moved from v1.2 to [v1.1](binc-v1.1.md), so that every program that knows the one also knows the other.

## To be decided

Written on 2027-01-01, and nothing of it is built. Each has its questions at the end.

| Proposal | What | For |
|---|---|---|
| [SP22](sp22-files.md) | Files next to a document | v1.2 |
| [SP23](sp23-marks.md) | Marks on ranges of a text | v1.2 |
| [SP25](sp25-conditions.md) | Conditions on a change | version 3 of the live sync protocol |
| [SP28](sp28-own-nodes.md) | Only changing what one has added oneself | the right `add` of SP27. Where it should be stored whose node it is: [a comparison](sp28-comparison.md). |

## What changed from the roadmap

Checking the ideas against the published spec and the Java code changed three of them:

- **Id leases are dropped.** The spec says node ids shouldn't be sparse, so that a reader can use a flat
  vector. Leases would have broken that. SP5 now needs no format change at all.
- **Transactions use a header, not a wrapper.** A v1 reader skips a wrapper it doesn't know, together
  with the edits inside it. It can skip a header and still read every edit.
- **Indexes are not clamped in files.** Both implementations fail on an index out of range, so a
  clamped file could not be read by today's readers. The server corrects the index before storing it.

## Evidence

The combination of SP1, SP4, SP5 and SP6 with the protocol's submit and reconnect rules was tried in a
throwaway Python prototype of about 200 lines. It ran 400 random sessions with 5 clients, conflicting
edits and lost replies. Every run ended with all clients equal to the server, contiguous node ids, no
transaction applied twice, and a file that a v1 reader (one that skips the new header) reads as the
same tree. It did not cover real networking, crashes, or reordered messages; that is phase 4. The byte
examples in SP1 come from it, and are part of the [conformance suite](../../conformance/README.md).

## Corrections to the current spec text

Small things noticed on the way. The [draft of the specification of v1.1](../specification-v1.1.md) has all of them:

- Varint decoding table: `253` reads bytes 1–3, `254` bytes 1–4 and `255` bytes 1–8. The table counts
  one byte too many in each case.
- The encoding table's condition `< 205` is right, but its second row then subtracts 204, so the
  largest one-byte value and the offset are easy to confuse. An example (`205` is `cd 01`) would help.
- Byte order of the file version and of multi-byte varints (big-endian) is not stated.
- `Set Bool` doesn't say which byte means true. Suggested: write 1, read any non-zero value as true.
- `Add Node` gained a type field in v1 without a version change, so files written before that (such as
  `test-file.binc` in the Java repository) can no longer be read. After v1 leaves draft, a change like
  that should be a new operation or a new version.
