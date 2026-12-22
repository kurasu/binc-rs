# Throughput

How fast binc is with large documents, and what sets the limit. From phase 9 of the [roadmap](roadmap.md#8-phases-and-exit-criteria),
measured on 2026-12-22 on a Mac with 18 cores. The rule behind it is [D12](roadmap.md#6-design-decisions-binc-rs-and-framework).

## Measure it yourself

The library, 20 seconds. Names of documents as arguments measure only those:

```bash
cargo run --release -p binc --example throughput
```

The server, with real files and connections on this computer, 15 seconds:

```bash
cargo test --release -p binc-server --test speed -- --ignored --nocapture --test-threads 1
```

## The library

| Document | Size | Operations | What it is |
|---|---|---|---|
| tree | 8.1 MB | 402,004 | 100,000 nodes with a name and two attributes |
| history | 11.4 MB | 1,201,004 | A long history of small changes to few nodes |
| picture | 47.5 MB | 3 | One large array |
| painting | 57.8 MB | 21,003 | A picture, and many brush strokes |
| files | 100 MB | 302 | Binary data as attributes |

Reading a document, with everything that belongs to it: finding the operations, decoding them, checking them, building the nodes, and
the hash.

| | Before phase 9 | Now, one core | Now, 18 cores |
|---|---|---|---|
| tree | 199 ms | 80 ms | **59 ms** |
| history | 399 ms | 149 ms | **109 ms** |
| picture | 113 ms | 164 ms | **53 ms** |
| painting | 750 ms | 657 ms | **158 ms** |
| files | 194 ms | 48 ms | **40 ms** |

"Before" used several cores only for the blocks of large arrays, which is why the picture was faster than on one core now.

The steps now, on 18 cores:

| | tree | history | picture | painting | files |
|---|---|---|---|---|---|
| Find the operations | 2 ms | 7 ms | 0 | 0 | 0 |
| Find and decode them | 13 ms | 35 ms | 9 ms | 6 ms | 4 ms |
| Check them, build the nodes | 25 ms | 25 ms | 14 ms | 135 ms | 0 |
| Hash | 20 ms | 51 ms | 20 ms | 22 ms | 35 ms |
| Write | 11 ms | 31 ms | 8 ms | 3 ms | 5 ms |

What changed in the code, without changing a byte in files or messages:

- SHA-256 uses the instructions of the processor (`sha2` 0.11).
- Operations are decoded in parallel, after a quick pass that finds where each one starts. Decoding, hashing and writing no longer
  allocate memory for each operation.
- The elements of small array updates are unpacked in parallel, before the updates are applied in order.

## The server

| | Before | Now |
|---|---|---|
| Upload of 100 MB | 657 MB/s | 755 MB/s |
| Open it for the first time | 163 MB/s | 604 MB/s |
| Open it while others have it open | 246 MB/s | 846 MB/s |
| Changes per second, 1 person who waits for each to be stored | 266 | 303 |
| 4 people | 309 | 530 |
| 16 people | 310 | 952 |
| 64 people | 311 | 1177 |

A change is only acknowledged once it survives a crash, and telling the disk to do that takes about 3 ms here. That used to happen for each
change. Now the server handles everything that has arrived, and then does it once.

These numbers are for a network without delay.

## What is still serial

| Step | What it costs | Whose limit | Why it stays, or what to do |
|---|---|---|---|
| **The document hash** (SP4) | 42–50 ns for each small operation, 3 GB/s for large ones. A third to a half of the time for reading small operations, and almost all of it for the document *files*. | **The design** | Proposed: [SP12](spec-proposals/sp12-tree-hash.md), BLAKE3, which is a tree. 4 times as fast on one core for small operations, and 10 to 27 times on 18. For large ones on one core, it depends on the processor. |
| Applying operations in order | 21–63 ns for each small one | The design | It is what a journal is: an operation can depend on every earlier one. The remedy for a long history is [compaction](spec-proposals/sp11-compaction.md), phase 10. Large contents don't matter here, because they are unpacked before. |
| Finding where operations start | 6 ns each | The design | Each size has to be read to find the next one. It is a twentieth of the time for reading, and an index would have to be kept up to date. |
| Inserting or removing among very many children of one node | 100,000 insertions in front of all others: 0.6 s. 300,000: 5.7 s. At the end: 0.05 s. | The code | Children are in a plain list, and those behind have to move. A position in the format doesn't require that: a tree of children could do it in a few steps. Left until an application needs it, because the list is part of the API. |
| One `Submit` at a time for each document and client | One message, 16 MB by default, for each round trip. With a delay of 100 ms at most 160 MB/s. | The design | It makes rejecting simple: everything after a rejected change can be sent again. Everything that is waiting goes into the next message, so a delay doesn't slow down small changes. Not measured with a real delay. |
| Making changes safe on the disk | About 3 ms, once for all that have arrived | The hardware | An acknowledged change must not be lost. |
| One thread of the server for all documents | A large upload delays the others while it is checked: 100 MB took 0.13 s, in messages of at most 16 MB | The code | Documents don't depend on each other, so there can be a thread for each when one is not enough. Neither the format nor the protocol is in the way. |
| One block of Zstandard (SP10) | 256 K elements | The design | Small enough, since blocks are independent. |

So the hash is the only place where the design forces large data through one core for no good reason.
