# SP12: Checkpoints

Status: **accepted** by the spec owner on 2026-12-22, and implemented in binc-rs. Part of the [draft of v1.1](binc-v1.1.md). It replaces the hash and the checksum of
[SP4](sp4-identity-and-hash.md). Format change: one optional informational operation. The live sync protocol has version 2.

Earlier versions of this draft kept one hash over the whole file and only made it faster, first with a tree of SHA-256, then with BLAKE3.

## Problem

binc should work the same for a local file, a server of one's own, and a provider with very many documents. The hash of SP4 has three jobs:

| Job | How well it does it |
|---|---|
| **Reconnecting.** Does a client have the same history as the server? | Well. It even notices that a server was restored from an old backup. But the server has to hash everything up to that revision. |
| **Finding damage** in a file | Badly. It only tells that something before the checksum is wrong. No program writes checksums today. |
| **Noticing that copies differ** | Partly. It shows that both have the same operations, but not that they understand them in the same way. |

It covers the whole file, so the work grows with everything that ever happened in a document. And it is a chain from operation to operation, so it can
only use one core. A provider wants to store a document in pieces, open it on another computer, and only look at the end.

## Proposal

### The operation

`Checkpoint`, with the id 161. Its data is 32 bytes: the hash of the document before it, as defined below. With the id and the size it is 34 bytes long, and starts with `5e 20`.

It is informational: a reader can skip it. It is an operation like any other, so it counts as a revision. It is only allowed between transactions; one inside a transaction makes that transaction invalid.
It isn't a change, so a program doesn't show it in the history, and undo skips it.

### The hash

A checkpoint starts a new **piece**. The first piece starts with the file header. The hash at revision n is

> **BLAKE3, with 32 bytes, of the bytes from the start of the piece that operation n is in, to the end of operation n.**

A checkpoint belongs to the piece that it starts, so the hash of a piece covers the hash of the one before. The last hash therefore still stands for the whole
history, but only the last piece is needed to compute it. A file without checkpoints is one piece.

```text
| header, operations … | Checkpoint(a), operations … | Checkpoint(b), operations …
 ─────── a ───────────   ──────────── b ────────────   ──── the hash now ────
```

### When to write one

- Whoever writes the file decides: the program for a local file, and the server for a shared document. Clients can't submit one.
- Suggested: after a transaction, once the piece has 1 MB. That adds 34 bytes for each MB. Small files have none.
- A reader has to accept any distance. A transaction that is larger than 1 MB is not cut, but several cores can work on it, because BLAKE3 is a tree by itself.

### Checking

- A checkpoint that doesn't match means that the piece before it is damaged, or its own 32 bytes are. The other pieces are not affected.
- The last piece has no checkpoint after it yet, so damage there isn't found in a local file. To have it covered, a program can end the file with a checkpoint.
- A program can check all pieces at the same time, or the last one first and the others later. When it gets a file from elsewhere, such as an upload, it should check all of them.

### What it replaces

The hash of SP4, and its operation `Checksum`, which had the same id and layout, but the hash of SP4. Beyond v1 nothing is stable before v1.1 is published ([SP9](sp9-frozen-operations.md)), so
the id can be used again. No existing file has to be converted, because no program has ever written a `Checksum`, except for tests. If there was one after all, it would be reported as damage.
Compaction ([SP11](sp11-compaction.md)) leaves out checkpoints like checksums, and writes new ones.

### Live sync protocol

Version 2, because the hash in `Open` and `Appended` is another one. The messages look the same.

- **A client doesn't have to compute the hash.** It can keep the one from the last `Appended`, and send it back in `Open`. In version 1 it had to compare each one.
  It still may, and then finds its own mistakes. That keeps simple clients simple.
- The server sends its checkpoints in `Appended` like other operations.

## For each kind of use

| | What checkpoints give |
|---|---|
| **Local file** | Damage is found, and narrowed down to about 1 MB. |
| **One server** | The hash for opening a document takes the same time, however long its history is. The rest can be checked in the background. |
| **A provider** | Pieces can be stored, copied and checked independently, on several computers. |

This only concerns the hash. Building the nodes still needs every operation. A saved state at a checkpoint could change that later; checkpoints are the right places
for it, but it isn't part of this proposal.

## Large media

Not a reason for special rules in the hash, as the spec owner decided on 2026-12-22: an application with many large pictures or videos, such as an office suite in the cloud, would store them elsewhere
and only refer to them. Images inside a document (SP10) are for small ones, or when everything has to be in one file. Then the hash covers their bytes.

What such a reference looks like isn't defined yet. It should have the hash of the contents, so that it is certain that they are the right ones.

## Measurements of the prototype

What binc-rs reaches is in [throughput.md](../throughput.md).

With files of random operations. The best of seven runs. "One piece" is a file without checkpoints, and the last piece is as large as it can get.

### 1 GB, 500,000 operations

| Distance | Added | Hash for opening | | Check everything, one core | | Check everything, all cores | |
|---|---|---|---|---|---|---|---|
| | | Mac | Ryzen 9950X | Mac | Ryzen | Mac | Ryzen |
| 64 KB | 514 KB | 0.03 ms | 0.01 ms | 481 ms | 116 ms | 32 ms | 20 ms |
| **1 MB** | **32 KB** | **0.36 ms** | **0.08 ms** | **423 ms** | **104 ms** | **27 ms** | **21 ms** |
| 16 MB | 2 KB | 1.3 ms | 0.2 ms | 433 ms | 103 ms | 27 ms | 21 ms |
| One piece | 0 | 26 ms | 21 ms | 428 ms | 103 ms | 27 ms | 21 ms |
| SP4 | 0 | 329 ms | 379 ms | 329 ms | 379 ms | the same | the same |

