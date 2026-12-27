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
| **Example apps** | | `binc-todo` and the web client `binc-leptos`, in repositories of their own: they show how to build on the framework. |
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

**Round 1 (SP1, SP3–SP6, SP8 and the protocol outline) is accepted:** see
[spec-proposals/](spec-proposals/README.md). Where this roadmap and a proposal differ, the proposal is newer.

Each proposal is a short document in `docs/spec-proposals/` with:
- the problem it solves;
- the exact wire layout;
- normative semantics;
- compatibility with v1 files and readers;
- test vectors.

The table also gives the order in which they block the work.

| # | Proposal | Why | Blocks |
|---|---|---|---|
| SP1 | **Transactions.** An informational header operation before the grouped ops, with count, transaction id, time, author and message. An op outside a transaction is its own transaction. **Revision = number of ops from the start of the file.** | Atomic transactions on disk, in replay and in the protocol, readable by v1 readers. Gives history and undo their unit. | Phase 2 |
| SP2 | **Missing ops so every op can be inverted.** `RemoveAttribute`; clearing a type; tags as a set (adding an existing tag is a no-op); comments with ids, plus `RemoveComment`. | Undo and rebasing need inverses, and today several ops have none (review C1). | Phase 7 (undo) |
| SP3 | **Operation size.** Readers parse a known op inside its declared size and skip trailing bytes; lengths inside an op may not exceed it. | Forward compatibility and safe decoding. A clarification, already implemented. | Phase 0 |
| SP4, SP12 | **Identity and hash.** A UUID in the root attribute `binc.id`, and a hash of the ops, which starts again at each `Checkpoint`. | Detects a path reused for a different document, and silent drift. Makes `validate` meaningful. | Phase 2 |
| SP5 | **Id allocation.** Ids in files stay contiguous, and names are unique. Ids from 2^31 are aliases: a client uses them until the server assigns the real id, and they never appear in a file. | Multi-writer ids without a format change (review C4, C5). | Phase 4 |
| SP6 | **Apply semantics.** Defines the `Move Node` index (decided: after removal) and which ops are invalid. | Every implementation computes the same tree from the same file (review C6). | Phase 2 |
| SP7 | **Document type declaration (optional schema).** A standard root attribute naming the document type (a URI). Schema format deferred. | Lets generic tools (explorer, validator, server) know what kind of document they hold. | Phase 7 |
| SP8 | **Operation ids.** Ranges that tell a reader whether an unknown op is safe to ignore, and one for experiments. | Old and new readers of one document (review C8). | Phase 2 |
| SP13 | **Snapshots.** An operation that marks a version of the document, such as when it was saved, with a name. Undo never removes one. | People think in versions, not in transactions. SP1 had wrongly replaced it with empty transactions. | Done 2026-12-22 |
| PA | **Live sync protocol appendix** (section 5), versioned separately from the format. | Lets any implementation talk to any server. | Phase 4 |

Deliberately **not** proposed for the format: unconfirmed (offline) edits are kept in a **sidecar
file** next to the document (D10), so the format stays a plain confirmed journal.

**Before approval:** experimental ops use ids in a reserved experimental range. Still to do: `binc
validate` flags files containing them, and an option to refuse writing them.

## 5. Protocols on top of the format

### Layering

| Layer | Defines | Changes |
|---|---|---|
| **Format** (spec) | Primitives, ops, transaction records, apply semantics (SP6), document identity. | Rarely; files must stay readable. |
| **Protocol N** (appendix) | Transport, framing, messages, session state, server behaviour. Uses the format's encoding and its revision numbering (SP1). | Independently, with its own version; a breaking change is a new protocol version. |
| **Conventions** (idea, below) | How certain kinds of data are usually stored, such as events, tasks and people. | Independently, each with its own name and version. |
| **Local state of an implementation** | Sidecars, caches, checkpoints. | Freely; nothing interoperates on it. |

A protocol may reference anything in the format, but the format never references a protocol.
Candidates:
- **Live sync protocol** (below): the one binc-rs needs.
- **Plain file-transfer protocol:** fetch a journal, or the records from revision N, and append
  records, over HTTP. Simple enough for scripts and static hosting. Worth specifying only if someone
  needs it.

A test for whether something belongs in the format: would a file still need it with no network at
all? Transactions and document identity pass that test. Id aliases, session ids, in-flight state and
presence do not.

### Conventions for data

**Idea of the spec owner, 2026-12-23. There is a [draft](conventions.md), which is decided.** A layer above the format, next to the protocols: how
certain kinds of data are usually stored, such as calendar entries, tasks and people. Conventions are shared between applications:
- Several calendar applications work with the same data.
- One application uses several kinds, so a planning application reads and writes the entries and people of the others.

