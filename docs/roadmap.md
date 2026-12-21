# Roadmap: a real sync server and a real binc explorer

Status: proposal, Dec 2026. Covers the library, protocol, server, CLI and the explorer app. Phases are
ordered by dependency; the explorer's local-editing work can run alongside the server work once the
library foundation (phase 1) has landed.

## 1. Where the code is today

What exists works as a demo, but several things block multi-client use outright:

| Problem | Where | Effect |
|---|---|---|
| Node ids are sequential per document | `NodeIdGenerator`, `Document::new` | Two clients both create node 5. Same for type/attribute/tag name ids. |
| Undo truncates the journal | `Document::undo`, `add_and_apply` | Rewrites shared history; breaks `PersistentClient::current_pos`. |
| `can_replace_last` pops the previous op even if it was already sent | `Document::add_and_apply` | Local journal silently diverges from the server's. |
| `apply` panics on bad input; no cycle check on `MoveNode` | `operation.rs`, `node_store.rs` | One bad op from a peer crashes every client and the server. |
| `Journal::read` stops at the first bad op without saying so | `journal.rs` | Corruption looks like a shorter file. |
| Server path handling is `root + "/" + path` | `cli/src/store.rs` | `../` escapes the served directory. |
| Revision check and append are not atomic | `Store::append_file` | Two clients appending at once can interleave or both "win". |
| Every request re-reads and re-parses the whole file | `Store::get_file_data` | Fine for toys, not for real documents. |
| Clients poll every 5 s; the server never pushes | `Application::check_for_updates` | High latency, wasted work. |
| GUI push-to-server is commented out | `Application::commit` | Collaboration from the GUI does not actually work. |
| Blocking request/response, no handshake, no version, no request ids | `network_protocol.rs` | Can't evolve, can't multiplex, can't push. |

The GUI's problems are mostly architectural, not the toolkit's: state, networking, modal dialogs
(`rfd`) and widgets are all tangled in `Application`, and attribute/type editing is read-only or
commented out.

## 2. Key design decisions (recommendations)

These shape everything else; each has a recommendation and the alternative worth knowing about.

**D1. Sync model: server-ordered log with optimistic clients (recommended), not a CRDT.**
The binc journal is already a single ordered log, so make the server the authority on order. Clients
apply their own edits immediately as *pending*, send them, and when ops from others arrive they
rewind pending, apply the remote ops, and replay pending on top, dropping any that no longer
validate. This is the model Figma and most "server-reconciliation" editors use. It needs no
operational transforms, only that every op can be *validated* against a state and *inverted*.
A tree CRDT (e.g. a move-CRDT) would allow peer-to-peer merging without a server, but costs a lot more
complexity and would diverge from the binc spec. Offline editing still works under D1: pending ops are
replayed on reconnect, and only ops that became invalid are lost (and reported).

**D2. Server applies submissions against head, not against the client's base.**
A submission carries the client's last seen revision but is not rejected for being behind: the server
validates each transaction against its current head and appends it if valid. A transaction is atomic
(all or nothing). This avoids retry storms under load. Rules that make this deterministic:
- `AddNode`/`MoveNode` index is clamped to the parent's child count.
- `MoveNode` into its own subtree is invalid.
- Any op on a missing node is invalid.
- `Set*` on the same node/attribute: last in server order wins.

**D3. Ids come from server-granted leases.**
On connect (and whenever a client runs low) the server grants a block of ids, e.g. 4096, for node ids
and for name ids. Ids stay small varints and spec-compatible, and offline clients can keep creating
nodes until their lease runs out. The node store becomes sparse, so it moves from `Vec` to a hash map.
Two clients may define the same attribute name under different ids; lookups by name pick the lowest
id, and the explorer can offer to merge them later. The alternative is (client id, counter) pairs,
which needs a wire-format change.

**D4. Transport: WebSocket first.** It works from native and from the browser (wasm). The same frames
can run over raw TCP with a length prefix for tools that want it. TLS is handled by `wss://` or a
reverse proxy.

