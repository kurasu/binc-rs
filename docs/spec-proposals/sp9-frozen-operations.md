# SP9: Operations that are decided

Status: **accepted** 2026-12-22, as part of the [draft of v1.1](binc-v1.1.md). Format change: none.
**Corrected** by the spec owner on 2026-12-22: only v1 is stable. Everything else here is decided, but not unchangeable until v1.1 is published.

## Problem

Applications and the server write operations that the published specification doesn't have, and the specification itself is
marked as a draft. A changed id or layout would make files unreadable, which already happened once when `Add Node` got a
type. Before people keep documents that matter to them, it has to be clear what can still change.

## What frozen means

**For v1, ids 1–9,** it means stable:

- The id, the layout and the meaning stay the same in every later version, and the id is never used for something else.
- Fields can still be added at the end (SP3). Any other change is a new operation with a new id.

**For all others,** it means decided. Programs can use them, and nobody changes them by accident. But v1.1 is a draft, so the spec owner can still change or
remove one when there is a better design. Whoever proposes that says which files exist that have it, and how they are converted.
When v1.1 is published, its operations become stable like those of v1.

For both:

- Every reader of the format understands it. Writers may stop writing it.
- There are test files for it in the conformance suite.

## A. Decided already

| Id | Operation | From |
|---|---|---|
| 1–9 | `Add Node` (with the type), `Remove Node`, `Move Node`, `Set Type`, `Define Type Name`, `Set Name`, `Define Attribute Name`, `Set Bool`, `Set String` | v1 |
| 10 | `Remove Attribute` | SP2 |
| 160 | `Transaction` | SP1 |
| 161 | `Checkpoint`. It was `Checksum` (SP4) at first, which no program had written. | [SP12](sp12-checkpoints.md) |
| 162 | `Snapshot`, added on 2026-12-22 | [SP13](sp13-snapshots.md) |

With them:

- The file header, varints, strings and the frame of an operation, as in the specification. Numbers are big-endian.
- What is valid, and what each operation does (SP6), and how extra fields are treated (SP3).
- The attributes `binc.id` (SP4) and `binc.type` (SP7) of the root. Other names that start with `binc.` are reserved.

**This doesn't claim the id ranges of SP8.** (Since 2026-12-27, 160 to 191 are settled there.) It fixes 160, 161 and 162 as single ids that a reader may skip. Whether everything
from 160 to 191 is like that can be decided later.

## B. Tags: the real gap

The todo application writes tags, for example for everything that is done. SP2 decided that tags are a set,
but the operations themselves were never proposed. Suggested: freeze them as they are.

| Id | Operation | Payload |
|---|---|---|
| 20 | `Define Tag Name` | Tag ID, string |
| 24 | `Set Tag` | Node ID, Tag ID |
| 25 | `Remove Tag` | Node ID, Tag ID |

- A tag id is a varint. binc-rs counts from 0, as it does for attributes. Unlike with types, 0 is an ordinary id.
- Two ids can't have the same name (SP6).
- Setting a tag that the node has, or removing one that it doesn't have, is valid and changes nothing. The order has no
  meaning.
- The node has to exist.

Setting the tag "t" on the root, without the transaction around it:

| Bytes | Operation |
|---|---|
| `eb 03 00 01 74` | tag 0 is named "t" |
| `e7 02 00 00` | set tag 0 on node 0 |
| `e6 02 00 00` | remove tag 0 from node 0 |

## C. Numbers and UUIDs as attributes

binc-rs can write them, but none of our applications does so far. All have the same payload: Node ID, Attribute ID, value.

| Id | Value | Bytes | | Id | Value | Bytes |
|---|---|---|---|---|---|---|
| 66 | UUID | 16 | | 72 | int 8 | 1 |
| 67 | uint 8 | 1 | | 73 | int 16 | 2 |
| 68 | uint 16 | 2 | | 75 | int 32 | 4 |
| 70 | uint 32 | 4 | | 76 | int 64 | 8 |
| 71 | uint 64 | 8 | | 78 | float 32 | 4 |
| | | | | 79 | float 64 | 8 |

Signed numbers are two's complement, and floats IEEE 754. Example: `b9 06 00 00 00 00 00 01` sets attribute 0 of node 0 to the
uint 32 number 1. An attribute has one value: setting it with another type replaces the old value.

Suggested: freeze these eleven. The next application that needs a date or an amount will want them.

**Leave out 69 and 74, the 24-bit integers.** By accident, they have the length 3 in front of the value, unlike all others:
`ba 06 00 00 03 00 00 01`. binc-rs keeps reading them, but doesn't write them. Nothing we have uses them.

**Later:** both are back, without that length. The spec owner added the unsigned ones, with the same id 69, on 2026-12-27, see [SP10](sp10-binary-and-arrays.md#set-uint-24-69). The rest of this page is from before. Signed ones came back in [SP10](sp10-binary-and-arrays.md), with the same id 74, but without that length. No program has written the old one,
so it isn't read any more.

## D. Not frozen

| Id | What | Why |
|---|---|---|
| 16 | The old `Snapshot` | It has the id 162 now ([SP13](sp13-snapshots.md)). Not read any more. |
| 49 | The old `Add Comment` | Comments have the ids 163 to 166 now ([SP14](sp14-comments.md)). Not read any more. |
| 69 | Unsigned 24-bit integers | See above. **Part of the format since 2026-12-27.** |
| 34, 35, 77, 96–111 | Sources, float 16, arrays | Names in the code of binc-rs that nothing reads or writes. 33 was one as well, and is `Set Source` now ([SP17](sp17-references.md)). |

The id 69 should not be used for anything else, since files with it may exist, and it stays readable. No files with 49 are in use, as the spec owner said on 2026-12-22. So
its id can be used again.

## Not part of this

- **The live sync protocol.** It has its own version, and both sides agree on one when they connect, so it can change without
  touching files.
- **What applications put in documents,** such as the types and names of the todo application.

## Compatibility

No bytes change. The Java implementation knows 1–9 and skips the rest, so it doesn't show tags or numbers.

## What follows

1. **Done:** test files for tags and for the eleven attribute types, and support for them in the Python reader.
2. **Done:** a test in binc-rs that fails if the bytes of a frozen operation change (`binc/tests/decided.rs`).
3. **Done:** applications can't write 69 any more. Only undo does, when it restores a removed node that
   had one.
4. For the spec owner: 1–9 in the specification of v1, which is no longer a draft, and the others in v1.1.

## Decided

All as suggested, by the spec owner on 2026-12-22.

1. **Group A is final,** and v1 is no longer a draft. Suggested: yes. Later corrected: only v1 is, see [above](#what-frozen-means).
2. **Tags are frozen as they are,** with ids 20, 24 and 25. Suggested: yes.
3. **The eleven attribute types are frozen.** Suggested: yes.
4. **24-bit integers are left out.** Later changed: both are back, see above. Suggested: yes. The alternative is to freeze them with the odd length.
