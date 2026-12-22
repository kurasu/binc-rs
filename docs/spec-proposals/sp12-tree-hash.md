# SP12: A document hash that several cores can compute

Status: **draft**, 2026-12-22, for the spec owner to decide. Part of the [draft of v2](binc-v2.md). It would replace the hash of
[SP4](sp4-identity-and-hash.md). Format change: one new optional informational operation. The live sync protocol gets a new version.
Nothing is implemented. The first version of this draft suggested a tree of SHA-256, which is now the [first alternative](#alternatives-considered).

## Problem

In SP4, the hash after each operation needs the one before it. That has two costs, measured in [Throughput](../throughput.md):

- **It uses one core,** however many there are. For large contents it is most of the time for reading a document.
- **Small operations are expensive.** SHA-256 works on blocks of 64 bytes. Each operation is put together with the 32 bytes of the previous
  hash, and padded, so 20 bytes cost as much as 64 or 128.

SP4 says that files are hashed once when they are loaded, so speed matters little. With pictures and audio in documents (SP10), that is no longer true.

## Proposal

The hash at revision n is **BLAKE3, with 32 bytes, of the bytes of the file** from its start, with the header, to the end of operation n.

BLAKE3 is a tree by itself: it hashes parts of 1 KB independently, and then pairs of hashes. One core can work on many parts at once with its
wide instructions, and several cores can share the work. Every program gets the same result, however it does it.

Where operations start doesn't matter, so a program can compute the hash while it reads the file, without understanding it.

### Continuing

To go on after a revision, a program keeps the state of the hash, which is less than 2 KB, and adds the new bytes to a copy of it.

### Checksum

The new operation `Tree Checksum`, with the suggested id 162: 32 bytes, the hash of everything before it. `Checksum` (161) is frozen
([SP9](sp9-frozen-operations.md)), so its meaning can't change. It would only be read from now on.

### Live sync protocol

`Open` and `Appended` have the new hash instead of the old one, which makes it version 2 of the protocol. The messages look the same. A client and a server
agree on a version when they connect, so a mismatch is noticed.

## Measurements

### Other hashes

Each one in the same tree, with parts of 64 KB, over 400 MB of random bytes. In GB/s, the best of nine runs:

| | Mac, 1 core | 4 | 18 cores | Ryzen 9950X, 1 core | 4 | 32 threads |
|---|---|---|---|---|---|---|
| **BLAKE3** | 2.3 | 9.3 | 34 | **9.4** | **32** | 44 |
| SHA-256 | **3.1** | **12** | **51** | 2.8 | 11 | 50 |
| TurboSHAKE128 | 2.4 | 9.4 | 31 | 1.9 | 6.9 | 33 |
| SHA-512/256 | 1.8 | 7.1 | 30 | 1.4 | 5.2 | 20 |
| XXH3 with 128 bits, not secure | 42 | 123 | 227 | 40 | 52 | 52 |
| GxHash with 128 bits, not secure | 80 | 148 | 219 | 44 | 54 | 53 |

- Both processors have instructions for SHA-256. BLAKE3 uses the general wide ones: 512 bits on the Ryzen, only 128 on the Mac.
- On the Ryzen, no hash gets above 56 GB/s with this much data, however simple, so the memory is probably the limit there. With 8 MB, one core reaches
  13 GB/s with BLAKE3.
- Not measured: a browser, and processors with fewer or older instructions.

### Compared with SP4

On the Mac, where BLAKE3 is at its worst:

| | 8 MB, 400,000 operations | | 100 MB, 301 operations | |
|---|---|---|---|---|
| | One core | 18 cores | One core | 18 cores |
| SP4: a chain | 13.1 ms | the same | 31.7 ms | the same |
| **BLAKE3** | **3.4 ms** | **0.49 ms** | **42.5 ms** | **3.1 ms** |
| Tree of SHA-256, parts of 64 KB | 2.5 ms | 0.35 ms | 31.7 ms | 2.1 ms |
| Each operation by itself, then a chain | 34.8 ms | 23.9 ms | 31.8 ms | 2.0 ms |

One more operation of 20 bytes takes 0.6 µs in a document of 100 MB, instead of 0.03 µs with the chain. That doesn't matter: storing it takes 3 ms.

## What gets worse

- **A library is needed.** The standard libraries of Java, Python and browsers have SHA-256, but not BLAKE3. Without one it is about 30 lines of Python, which
  were written for the test vectors below, but such a simple version is slow.
- **More to store.** With SP4, 32 bytes are enough to continue from any point. Here, a program needs the state above, or the bytes of the file.
- **An old revision.** The server has to know the hash at the revision that a client has. It can hash the file up to there again, or keep the hashes of
  large parts.
- **One core on ARM** takes a third longer for large contents than now.

## Alternatives considered

- **A tree of SHA-256.** Parts of 64 KB, each `H(00 || part)`, and pairs `H(01 || left || right)`, as in RFC 6962. Every language has SHA-256, and the tree is ten
  lines. It is 1.3 times as fast as BLAKE3 for one core of the Mac, but 3.4 times slower for one of the Ryzen. The rules of the tree would be ours to specify.
- **A hash that isn't secure,** such as XXH3: 4 to 18 times as fast as BLAKE3 on one core. It finds damage and copies that differ by accident. But somebody could make two
  different documents with the same hash, and the server uses the hash to decide whether a client has the same history.
- **Keep the chain.** It is simple, and fast enough for text and small documents. But the limit stays forever, and later is harder to change.
- **Hash each operation by itself, and chain those hashes.** Parallel for large operations, but almost three times slower than now for small ones on one core.

## Test vectors

Computed by two separate implementations: the Rust crate `blake3`, and one in plain Python.

| Bytes | Hash |
|---|---|
| The file header, `62696e63 00000001` | `df179b8665c97512c64aaa479e6252aa0698ef42e7f07327e4e8dd28c41e7cf3` |
| 1,024 bytes, where byte i is i mod 251 | `42214739f095a406f3fc83deb889744ac00df831c10daa55189b5d121c855af7` |
| 1,025 such bytes | `d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444` |
| 65,536 | `68d647e619a930e7b1082f74f334b0c65a315725569bdc123f0ee11881717bfe` |
| 200,000 | `55409142cced2ec79897459f170b6d22565daf883710b4ad7aeeddaef54244b4` |

## To be decided

1. **Replace the chain with BLAKE3.** Suggested: yes, before v2 is published. If no library may be needed, the tree of SHA-256 instead.
2. **A new operation, 162,** since 161 is frozen. Suggested: yes.
3. **Does version 1 of the protocol stay?** Suggested: no. As far as we know, only programs that we can update use it.