**D5. Encoding: keep binc's own primitives** (`ReadExt`/`WriteExt`, varints) for the protocol
envelope, and embed ops in their exact journal encoding. The server can then append submitted bytes
to the file verbatim, and another binc implementation (e.g. the Java one) can speak the protocol from
a written spec without pulling in serde. Write the spec as `docs/protocol.md` and propose it upstream.

**D6. GUI toolkit: stay on egui (upgraded to current), restructure the app.** See section 6.

## 3. Phase 0: hygiene (small, do first)

- Run CI on `next` as well as `main`; add `cargo fmt --check` and `cargo clippy -- -D warnings`; fix
  the existing warnings.
- Edition 2024 for every crate (`cli` is still 2021).
- Property tests (`proptest`) for op/journal round-trips: write → read gives the same ops, and random
  valid op sequences never panic.
- `cargo-fuzz` targets for `Journal::read` and protocol message decoding.
- Remove the empty `util.rs` and the stray `server/` directory.

## 4. Phase 1: library foundation (`binc`)

The library stays I/O-free (only `Read`/`Write`) and wasm-compatible.

1. **Errors.** One `binc::Error` (`thiserror`). No panics or `expect` on anything derived from input.
2. **Validation.** `Operation::validate(&NodeStore) -> Result<(), InvalidOp>` and a fallible `apply`.
   Add the cycle check for `MoveNode` and the clamping rules from D2. Unknown ops stay no-ops.
3. **Inverses.** `apply` returns the inverse op(s) computed from the state before the change:
   `SetName` → previous name, `MoveNode` → old parent/index, `RemoveNode` → the ops that recreate
   the subtree with its attributes, tags and comments. This powers both undo and client rebasing.
4. **Transactions and undo.** Group ops into transactions (`doc.transact(|tx| { ... })`). Undo appends
   the inverse of the user's last transaction at head instead of truncating the journal; if that
   inverse no longer validates (someone else deleted the node), the undo entry is skipped. History is
   never rewritten.
5. **Sparse node store.** `HashMap<NodeId, Node>` (Fx/ahash), root still id 0. `NodeId` becomes a
   `u64` newtype. Name dictionaries get the same treatment.
6. **Split `Document` from editing state.** `Document` = journal + materialised state.
   An editing `Session` (or the sync client, phase 2) holds the pending queue, undo stack and id lease.
   `can_replace_last` coalescing moves there and only ever touches ops that have not been sent.
7. **Honest journal reading.** `Journal::read` returns the ops plus a report: clean end, truncated
   tail at byte N, or corrupt op at byte N. Verify `Checksum` ops when present. Add a `repair` path
   that keeps the valid prefix.
8. **Spec mode.** Mark which ops are v1 and which are extensions; `WriteOptions { strict_v1 }` refuses
   to write extension ops. This is the "clean v1" separation the README promises.
9. **Builder API.** Merge `Changes` and `NodeBuilder` into one transaction-based builder that defines
   names on demand.

## 5. Phase 2–4: protocol, sync engine, server, client, CLI

### Crate layout after this work

| Crate | Contents |
|---|---|
| `binc` | Format, model, validation, inverses, transactions. No networking. |
| `binc-sync` | Protocol messages and codec; sans-IO client sync engine (pending queue, rebase, leases). Shared by server and clients; wasm-compatible. |
| `binc-client` | Async transport around `binc-sync`: tokio + tungstenite on native, browser WebSocket on wasm. |
| `binc-server` | The server binary (tokio, axum). |
| `binc-cli` | The `binc` command-line tool. |
| `binc-explorer` | The GUI (section 6). |

`binc/src/client.rs` and the old `network_protocol.rs` are deleted at the end of phase 4.

### Phase 2: protocol spec and sync engine (design risk lives here, so simulate first)

Protocol v2 messages. Every frame is `varint type, varint request_id, payload`; the server's push
messages use request_id 0.