Like the protocols, conventions use the format, and the format never refers to them. A generic tool shows such data without knowing them.

What helps already: types and attributes have names, `binc.type` ([SP7](spec-proposals/sp7-document-type.md)) names the kind of a document,
and applications that change only what they know leave the rest as it is.

Decided on 2026-12-23:
- **Names:** `binc.` for the spec owner's, a domain in reverse for those of others, and no dot for what is private to an application.
- **An application may change what it knows** in the documents of others.
- **No versions:** a convention only grows, and what doesn't fit gets a new type.
- **The meaning of the fields** comes from iCalendar and vCard.
- **Written down** as text with example files, without a language for schemas.
- **References** to a node are a type of attribute, also to nodes of other documents ([SP17](spec-proposals/sp17-references.md)). Each document has a list of its sources, so that a planning tool can use the people of an
  address book, for example. Built on the same day.

The first step, tasks and people in `binc-todo` with somebody assigned to a task, is built, and both have [example files](conventions.md#example-files). So do [events](conventions/event.md), and the crate `binc-conventions` finds when they take place. No application uses those yet.

### Live sync protocol

The draft is in [spec-proposals/live-sync-protocol.md](spec-proposals/live-sync-protocol.md). It will
come with **protocol test vectors**: recorded message exchanges and the
expected resulting journals, so that other implementations can check themselves. They are in
[`conformance/`](../conformance/README.md#the-protocol).

Documents can be renamed, moved and deleted on a server since 2026-12-23, with a trash ([SP18](spec-proposals/sp18-move-and-delete.md)). Rights for each folder are still missing.

## 6. Design decisions (binc-rs and framework)

**D1. The server orders edits; clients apply their own edits optimistically.** No CRDT: a CRDT
would cost exactly the implementability that sets binc apart. Clients apply local edits immediately,
then rebase them when edits from others arrive.

**D2. Submissions apply against head, one batch in flight.** This is ShareDB's rule, and it removes
the "dependent queued transactions" problem (review C3) without an epoch mechanism. A client batches
all pending transactions into its next `Submit` as soon as the previous one is answered, so
throughput stays fine.

**D3. The server assigns ids; clients use aliases until then (SP5).** A client gives new nodes and names
an alias, a high number that never appears in a file. The server replaces it with the next free id when
it accepts the transaction, or with the existing id if a name is already defined. Files stay contiguous,
and an offline client can create any amount. `DocHandle` keeps resolving an alias after the real id is
known, so apps can keep using it; comparing ids goes through `DocHandle`.

**D4. One operation encoding everywhere.** The journal, the protocol and the conformance vectors all
use the spec's encoding. The server rewrites id aliases and out-of-range indexes before it stores
a transaction, so files only contain ops that are valid under SP6.

**D5. Hardened decoders in the library.** Every length is checked against the bytes left in the
enclosing op or frame before allocating, and every op is parsed inside its declared size (SP3). Both
apply to files and to the network.

**D6. Version policy.** Two independent axes:
- **Protocol version.** Negotiated in `Connect`/`Connected`, with a range of versions; a server may support several.
- **Format op set.** The server stores ops it doesn't know as they are and passes them on. A client that
  finds ops it doesn't know in a document opens it read-only, unless they are informational (SP8).

A protocol upgrade never requires rewriting files.

**D7. The sync engine starts with two copies.** It keeps the confirmed document at server revision N
plus a queue of pending transactions. The view is a clone of the confirmed document with pending
replayed on top, rebuilt once per batch of incoming remote changes. Rebasing then needs no inverse
ops, which keeps SP2 off the critical path. Inverses replace the clone later, as an optimisation.

**D8. Undo is per user and conditional.** Undo applies the inverse of the user's own last
transaction at head. It skips any field whose current value is no longer what that
transaction set, so it never overwrites someone else's later change. Moves are undone relative to a
sibling, not to a stored index. Undo marks a comment as removed (SP14). Undo never rewrites history. Unshared local files can be compacted on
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

- Reads and transactions are synchronous and local: they work the same in a window, a CLI or a
  server.
- Network I/O runs in the background: tokio natively, `wasm-bindgen-futures` in the browser. Events
  arrive on a channel.
- **Storage backends:** plain file (append-only where possible, and locked, so that there is a single writer);
  browser storage on wasm; server.
- Several processes collaborating on one document go through a server, not a shared file.
- **Moving between file and server:**
  - `repo.share(path, url)` uploads a local file as a server document.
  - `doc.save_as(path)` writes a server document out as a plain file.
  - Offline edits to a server document live in a sidecar file (D10) and are submitted on reconnect.

**D10. A sidecar file holds offline state.** Next to a locally cached server document:
- pending (unconfirmed) transactions;
- the server URL and document id.

This is sync-protocol state, so it stays out of the format (layering rule, section 1). The sidecar uses the same record
encoding.

**D11. GUI toolkit: GPUI.** The explorer was written again with it, and on 2026-12-23 the older one with egui and its two example
apps were removed. With them went the version of the explorer for browsers. The reasons for egui at the time are in revision 1 of this
roadmap, in git history. Web pages use `binc-repo` directly, as `binc-leptos` does.

**D12. Performance is a high priority in the format and the protocol.** Every proposal says what it costs with large documents, and
measures it. In particular, nothing may force all data through one serial stream, because processors get more cores, but a single
one hardly gets faster:

- **Compression** is in independent parts of limited size, which can be packed and unpacked in parallel. Never one stream for a file or
  for a large value.
- **Hashes** of large data should be trees or lists of independent parts, not one long chain.
- Lengths come before contents, so that a reader can skip parts and find where the next ones start.
- It must stay possible to read a part of a document without the rest, even if programs don't do that yet.

The hash of a document was a chain of SHA-256 at first, where each operation needs the result of the one before. Since
[SP12](spec-proposals/sp12-checkpoints.md) it starts again at every checkpoint. [Throughput](throughput.md) lists every other serial step, what it costs, and
why it stays.

## 7. Crate layout

There is also a web client outside this repository, `binc-leptos`. It uses `binc` and `binc-repo` by path, and is the first
user of `binc-repo` in a browser.

| Crate | Contents | Depends on |
|---|---|---|
| `binc` | Format, model, validation, SP6 apply rules, transactions, hardened codec, and `Replica`: a confirmed document with pending edits on top (D7). No I/O beyond `Read`/`Write`; wasm-compatible. | – |
| `binc-protocol` | Live sync protocol: messages, and the sans-IO client and server engines. No I/O; the server's storage is a trait. Another protocol would get its own module. | `binc` |
| `binc-repo` | `Repo`/`DocHandle`, storage backends, one network backend per protocol (feature-gated per platform). Apps don't see which protocol is used. | `binc`, `binc-protocol` |
| `binc-server` | Server binary and library: tokio and axum, one actor per document. | `binc`, `binc-protocol` |
| `binc-cli` | `binc` tool (local paths and server URLs, both through `binc-repo`). | `binc-repo` |
| `binc-conformance` | Test vectors (data only) and a runner. | `binc`, `binc-protocol` |
| `binc-explorer` | Generic editor and developer tool, which also knows the types of the [conventions](conventions.md). It is written with GPUI, in `explorer/`, which is a workspace of its own. | `binc-repo`, `binc-view` |

The old protocol is gone since the web client was moved to the new one, 2026-12-22. What a page still lacks is storage:
changes that were not sent are lost when it is closed, after a warning.

## 8. Phases and exit criteria

The order is a vertical slice: a working shared document early, the harder features after.
Spec proposals are drafted ahead of the code that needs them, so the spec owner has time to decide.

| Phase | Work | Exit criterion |
|---|---|---|
| **0. Hygiene and hardening** | CI on `next` and `main` with fmt and `clippy -D warnings`; edition 2024 everywhere; property tests for op round-trips; fuzz targets for the journal and the protocol decoder; bounded decoders and the size-field rule (D5, SP3); `write_all` in the old store. | Fuzzers run 1 h with no crash or oversized allocation; CI green. |
| **1. Spec proposals, round 1** | Draft SP1, SP4, SP5, SP6 and the live sync protocol outline; hand them to the spec owner. **Done 2026-12-21.** | The spec owner has accepted, changed or deferred each one. |
| **2. Library foundation** | Error type; validation with SP6 semantics; sparse node store with `Option<NodeId>` instead of sentinels; transaction records (SP1); document id and journal hash (SP4); journal read report (clean, torn tail, corrupt); keeping unknown trailing bytes (SP3); a repair step for files from earlier versions that SP6 makes invalid (type 0 with a name, a move one past the end); one builder API replacing `Changes` and `NodeBuilder`. **No inverses yet.** **Done 2026-12-21.** | Random op sequences never panic; v1 golden files round-trip byte for byte; torn-tail recovery drops whole transactions. |
| **3. Conformance suite v0** | Test files with the expected tree in a canonical text dump, in [`conformance/`](../conformance/README.md): v1 files (one of them written by the Java implementation), invalid operations, transactions, and later extensions; an independent reference reader in Python; a runner for any implementation. **Done 2026-12-21.** | binc-rs, the Python reader and, for v1, the Java implementation pass; the dump format and vectors are documented. Where they live (spec repo or here) is the spec owner's choice. |
| **4. Protocol and sync engine** | `binc-protocol`; the sans-IO engine (D2, D3, D7); deterministic simulator: seeded, simulated clock, latency, reordering, disconnects, conflicting edits, name races, lost replies. **Done 2026-12-21,** not used by the apps and the server yet. | 10k seeded runs with 8 clients converge to the server's state; every failure reproduces from its seed. |
| **5. `binc-repo`, local backend** | `Repo`/`DocHandle` over files; port the explorer and the example apps to it, with no direct `Document` use. **Done 2026-12-21.** | All three apps run on the repo API only. |
| **6. Server, network backend, CLI** | `binc-server` (document actors, fsync before acknowledging, checkpoints, path sandboxing, size limits, bounded queues, rejecting without replaying the whole journal, shared-token auth); network backend in `binc-repo` with reconnect and the sidecar (D10); `binc` CLI rewritten on `binc-repo`; protocol test vectors added to the conformance suite. **Done 2026-12-21,** with these changes: one thread handles all documents, on tokio without axum, since the work for a message is short; and there are no checkpoints, since a document is read whole when it is opened (see the measurements in `server/tests/speed.rs`). | Simulator passes against the real server over sockets; two explorers edit one document live; killing the server mid-write loses no acknowledged transaction. |
| **7. Undo, history, presence, types** | SP2 and SP7 proposals; inverses and conditional undo (D8); presence; explorer history features; browser build; document types in the generic tools. **Done 2026-12-22,** and comments with ids in phase 11. | Undo under concurrent editing is covered by the simulator; the explorer runs in a browser against the server. |
| **8. Images, binary data and arrays** | [SP10](spec-proposals/sp10-binary-and-arrays.md): the values and operations, undo of ranges, a rule for old positions in the live sync protocol, memory that is shared between snapshots, test files, the Python reader, pictures and tables in the explorer. **Done 2026-12-22.** | The simulator converges with overlapping updates and splices; painting on a 4K image stays fluent, measured. |
| **9. Throughput** | Profile the format and the protocol with large documents (many small operations, long histories, large arrays, large uploads), on one core and on several: reading, writing, replaying, validating, hashing, compressing, and catching up over the network. Find everything where the **design** and not the code sets the limit, starting with the hash chain of SP4, and propose changes (D12). Before v1.1 is published, because it gets hard to change afterwards. **Done 2026-12-22,** see [Throughput](throughput.md). The hash was the only design limit worth changing, and was changed on the same day ([SP12](spec-proposals/sp12-checkpoints.md)). | A benchmark that anyone can run, with its results in the documentation. For every serial step that remains, it is written down what it costs and why it stays. |
| **10. Compaction** | [SP11](spec-proposals/sp11-compaction.md), once it is accepted: `binc compact`, the setting of the server, and the rule for changes with an unknown answer. **Done 2026-12-22.** | The simulator compacts at random moments, and no change is lost or made twice. |
| **11. Comments** | [SP14](spec-proposals/sp14-comments.md), see [below](#comments): operations with ids, undo, the live sync protocol, the API, the explorer. **Done 2026-12-22.** | Two people comment, answer and remove at the same time, also without a connection, and the simulator converges. Undo works for every comment. Nobody who has logged in can write under another name. |

**In progress:** a [new command line](cli.md) with interactive browsing of servers, of which all but the installation is built: it finds, shows and edits documents, live with others, and shows their history, and has commands with JSON for scripts. [SP15](spec-proposals/sp15-document-lists.md), which it needs for that, is built as well.

### Comments

Planned and built on 2026-12-22.

**Before,** binc-rs read comments from old files (operation 49) and didn't write them. They had no ids, so nothing could remove or change one, an answer
pointed at a position in a list, and undo stopped at them if there was a snapshot after them. No application showed their text.

**Decided**
- Comments have ids, counted like those of nodes, and are in one list next to the nodes. An answer has a parent. The four operations have ids from
  163 to 166, so older programs can skip them, and undo never removes operations that a program doesn't know.
- They are operations of their own, and part of the format. The alternative was ordinary nodes with a type such as `binc.comment`, which would need nothing new in the
  format. But those would be among the children of a node, where every application has to filter them out, and they would change the indexes.
- Old comments (operation 49) don't matter, because no files with them are in use. Operation 49 isn't read any more, and nothing was
  converted. Its id can be used again.

**Work.** All of it is done, the last one in phase 10.
1. The proposal.
2. Library: operation 49 goes, comments by id next to the nodes, undo that never removes unknown operations, validation, `Transaction` methods, steps for undo, and differences for the history.
3. Protocol: aliases for the ids of new comments, the author set by the server, and comments in the simulator.
4. Conformance suite: comments in the `.tree` format, test files, exchanges, and both Python readers.
5. `binc-repo` and the explorer: a list of the comments on the selected node, with answers and resolving, and a mark in the tree on nodes that have some.
6. Compaction: the state that it writes includes comments. SP14 has what that means for [SP11](spec-proposals/sp11-compaction.md).

**Not part of it**
- Letting somebody comment but not edit. The server has no permissions of that kind yet, only who may log in.
- Mentioning people, and telling them about it. That is for applications.

## 9. The explorer and the example apps

The explorer is the framework's **reference developer tool**: it opens any binc document, from a file
or a server, and shows everything the format can express. The example apps show what an application
on the framework looks like.

**Architecture:**
- `explorer-core`: app state and a `Command` enum. Its only dependencies are `binc-repo` and `binc`,
  so it is unit-testable without a UI.
- Thin views on top, with GPUI (D11).
- Notifications instead of blocking dialogs.
- Repaint when `DocHandle` events arrive.
- A visible-rows list rebuilt when the revision or the set of expanded nodes changes.

**Features, in order:**
1. Parity on `binc-repo`: tree and column views, keyboard navigation, drag-and-drop, open, save,
   import, undo.
2. Real editing: typed attribute editors for every value type; name, type and tag editing; comments.
3. Scale: virtualised tree; search and filter; 100k+ nodes.
4. Framework view: transaction log with authors and messages; experimental ops flagged; document id,
   and hash shown.
5. Collaboration: connect to `binc://` URLs, status, live changes, presence, notices when an edit was
   dropped.
6. History: view the document at any revision (periodic in-memory checkpoints); diffs derived from
   the transactions between two revisions.
7. Browser build. The old explorer had one, the new one doesn't.
8. Type-aware views driven by SP7 document types.

**Example apps:** `binc-todo` works unchanged on a local file or a server URL, written only against `binc-repo`. That is the framework's
main promise, demonstrated. The first two, notes and issues, were removed with egui (D11).

## 10. Review findings and where they are resolved

| Review finding | Resolution |
|---|---|
| C1 inverse ops missing | SP2; undo moved to phase 7; D7 removes the need for inverses in sync |
| C2 no transaction boundaries | SP1 (header operation; revision = number of ops) |
| C3 dependent queued transactions | D2: one batch in flight, stop at the first rejection |
| C4 lease persistence, scope, inflation | No leases: the server assigns ids (SP5, D3) |
| C5 duplicate name ids | SP5 (names unique), D3 (the server reuses the existing id) |
| C6 clamping vs verbatim append | No clamping in files (SP6); the server corrects indexes before storing (D4) |
| C7 document identity, drift | SP4, SP12; `Open` with `doc_id` and hash; `Reset` |
| C8 clients on different versions | D6 |
| C9 decoder hardening | D5, SP3, phase 0 |
| S1 sync waiting on inverses | D7 |
| S2 undo overwrites others' work | D8 |
| S3 coalescing | Fixed for `MoveNode` (2cc9a92); remaining merges are single-field overwrites only, guarded by a property test |
| S4 large documents on open | Chunked `Opened`, checkpoint plus tail |
| S5 waterfall phases | Section 8: vertical slice with exit criteria |
| Minor findings | Seeded simulator (phase 4); sorted output; history checkpoints (§9); compaction (D8); egui spike items (D11); URL scheme (§5); `Snapshot` naming (SP13); paste remapping (id aliases, D3) |

## 11. Open questions for the spec owner

- **File-transfer protocol.** Is a plain HTTP file-transfer protocol worth specifying alongside the
  live sync protocol?
- **Conformance vectors.** Do they live in the spec repository or in binc-rs?
- **Existing ops.** Decided in [SP9](spec-proposals/sp9-frozen-operations.md): tags, numbers and UUIDs are decided, and
  unsigned 24-bit integers are only read. Signed ones are in SP10.
- **Logging in** is built as in [login.md](login.md), for any OpenID Connect provider. It still has to be tried with a
  real one.
- **Conventions for data** that applications share, such as tasks, events and people: see [section 5](#conventions-for-data).
- **Schemas.** How far should [SP7](spec-proposals/sp7-document-type.md) go? Accepted: just a type URI for now.
