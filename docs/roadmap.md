# Roadmap: binc as a framework

Status: proposal, revision 2 (Dec 2026). It replaces the first revision and incorporates the findings
of [roadmap-review.md](roadmap-review.md); section 10 maps each finding to where it is resolved.

## 1. What binc is

binc is a **framework**: one document model and one file format, plus protocols built on that format,
designed together.
An application writes against that model and chooses where a document lives:
- a local file;
- a binc server that any number of clients edit at the same time;
- a local file that is later shared, or a shared document saved as a file.

The application code is the same in every case. Several pieces make up the framework:

| Piece | Owner | Role |
|---|---|---|
| **binc spec** | Spec owner (Claes) | File format and operation semantics. |
| **Protocol appendices** | Spec owner | One or more protocols built on the format, shipped with the spec. Each reuses the format's encoding and is versioned on its own (section 5). |
| **binc-rs** (this repo) | | Reference implementation: library, unified document API, server, CLI, conformance runner. |
| **Generic tools** | | The explorer (generic editor and the framework's developer tool), CLI, validator. |
| **Example apps** | | Notes and issues: they show how to build on the framework. |
| Other implementations | | The Java one exists today. The design has to stay implementable by others. |

**Layering rule:** the file format is the stable contract. A protocol is a binding on top of it with
its own version number. It may make breaking changes, or have alternatives (for example, a live sync
protocol and a plain file-transfer protocol), without affecting files. Anything only a protocol needs
stays in that protocol's appendix and out of the format (section 5).

**Process rule:** every change to the format, the operation semantics or a protocol is a
**proposal to the spec owner**. binc-rs may implement a proposal before it is approved, behind
experimental operation ids, and must not claim spec compliance for it until it is accepted (section 4).

**Design rule:** binc's niche, compared with Automerge or Fluid, is that the whole system can be
implemented in any language with modest effort, and its history is a linear journal anyone can read.
Every decision below is weighed against that. When two designs both work, pick the one another
implementation can write in a day, even if it is less clever.

## 2. Prior art to borrow from (not adopt)

| System | What to borrow |
|---|---|
| ShareDB | Submit-against-version protocol; **one batch in flight per client** (D2). |
| Microsoft Fluid Framework | Server that only orders ops; sequence numbers; summaries (≈ checkpoints). |
| automerge-repo | One app-facing document handle with pluggable storage and network backends (D9). |
| Yjs awareness protocol | Presence as a separate channel that is never stored. |
| Loro / Fluid SharedTree | Tree move semantics and cycle rules, as a reference for SP6. |

## 3. Where the code is today

Demo quality, and the GUI's push-to-server is commented out. The specific defects are listed in
[roadmap-review.md, section 1](roadmap-review.md) and in the first table of revision 1 (git history).
The ones that shape the plan:
- Ids are allocated sequentially per document.
- Undo truncates the journal.
- `apply` panics on bad input.
- Decoders allocate whatever size the input claims.
- Known ops ignore their size field.
- The toy server has a path-escape bug and a race between its revision check and its append.

Fixed so far: merging of consecutive `MoveNode`s, which corrupted saved files (2cc9a92).

## 4. Spec change proposals (for the spec owner)

Each proposal becomes a short document in `docs/spec-proposals/` with:
- the problem it solves;
- the exact wire layout;
- normative semantics;
- compatibility with v1 files and readers;
- test vectors.

The table also gives the order in which they block the work.

| # | Proposal | Why | Blocks |
|---|---|---|---|
| SP1 | **Transaction records.** A wrapper record containing a transaction's ops, with author, time and optional message. A bare v1 op counts as a one-op transaction. **Revision = number of top-level records.** The existing `Snapshot` op is either absorbed (message on the transaction) or renamed. | Atomic transactions on disk, in replay and in the protocol. Torn-write recovery drops a whole transaction. Gives history and undo their unit. | Phase 2 |
| SP2 | **Missing ops so every op can be inverted.** `RemoveAttribute`; clearing a type; tags as a set (adding an existing tag is a no-op); comments with ids, plus `RemoveComment`. | Undo and rebasing need inverses, and today several ops have none (review C1). | Phase 7 (undo) |
| SP3 | **Size-field rule.** Readers parse a known op inside its declared size and skip trailing bytes; lengths inside an op may not exceed it. | Forward compatibility (known ops can gain fields) and safe decoding. A clarification, not a layout change. | Phase 0 |
| SP4 | **Document identity and integrity.** A document UUID fixed at creation (a header field or the first record). A defined running hash over the journal (blake3, reusing or replacing `Checksum`). | Detects a path reused for a different document and detects silent drift. Makes `validate` meaningful. | Phase 2 |
| SP5 | **Id allocation.** `Lease` records in the journal (kind: node or name; range; holder). Any writer, file or server, allocates above the highest lease end. Names are unique per dictionary. | Multi-writer ids without changing the id encoding; files stay self-describing (review C4, C5). | Phase 4 |
| SP6 | **Normative apply semantics.** Insert indexes are clamped to the child count. A move into the node's own subtree is invalid. An op on a missing node is invalid. A transaction with an invalid op is rejected as a whole. Last write wins in journal order. | Every implementation computes the same tree from the same journal, and journals with clamped indexes stay valid (review C6). | Phase 2 |
| SP7 | **Document type declaration (optional schema).** A standard root attribute naming the document type (a URI). Schema format deferred. | Lets generic tools (explorer, validator, server) know what kind of document they hold. | Phase 7 |
| PA | **Live sync protocol appendix** (section 5), versioned separately from the format. | Lets any implementation talk to any server. | Phase 4 |

Deliberately **not** proposed for the format: unconfirmed (offline) edits are kept in a **sidecar
file** next to the document (D10), so the format stays a plain confirmed journal.

**Before approval:** experimental ops use ids in a reserved experimental range. Files containing
them are flagged as non-conforming by `binc validate`. `WriteOptions { strict_v1 }` refuses to write
them, and turns that into an error rather than a silent loss when a document actually depends on them.

## 5. Protocols on top of the format

### Layering

| Layer | Defines | Changes |
|---|---|---|
| **Format** (spec) | Primitives, ops, transaction records, apply semantics (SP6), document identity, lease records. | Rarely; files must stay readable. |
| **Protocol N** (appendix) | Transport, framing, messages, session state, server behaviour. Uses the format's encoding and its revision numbering (SP1). | Independently, with its own version; a breaking change is a new protocol version. |
| **Local state of an implementation** | Sidecars, caches, checkpoints. | Freely; nothing interoperates on it. |

A protocol may reference anything in the format, but the format never references a protocol.
Candidates:
- **Live sync protocol** (below): the one binc-rs needs.
- **Plain file-transfer protocol:** fetch a journal, or the records from revision N, and append
  records, over HTTP. Simple enough for scripts and static hosting. Worth specifying only if someone
  needs it.

A test for whether something belongs in the format: would a file still need it with no network at
all? Lease records pass that test, because any multi-writer setup, including tools taking turns on a
file, needs collision-free ids. Session ids, in-flight state and presence do not pass it.

### Live sync protocol outline (to draft for the spec owner)

- **Transports:** WebSocket binary messages (primary; works from browsers), and TCP with a varint
  length prefix per frame. TLS through `wss://` or a proxy. URL scheme to be decided by the spec owner:
  `binc://` and `bincs://`, or plain `ws(s)://`.
- **Framing:** `varint type, varint request_id, payload`. Push messages from the server use
  request_id 0. Payloads use the spec's primitives; ops and transaction records appear in their exact
  journal encoding.
- **Messages:**

| Direction | Message | Notes |
|---|---|---|
| C→S | `Hello { protocol_version, capabilities, client_name, auth_token? }` | The token goes in the first message because browser WebSockets can't set headers. |
| S→C | `Welcome { session_id, server_version, capabilities }` / `Error` | Capabilities include the set of ops the server accepts (D6). |
| C→S | `List { prefix }`, `Create { path, doc_type? }`, `Delete { path }` | |
| C→S | `Open { path, doc_id?, from_rev, hash_at_rev? }` | The server checks identity and hash. On a mismatch it answers `Reset` (the client reloads from scratch). |
| S→C | `Opened { doc_id, head_rev, records… }`, streamed in chunks | Or a checkpoint followed by the tail. Large documents never arrive as a single message. |
| C→S | `Submit { doc, base_rev, txns: [record…] }` | **Only one `Submit` in flight per document per client.** |
| S→C | `SubmitResult { accepted: n, rev, rejected?: { index, reason } }` | Applied in order until the first invalid transaction. The rest are not applied; the client rebases them and resubmits. |
| S→C | `Appended { doc, rev, hash, origin_session, records }` | Sent to all subscribers, including the origin. |
| C→S / S→C | `LeaseIds { kind, count }` / `Lease { kind, start, end }` | The lease is also written to the journal (SP5). |
| both | `Presence { doc, data }` | Ephemeral; never stored. The payload is opaque to the server. |
| both | `Close`, `Ping`/`Pong`, `Error { code, message }` | |

- **Normative server behaviour:**
  - The server applies a submission against head, not against `base_rev`, using the SP6 rules.
  - It persists before acknowledging.
  - It sends `Appended` in revision order.
- The appendix comes with **protocol test vectors**: recorded message exchanges plus the expected
  resulting journals, so other implementations can check themselves (phase 3).

## 6. Design decisions (binc-rs and framework)

**D1. The server orders edits; clients apply their own edits optimistically.** No CRDT: a CRDT
would cost exactly the implementability that sets binc apart. Clients apply local edits immediately,
then rebase them when edits from others arrive.

**D2. Submissions apply against head, one batch in flight.** This is ShareDB's rule, and it removes
the "dependent queued transactions" problem (review C3) without an epoch mechanism. A client batches
all pending transactions into its next `Submit` as soon as the previous one is answered, so
throughput stays fine.

**D3. Id leases (SP5).** Leases are per document, requested when first needed, and sized to demand,
so ids stay in the short varint range. They are recorded in the journal, so they survive a server
restart. Unused remainders are returned on clean disconnect. A client planning to work offline
requests a larger lease first. Running out while offline is a clear error, not an id collision.
Name collisions: the server rejects a duplicate name definition, and the client renumbers its own
pending ops to the existing id during rebase.

**D4. One operation encoding everywhere.** The journal, the protocol and the conformance vectors all
use the spec's encoding, and the server appends submitted records verbatim. That is safe because SP6
makes clamped indexes normative.

**D5. Hardened decoders in the library.** Every length is checked against the bytes left in the
enclosing op or frame before allocating, and every op is parsed inside its declared size (SP3). Both
apply to files and to the network.

**D6. Version policy.** Two independent axes:
- **Protocol version.** Negotiated in `Hello`/`Welcome`; a server may support several.
- **Format op set.** Announced as capabilities. The server rejects ops outside the negotiated set. A
  client that finds ops it doesn't know in a document opens it read-only.

A protocol upgrade never requires rewriting files.

**D7. The sync engine starts with two copies.** It keeps the confirmed document at server revision N
plus a queue of pending transactions. The view is a clone of the confirmed document with pending
replayed on top, rebuilt once per batch of incoming remote changes. Rebasing then needs no inverse
ops, which keeps SP2 off the critical path. Inverses replace the clone later, as an optimisation.

**D8. Undo is per user and conditional.** Undo applies the inverse of the user's own last
transaction at head (it needs SP2). It skips any field whose current value is no longer what that
transaction set, so it never overwrites someone else's later change. Moves are undone relative to a
sibling, not to a stored index. Undo never rewrites history. Unshared local files can be compacted on
save.

**D9. One app-facing API: `Repo` and `DocHandle`** (crate `binc-repo`). This is the heart of the
framework for app developers.

```rust
let repo = Repo::builder()
    .storage_dir(data_dir)      // where local copies and sidecars live
    .auth(token)                // for server documents
    .build();

let doc = repo.open("notes/todo.binc")?;                 // local file
let doc = repo.open("binc://host:2525/team/todo.binc")?; // server document; same type

doc.transact(|tx| {
    let note = tx.add_node("note", tx.root());
    tx.set_string(note, "title", "Buy milk");
})?;                                  // applied locally now; synced in the background

let view = doc.view();                // read-only view of the current tree
let events = doc.subscribe();         // remote changes, dropped transactions, presence, status
doc.undo();
doc.status();                         // Local | Connecting | Synced | Offline { pending }
```

- Reads and transactions are synchronous and local: they work the same in an egui frame, a CLI or a
  server.
- Network I/O runs in the background: tokio natively, `wasm-bindgen-futures` in the browser. Events
  arrive on a channel.
- **Storage backends:** plain file (append-only, with a lock file for a single writer per file);
  browser storage on wasm; server.
- Several processes collaborating on one document go through a server, not a shared file.
- **Moving between file and server:**
  - `repo.share(path, url)` uploads a local file as a server document.
  - `doc.save_as(path)` writes a server document out as a plain file.
  - Offline edits to a server document live in a sidecar file (D10) and are submitted on reconnect.

**D10. A sidecar file holds offline state.** Next to a locally cached server document:
- pending (unconfirmed) transactions;
- the lease held;
- the server URL and document id.

This is sync-protocol state, so it stays out of the format (layering rule, section 1). The sidecar uses the same record
encoding.

**D11. GUI toolkit: egui, upgraded to its current version** (the reasoning is in revision 1 of this
roadmap, in git history). A short spike tests a tree view on 100k nodes, long text in attribute
editing, IME input, and WebSocket on wasm (`ewebsock`). Tauri remains the fallback if a polished,
native-feeling product becomes the goal.

## 7. Crate layout

| Crate | Contents | Depends on |
|---|---|---|
| `binc` | Format, model, validation, SP6 apply rules, transactions, hardened codec. No I/O beyond `Read`/`Write`; wasm-compatible. | – |
| `binc-protocol` | Live sync protocol messages and codec, versioned. No I/O. Another protocol would get its own module. | `binc` |
| `binc-repo` | `Repo`/`DocHandle`, sans-IO sync engine, storage backends, one network backend per protocol (feature-gated per platform). Apps don't see which protocol is used. | `binc`, `binc-protocol` |
| `binc-server` | Server binary and library: tokio and axum, one actor per document. | `binc`, `binc-protocol` |
| `binc-cli` | `binc` tool (local paths and server URLs, both through `binc-repo`). | `binc-repo` |
| `binc-conformance` | Test vectors (data only) and a runner. | `binc`, `binc-protocol` |
| `binc-explorer` | Generic editor and developer tool. | `binc-repo` |
| `examples/notes`, `examples/issues` | Example apps written only against `binc-repo`. | `binc-repo` |

The old `binc/src/client.rs`, `network_protocol.rs` and the `cli` server go away at the end of
phase 6.

## 8. Phases and exit criteria

The order is a vertical slice: a working shared document early, the harder features after.
Spec proposals are drafted ahead of the code that needs them, so the spec owner has time to decide.

| Phase | Work | Exit criterion |
|---|---|---|
| **0. Hygiene and hardening** | CI on `next` and `main` with fmt and `clippy -D warnings`; edition 2024 everywhere; property tests for op round-trips; fuzz targets for the journal and the protocol decoder; bounded decoders and the size-field rule (D5, SP3); `write_all` in the old store. | Fuzzers run 1 h with no crash or oversized allocation; CI green. |
| **1. Spec proposals, round 1** | Draft SP1, SP4, SP5, SP6 and the live sync protocol outline; hand them to the spec owner. Runs in parallel with phase 2 on experimental ids. | The spec owner has accepted, changed or deferred each one. |
| **2. Library foundation** | Error type; validation with SP6 semantics; sparse node store with `Option<NodeId>` instead of sentinels; transaction records (SP1); document id and journal hash (SP4); journal read report (clean, torn tail, corrupt); one builder API replacing `Changes` and `NodeBuilder`. **No inverses yet.** | Random op sequences never panic; v1 golden files round-trip byte for byte; torn-tail recovery drops whole transactions. |
| **3. Conformance suite v0** | Golden v1 files (including files written by the Java implementation, if available); apply-semantics vectors (journal → expected tree in a canonical text dump); a runner that other implementations can drive from the data alone. | binc-rs passes; the dump format and vectors are documented. Where they live (spec repo or here) is the spec owner's choice. |
| **4. Protocol and sync engine** | `binc-protocol`; the sans-IO engine (D2, D3, D7); deterministic simulator: seeded, simulated clock, latency, reordering, disconnects, conflicting edits, name races, lease exhaustion. | 10k seeded runs with 8 clients converge to the server's state; every failure reproduces from its seed. |
| **5. `binc-repo`, local backend** | `Repo`/`DocHandle` over files; port the explorer and the example apps to it, with no direct `Document` use. | All three apps run on the repo API only. |
| **6. Server, network backend, CLI** | `binc-server` (document actors, fsync before acknowledging, checkpoints, path sandboxing, size limits, bounded queues, shared-token auth); network backend in `binc-repo` with reconnect and the sidecar (D10); `binc` CLI rewritten on `binc-repo`; protocol test vectors added to the conformance suite. | Simulator passes against the real server over sockets; two explorers edit one document live; killing the server mid-write loses no acknowledged transaction. |
| **7. Undo, history, presence, types** | SP2 and SP7 proposals; inverses and conditional undo (D8); presence; explorer history features; browser build; document types in the generic tools. | Undo under concurrent editing is covered by the simulator; the explorer runs in a browser against the server. |

## 9. The explorer and the example apps

The explorer is the framework's **reference developer tool**: it opens any binc document, from a file
or a server, and shows everything the format can express. The example apps show what an application
on the framework looks like.

**Architecture:**
- `explorer-core`: app state and a `Command` enum. Its only dependencies are `binc-repo` and `binc`,
  so it is unit-testable without a UI.
- Thin egui views on top.
- Notifications instead of blocking dialogs.
- Repaint when `DocHandle` events arrive.
- A visible-rows list rebuilt when the revision or the set of expanded nodes changes.

**Features, in order:**
1. Parity on `binc-repo`: tree and column views, keyboard navigation, drag-and-drop, open, save,
   import, undo.
2. Real editing: typed attribute editors for every value type; name, type and tag editing; comments.
3. Scale: virtualised tree; search and filter; 100k+ nodes.
4. Framework view: transaction log with authors and messages; experimental ops flagged; document id,
   hash and lease records shown.
5. Collaboration: connect to `binc://` URLs, status, live changes, presence, notices when an edit was
   dropped.
6. History: view the document at any revision (periodic in-memory checkpoints); diffs derived from
   the transactions between two revisions.
7. Browser build via `trunk`.
8. Type-aware views driven by SP7 document types.

**Example apps:** move notes and issues to `examples/`. Rewrite them against `binc-repo` only, so each
works unchanged on a local file or a server URL. That is the framework's main promise, demonstrated.

## 10. Review findings and where they are resolved

| Review finding | Resolution |
|---|---|
| C1 inverse ops missing | SP2; undo moved to phase 7; D7 removes the need for inverses in sync |
| C2 no transaction boundaries | SP1 (revision = number of top-level records) |
| C3 dependent queued transactions | D2: one batch in flight, stop at the first rejection |
| C4 lease persistence, scope, inflation | SP5, D3 |
| C5 duplicate name ids | SP5 (names unique), D3 (renumber on rebase) |
| C6 clamping vs verbatim append | SP6 makes clamping normative; D4 |
| C7 document identity, drift | SP4; `Open` with `doc_id` and hash; `Reset` |
| C8 clients on different versions | D6 |
| C9 decoder hardening | D5, SP3, phase 0 |
| S1 sync waiting on inverses | D7 |
| S2 undo overwrites others' work | D8 |
| S3 coalescing | Fixed for `MoveNode` (2cc9a92); remaining merges are single-field overwrites only, guarded by a property test |
| S4 large documents on open | Chunked `Opened`, checkpoint plus tail |
| S5 waterfall phases | Section 8: vertical slice with exit criteria |
| Minor findings | Seeded simulator (phase 4); sorted output; history checkpoints (§9); compaction (D8); egui spike items (D11); URL scheme (§5); `Snapshot` naming (SP1); paste remapping (needs leases, D3) |

## 11. Open questions for the spec owner

- **24-bit integers.** binc-rs writes `SET_UINT24` and `SET_INT24` values with a length prefix (4 bytes
  for 3 bytes of data), unlike the other fixed-width integers. Keep that layout, or drop the prefix
  before these ops are proposed?
- **Trailing bytes (SP3).** A reader skips fields it doesn't know in a known op. Should it also keep
  them, so that an older tool can rewrite a newer file without losing data? binc-rs currently drops
  them.
- **Dense ids in other readers.** Does the Java implementation, or any reader, index nodes by id in
  an array? Leases make ids sparse (SP5).
- **File-transfer protocol.** Is a plain HTTP file-transfer protocol worth specifying alongside the
  live sync protocol?
- **Conformance vectors.** Do they live in the spec repository or in binc-rs?
- **Existing ops.** Which of binc-rs's current extension ops (tags, comments, typed numbers, checksum)
  should become spec proposals, and which should be dropped?
- **Schemas.** How far should SP7 go: just a type URI, or a schema language?