| Direction | Message | Purpose |
|---|---|---|
| C→S | `Hello { protocol_version, client_name, auth_token? }` | Handshake. Server answers `Welcome { session_id, server_version, capabilities }` or `Error`. |
| C→S | `ListDocuments { prefix }`, `CreateDocument { path }`, `DeleteDocument { path }` | Document management. |
| C→S | `Open { path, from_rev }` | Returns `Opened { head_rev, ops from from_rev }` and subscribes to the document. A later `Close` ends it. |
| C→S | `Submit { doc, base_rev, client_seq, txn_bytes }` | One transaction. Answered by `Accepted { client_seq, rev }` or `Rejected { client_seq, op_index, reason }`. |
| S→C | `Appended { doc, rev, origin_session, client_seq?, txn_bytes }` | Pushed to every subscriber, including the origin (which uses it as its confirmation). |
| C→S | `LeaseIds { kind, count }` | Answered by `Lease { kind, start, end }`. |
| both | `Presence { doc, selection, ... }` | Ephemeral; broadcast, never stored. |
| both | `Ping` / `Pong`, `Error { code, message }` | Liveness and failures. |

Client sync engine in `binc-sync`, independent of any socket:
- State: `confirmed` document at server rev N, plus a queue of pending transactions.
- Local edit: apply to the view, push onto pending, emit a `Submit`.
- Remote `Appended`: apply pending inverses, apply the remote transaction to `confirmed`, replay
  pending; any pending transaction that fails validation is dropped and reported to the app.
- Own `Appended`: pop the front of pending and advance `confirmed`.
- Reconnect: `Open` from N, resubmit all pending in order.

**Convergence simulator (the key test):** N simulated clients and an in-memory server with random
latency, reordering of delivery, disconnects, and random valid edits (including deliberate conflicts:
delete vs. edit, move cycles, concurrent inserts at the same index). Assert that, once everything is
delivered, every client's state equals the server's and nobody panicked. Build this before any real
networking.

### Phase 3: server (`binc-server`)

- tokio + axum: `GET /ws` (WebSocket), `GET /health`, and optionally `GET /docs/{path}` to download a
  journal. Configured with clap and an optional config file. Logging via `tracing`.
- **One actor per open document**: a task that owns the `Document`, the append-only file handle and
  the subscriber list. All submissions for a document go through its channel, which gives total order
  and removes the append race by construction. Idle actors unload after a timeout.
- **Persistence**: validate the transaction, append its bytes, `fsync` (group commit for bursts), then
  broadcast. Optional checkpoint file (materialised state at rev N) so large journals open quickly.
  Recovery at startup uses the phase-1 journal report: truncate a torn tail and log it.
- **Safety**: paths are relative, normalised, `..` and absolute paths rejected, resolved inside the
  root; message and transaction size limits; bounded per-client queues, so a slow client gets
  disconnected instead of growing memory.
- **Auth**: start with an optional shared token in `Hello`; leave a hook for per-document access
  rules later.
- Tests: the phase-2 simulator pointed at the real server in-process over real sockets; restart in
  the middle of a run; kill during write (torn tail).

### Phase 4: client and CLI

- `binc-client`: connect, open, a stream of events (remote changes, dropped transactions, presence,
  connection state), automatic reconnect with backoff. It doesn't block the caller; the GUI receives
  events over a channel.
- `binc` CLI (rename of `cli`), working uniformly on local paths and `binc://host:port/path` URLs:
  - `info`, `log` (history), `tree`, `show <node>`.
  - `validate` (checksums, corruption report) and `repair`.
  - `convert --strict-v1`.
  - `import xml`, `export json`.
  - `create`, `ls`.
  - `--json` output for scripts and agents.
  - Serving moves to `binc-server`; `binc serve` can stay as a thin alias.

## 6. The explorer (generic binc editor)

### Toolkit decision