Opening uses all cores for pieces larger than 128 KB. Finding where operations start takes 12 to 59 ms on top, for every row.

### Other documents

| | 8 MB, 400,000 operations | | 100 MB, 300 operations | |
|---|---|---|---|---|
| | Mac | Ryzen | Mac | Ryzen |
| SP4, everything | 12.2 ms | 16.3 ms | 33.7 ms | 36.0 ms |
| 1 MB, everything, one core | 3.8 ms | 0.6 ms | 44.7 ms | 10.4 ms |
| 1 MB, everything, all cores | 0.8 ms | 0.1 ms | 3.9 ms | 1.8 ms |

- **A client comes back:** the hash at an earlier revision takes at most one piece, 0.5 ms on the Mac and 0.1 ms on the Ryzen for 1 MB.
- **One more small operation** and the hash after it take 0.2 to 0.4 µs.

### Which hash

In a tree with parts of 64 KB, over 400 MB, in GB/s:

| | Mac, 1 core | 18 cores | Ryzen, 1 core | 32 threads |
|---|---|---|---|---|
| **BLAKE3** | 2.3 | 34 | **9.4** | 44 |
| SHA-256 | **3.1** | **51** | 2.8 | 50 |
| TurboSHAKE128 | 2.4 | 31 | 1.9 | 33 |
| SHA-512/256 | 1.8 | 30 | 1.4 | 20 |
| XXH3 with 128 bits, not secure | 42 | 227 | 40 | 52 |
| GxHash with 128 bits, not secure | 80 | 219 | 44 | 53 |

Both processors have instructions for SHA-256. BLAKE3 uses the general wide ones, which have 512 bits on the Ryzen and 128 on the Mac. Not measured: a browser.

## Evidence

- 20,000 random histories with random distances. In each one, a copy went on differently from some point, as after restoring a backup. At all 2.6 million revisions that
  were compared, the hashes were the same exactly when the histories were.
- The hash was the same whether a program followed along, or only read the last piece.
- One flipped bit, 400,000 times. If operations still started in the same places, exactly the right checkpoint didn't match. If the bit was in the size or the id of an operation, the file may not
  be readable after that, as today.
- A second implementation in plain Python has the same results for the example below.
- binc-rs and the Python reader, as they were before, skipped the operation with an id that they didn't know, and binc-rs could edit such a document and kept the checkpoint.

## What gets worse

- **A library is needed.** The standard libraries of Java, Python and browsers have SHA-256, but not BLAKE3. Without one it is about 30 lines of Python, but such a simple version is slow.
- **More to understand.** Where a piece starts depends on the operations, so a program has to find the checkpoints before it can compute a hash.
- **Damage in the last piece** of a local file isn't found, unless the program ends the file with a checkpoint.

## Alternatives considered

- **SP4 as it was.** Simple, and fast enough for small documents. But the work grows with the history, on one core.
- **A new id, 162,** and `Checksum` stays readable. An operation that nobody has written, and two hashes in every implementation, forever.
- **BLAKE3 over the whole file.** As fast for checking everything, but opening still needs the whole file.
- **SHA-256 for the pieces,** which every language has. Several pieces can be checked at once, but a large transaction can't be, unless we specify a tree of our own. It is 1.3 times as fast on one core of
  the Mac, and 3.4 times slower on the Ryzen.
- **A hash that isn't secure,** such as XXH3. It finds damage, but somebody could make two different histories with the same hash, and the server would take one for the other.
- **No hash for reconnecting,** only a number that the server changes when the history does. It is less work, but a server that was restored from a backup doesn't know that, and a file by itself can't prove anything.
- **A hash of the nodes,** which would also find programs that understand operations differently. Useful for tests and for finding mistakes, but not in the format: it depends on every
  detail of how nodes are represented. The [conformance suite](../../conformance/README.md) compares the results instead.

## Example

The file in SP1, then a checkpoint, then the root is named "A":

```text
62 69 6e 63 00 00 00 01
5f 25 02 10 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 05 66 69 72 73 74
fe 04 01 00 00 00
f9 03 01 01 41
5e 20 5c 02 84 68 b0 4b f5 a0 e5 d4 a8 8a cd dc c9 83 74 86 58 da d8 a4 e6 61 0f 39 18 73 cc d7 14 79
f9 03 00 01 41
```

| Revision | Hash |
|---|---|
| 0 | `df179b8665c97512c64aaa479e6252aa0698ef42e7f07327e4e8dd28c41e7cf3` |
| 1 | `35ca4c28dcd51618e4d2b01a21a4aea218ff8799958bf023a8dfaba5799158e5` |
| 2 | `eb2895635d35606bb4cb141bb49d61baea74aec14ba017c08079f03be278471f` |
| 3 | `5c028468b04bf5a0e5d4a88acddcc983748658dad8a4e6610f391873ccd71479` |
| 4 | `f8ed24dc75e88c530691f9dd08dc2c029b36fdfd7d551cee93239477e749f83e` |
| 5 | `e735f4351c0e8b9fffb56d074d56458ed69be099f1226c5ad9b82b1e7d26d2ac` |

## Decided

By the spec owner on 2026-12-22:

1. **Checkpoints with BLAKE3** replace the hash and the checksum of SP4.
2. **The id is 161.** `Checksum` is removed.
3. **The distance of 1 MB is only a suggestion** for writers, and not a rule.
4. **Clients don't have to compute the hash.** binc-rs still does, to find mistakes.
5. **Only version 2 of the protocol,** without the old one.
