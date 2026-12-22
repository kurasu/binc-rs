# SP12: A document hash that several cores can compute

Status: **draft**, 2026-12-22, for the spec owner to decide. Part of the [draft of v2](binc-v2.md). It would replace the hash of
[SP4](sp4-identity-and-hash.md). Format change: one new optional informational operation. The live sync protocol gets a new version.
Nothing is implemented.

## Problem

In SP4, the hash after each operation needs the one before it. That has two costs, measured in [Throughput](../throughput.md):

- **It uses one core,** however many there are. For large contents it is most of the time for reading a document.
- **Small operations are expensive.** SHA-256 works on blocks of 64 bytes. Each operation is put together with the 32 bytes of the previous
  hash, and padded, so 20 bytes cost as much as 64 or 128.

SP4 says that files are hashed once when they are loaded, so speed matters little. With pictures and audio in documents (SP10), that is no longer true.

## Proposal

The hash at revision n is a tree over the **bytes of the file** from its start, with the header, to the end of operation n. With SHA-256 as `H`:

1. Cut the bytes into parts of 65,536. The last one can be shorter.
2. The hash of a part is `H(00 || part)`.
3. The hash of one part alone is the result. For more, the first k parts are the left side, where k is the largest power of two that is smaller than
   their number, and the others the right side. The result is `H(01 || hash of the left side || hash of the right side)`.

This is the tree of Certificate Transparency (RFC 6962), over parts of a file. The bytes 00 and 01 make sure that a part can't pass for a
pair of hashes.

Where operations start doesn't matter, so a program can compute the hash while it reads the file, without understanding it.

### Continuing

To go on after a revision, a program keeps the hashes of complete subtrees, one for each bit in the number of complete parts, and the state of the
part that isn't complete. That is less than 1 KB. A new operation then costs its own bytes and one hash for each level: 11 for 100 MB.

A library that can't copy an unfinished SHA-256, such as the one in browsers, hashes the last part again, at most 64 KB.

### Checksum

The new operation `Tree Checksum`, with the suggested id 162: 32 bytes, the hash of everything before it. `Checksum` (161) is frozen
([SP9](sp9-frozen-operations.md)), so its meaning can't change. It would only be read from now on.

### Live sync protocol

`Open` and `Appended` have the new hash instead of the old one, which makes it version 2 of the protocol. The messages look the same. A client and a server
agree on a version when they connect, so a mismatch is noticed.

## Measurements

18 cores, SHA-256 with the instructions of the processor. The best of seven runs:

| | 8 MB, 400,000 operations | | 100 MB, 301 operations | |
|---|---|---|---|---|
| | One core | 18 cores | One core | 18 cores |
| SP4: a chain | 13.1 ms | the same | 31.7 ms | the same |
| Each operation by itself, then a chain | 34.8 ms | 23.9 ms | 31.8 ms | 2.0 ms |
| **Tree of SHA-256, parts of 64 KB** | **2.5 ms** | **0.35 ms** | **31.7 ms** | **2.1 ms** |
| BLAKE3 | 3.4 ms | 0.49 ms | 42.5 ms | 3.1 ms |

With 4 cores, the tree takes 0.67 ms and 8.0 ms. Parts of 16 KB or 256 KB make hardly any difference.

One more operation of 20 bytes takes 0.6 µs in a document of 100 MB, instead of 0.03 µs with the chain. That doesn't matter: storing it takes 3 ms.

## What gets worse

- **More to store.** With SP4, 32 bytes are enough to continue from any point. Here, a program needs the state above, or the bytes of the file.
- **An old revision.** The server has to know the hash at the revision that a client has. With the hashes of all complete parts (32 bytes for each
  64 KB), that is at most one part to hash again.
- **A bit more to implement:** about ten lines more than the chain.

## Alternatives considered

- **Keep the chain.** It is simple, and fast enough for text and small documents. But the limit stays forever, and later is harder to change.
- **Hash each operation by itself, and chain those hashes.** Parallel for large operations, but almost three times slower than now for small ones on one core.
- **BLAKE3.** It is a tree already, and needs no rules from us. But it isn't in the standard libraries of Java, Python and browsers, and with the
  instructions for SHA-256 it isn't faster. On a processor without them, it would be.

## Test vectors

Computed by two separate implementations, in Python and Rust.

| Bytes | Hash |
|---|---|
| The file header, `62696e63 00000001` | `7674383ad2788ed2f4894a574387cfa49310620324d7d70b6fd646cd85f9e91f` |
| 65,536 bytes, where byte i is i mod 251 | `75d3913244a9f7c765bea2770eb800c391c49cc1b62f7ce0ee9c192d1f1b9864` |
| 65,537 such bytes | `b1456526ce5b886d000774685b1849b7293d94399b565389d927e3640d3092aa` |
| 200,000 | `c7146da68f4593e15ffb60072286355de3701e079f247e426a08e67e61c35722` |
| 400,000 | `9f069cefb7d5d0ff6d9020ae816e36892a4cda9a06c40701ce5ae9291ab9d8d0` |

## To be decided

1. **Replace the chain with the tree.** Suggested: yes, before v2 is published.
2. **A new operation, 162,** since 161 is frozen. Suggested: yes.
3. **Does version 1 of the protocol stay?** Suggested: no. As far as we know, only programs that we can update use it.