| Option | For | Against |
|---|---|---|
| **egui, current version (recommended)** | Already in use; same code runs natively and in the browser (wasm); fits dense data-inspector UIs (Rerun is a large egui app of exactly this kind); virtualised lists via `show_rows`, tables via `egui_extras`; AccessKit support. | Doesn't look native; complex text editing and theming are weaker than web tech. |
| Tauri 2 + web frontend | Richest widget ecosystem (virtual trees, data grids); polished look; the browser build reuses the frontend with `binc` in wasm. | Two languages and an IPC boundary; the most rework. |
| Slint | Declarative UI, good desktop look, small runtime. | Tree/table widgets are mostly custom; licence terms to check. |
| Iced / Dioxus / GPUI | Fine frameworks. | Thinner tree/table support (Iced), webview-based (Dioxus), or API churn and limited platforms (GPUI). |

Recommendation: keep egui and rebuild the app's structure. The current pain comes from how the app
is put together, not from egui. Reconsider Tauri only if a polished, native-feeling end-user product
becomes the goal rather than a generic power-user editor. Spend at most a few days on a spike that
builds the tree view, inspector and history panel on a 100k-node document before committing.

### Architecture

- **`explorer-core`** (no UI dependency, unit-testable):
  - `AppState`: open documents, selection, expanded set, view root.
  - A `Command` enum (today's `GuiAction`, extended) that is the only way to change state.
  - A flattened visible-rows cache for the tree, rebuilt incrementally on change, so large documents
    stay smooth.
- **UI layer**: thin egui views that read the state and emit commands. There are no blocking dialogs
  in core code; errors and dropped-transaction notices go to a notification area.
- **Networking**: `binc-client` on a background task (tokio natively, `wasm-bindgen-futures` on the
  web). Events come in over a channel and call `ctx.request_repaint()`. The 5-second polling goes
  away.
- **Persistence**: window layout and recent files through eframe storage, as today.

### Features, in order

1. **Parity on the new structure.** Tree and column views, keyboard navigation, drag-and-drop move,
   open/save/import, undo/redo on transactions.
2. **Real editing.** Inspector with typed attribute editors for every `AttributeValue`:
   add/remove attribute, change type, edit name, type and tags, comment threads.
3. **Scale.** Virtualised tree; search and filter by name/type/attribute/tag; tested on 100k+ nodes.
4. **History.** Journal timeline with snapshots; read-only view of the document at any revision;
   diff between two revisions; create snapshot ("commit").
5. **Collaboration.** Connect dialog for `binc://` URLs; connection status; live remote changes;
   presence (who is in the document and what they have selected); notices when your pending edits
   were dropped.
6. **Multiple documents**: tabs, plus copy/paste of subtrees between documents.
7. **Web build** via `trunk`: local files through the file picker or drag-drop, remote documents
   through WebSocket.
8. **Type-aware views (later).** Optional per-type display templates, e.g. show a "note" node as a
   card. Fold the `binc-notes` and `binc-issues` demos in as such views, or move them to `examples/`.

## 7. Suggested order and parallelism

```
Phase 0 hygiene
  └─ Phase 1 library foundation
       ├─ Phase 2 protocol + sync engine + simulator
       │    └─ Phase 3 server
       │         └─ Phase 4 client + CLI ──┐
       └─ Explorer steps 1–4 (local) ──────┴─ Explorer steps 5–8 (collaboration, web)
```

The work that carries the most risk is in phase 1 (inverse ops for `RemoveNode`, validation rules) and
phase 2 (rebase semantics). The simulator is how both get checked, so treat it as a deliverable,
not an afterthought.

## 8. Open questions for the owner

- Does protocol compatibility with the Java implementation matter? It decides how formally to
  specify D5 and whether to upstream it.
- Should extension ops (tags, comments, typed numeric attributes) be proposed for spec v2, or stay
  local to this implementation?
- Is a browser client a real goal? It strengthens the egui and WebSocket choices.
- Is per-document access control needed in the first server version, or is a shared token enough?
