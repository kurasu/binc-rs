# Technical review of `docs/roadmap.md`

Reviewed Dec 2026 against the code on `next` (4976b34).

> **Status:** this review covers roadmap revision 1. Its findings are incorporated into revision 2;
> [roadmap.md, section 10](roadmap.md) maps each one to its resolution. Kept as the rationale for those changes.

## Verdict

The overall direction holds up: a server-ordered log, a single owner task (actor) per document,
WebSocket transport, sync logic kept free of networking code ("sans-IO"), and a convergence simulator
written before any real networking. The token-in-`Hello` choice is also right, because browser
WebSockets cannot set custom headers.

But the plan is not ready to execute. It assumes the binc operation set can express everything it
needs, and it cannot:
- inverse operations need ops that do not exist yet;
- atomic transactions need boundaries that neither the journal nor the protocol has;
- id leases need state that nothing persists.

All three are **wire-format decisions**. They belong in the plan's design decisions, not inside
phase 1, because they decide how much can stay spec v1.

Three more design gaps would cause silent divergence or lost data in production:
- dependencies between a client's pipelined transactions;
- duplicate name ids;
- no way to identify a document or detect that a client has drifted from it.

Findings are ranked: **critical** (revise the plan before starting), **significant** (address in the
plan), and **minor**.

## 1. Fact check of the roadmap's "where the code is today"

Every row in the roadmap's table is accurate. Checking it turned up more problems that belong in the
table:

| New finding | Where | Notes |
|---|---|---|
| **Coalescing `MoveNode` corrupts saved files today.** | `document.rs:92`, `operation.rs:620`, `node_store.rs:94` | `move_node` changes the target index when moving within the same parent, so "last move wins" is not equivalent to replaying both moves. Confirmed with a throwaway test: add 4 nodes, move node 1 to index 3, then to index 1. The in-memory order is `[2,1,3,4]`; after save and reload it is `[1,2,3,4]`. This is a bug in the current code, independent of the roadmap. |
| Decoders allocate whatever size the input claims | `readwrite.rs:441` (`read_string`), `:482` (`read_bytes`), the `*_array` readers | `vec![0; length]` from an untrusted varint. One small message can make a server allocate gigabytes. Size limits on frames (roadmap phase 3) don't fix this: a 1 KB frame can still claim a 4 GB string. |
| Op reader ignores the op's `size` field for known ops | `operation.rs:223` onward | Only unknown ops use `size`. If a future version adds a trailing field to a known op, older readers lose their place in the stream. A payload shorter than `size` does the same. The roadmap's claim that the framing gives forward compatibility only holds once the reader parses each known op inside its declared size and skips any bytes left over. |
| `file.write(&data)` instead of `write_all` | `cli/src/store.rs:100` | A partial write would be silently accepted. |
| Appended bytes are never decoded or validated | `Store::append_file` | A client can append any bytes to a shared file. |
| Tags are a list that allows duplicates, not a set | `node_store.rs:186` | `SetTag` twice, then one `RemoveTag`, removes both. This matters for inverses (finding C1). |
| Comment replies point at a list position | `comments.rs`, `AddComment.response_to` | Removing a comment, which undo would need, would break the reply links. |

## 2. Critical findings

### C1. Inverse operations need operations that don't exist

Phase 1 item 3 says `apply` returns the inverse of each op. With the current op set, several ops have
no inverse:

| Op | Missing inverse |
|---|---|
| `SetAttribute` on a node that didn't have that attribute | No `RemoveAttribute` op. |
| `SetType` when the type was `None` | No way to clear a type. |
| `Define*Name` on an id that was undefined | No undefine. Arguably fine: leave the name defined. |
| `AddComment` | No `RemoveComment`. Comments would need stable ids (see the comments row in section 1). |
| `SetTag` when the tag was already present | `RemoveTag` removes every copy, so the inverse removes too much. Tags need set semantics. |
| `RemoveNode` | Rebuilt from `AddNode` plus per-field sets. Comments can't be recreated with their authors and reply structure without a richer op. |

**Consequences:**
- Undo, and any rebase that relies on inverses, requires *new wire ops*.
- That conflicts with phase 1 item 8 (strict v1 mode). A document edited with undo might not be
  writable as v1 at all.

**Recommendation:** add a decision D7, "op set changes", that lists the new ops and gives them
proper semantics before phase 1 starts:
- `RemoveAttribute`;
- `ClearType`, or `SetType` with an "unset" value;
- tags as a set;
- comments with ids, plus `RemoveComment`.

Then decide whether strict v1 is a write-time export option (lossy) or a property of the document.

### C2. Transactions have no boundaries in the journal or the protocol

D2 makes transactions atomic, and undo works on transactions. But the plan writes transactions to
disk and to clients as a plain run of operations:
- **Torn writes.** Recovery "truncates a torn tail" at an op boundary, so a crash in the middle of a
  transaction keeps half of it.
- **Replay and history.** A reopened document or a joining client can't tell where one transaction
  ends and the next begins. The explorer's history view and per-transaction diffs can't either.
- **"rev" means two things.** It is used both as an op count and as a transaction count. `Open
  { from_rev }` must be unambiguous.

**Recommendation:** add a transaction framing op to the format. Either a wrapper op that contains the
transaction's ops (cleanest: it is atomic to read, and its size field covers the whole transaction), or
an end marker carrying author, time and an optional message, which would also absorb today's
`Snapshot` op. Define rev as the op count.

### C3. Pipelined transactions depend on each other

A client sends transaction 1, then transaction 2, which was built on top of 1. If the server rejects
1, it still evaluates 2 against head:
- If 2 references something 1 created, it fails too. That is noisy, but safe.
- If it doesn't, 2 is accepted without the edit the user made just before it. For example, "rename
  then move" becomes "move only". That is silent loss of intent.

**Recommendation:** after rejecting a transaction from a session, the server rejects every later
transaction from that session until the client acknowledges the rejection (an epoch number). The client
rebases its remaining queue and resubmits. Add this rule to the protocol table and to the simulator.

### C4. Id leases need persistence, scoping and size limits

D3 leaves out several things:
- **Persistence.** If the server forgets leases on restart, it re-grants a range an offline client
  still holds. Leases must be durable. A lease op in the journal makes the file self-describing: the
  next lease starts after the highest lease end, and any binc tool can see it.
- **Scope.** Leases are per document, starting above the highest existing id. The plan doesn't say
  this.
- **Id inflation.** Ids below about 1M fit in 3 bytes (commit cb7bd03). Handing 4096 ids to every
  connection burns through that range after about 250 sessions, even if most create nothing. Grant
  leases on first use, size them to demand, and give back unused remainders on clean disconnect.
- **Exhaustion offline.** A large paste can exceed the lease. The client needs a defined fallback,
  such as temporary local ids remapped on reconnect, or refusing with a clear message.
- **Sentinel collision.** `NO_NODE` is `0xFFFFFFFF`, which is inside the `u64` id space. Use
  `Option<NodeId>` instead of the sentinel.
- **Other implementations.** The Java implementation (or any reader that, like this one today,
  indexes nodes by id in an array) would allocate memory for every id up to the highest one. Add this
  to the open questions.

### C5. Duplicate name ids make the data ambiguous

D3 accepts that "color" may exist as attribute 5 and attribute 4100, with lookups picking the lowest
id. A node can then hold both, with different values:
- An app reading by name gets one at random.
- A generic editor shows two "color" rows.

That is a data-model defect, not a cosmetic one.

**Recommendation:** names stay unique.
- The server rejects a `Define*Name` whose name already exists under another id.
- The client, when rebasing, renumbers its own pending ops to the existing id. It owns those ops, so
  this is a simple local rewrite, not operational transformation.

This adds one reject-and-retry path, but only for the rare race where two clients define the same
new name at once.

### C6. Clamping conflicts with appending bytes verbatim

D2 clamps out-of-range insert indexes when an op is applied. D5 stores submitted bytes as they are.
Together they mean the journal keeps ops with indexes that are out of range, valid only under this
implementation's clamping rule. A strict reader, such as the Java implementation or a future spec
validator, would reject them.

**Recommendation:** pick one:
- (a) Write clamping into the spec as normative behaviour.
- (b) Have the server normalise clamped ops before appending, and give up appending verbatim for
  those ops.

Option (a) is cheaper and keeps D5.

### C7. No document identity, no drift detection

**Identity.** A path is not an identity. If a document is deleted and recreated at the same path, a
reconnecting client's `Open { from_rev: N }` silently mixes two histories. The same happens if a
server is restored from an older backup and the client is now ahead of it.

**Drift.** Nothing detects a client whose state has drifted from the server's, which is exactly what
the `MoveNode` coalescing bug causes today.

**Recommendations:**
- Give each document a UUID, created with the document and stored in the file (the format already has
  a UUID attribute type). `Open` checks it.
- Include a running hash of the journal (blake3 is already a dependency) in `Opened` and `Appended`.
- Clients that detect a mismatch reload instead of drifting.
- The same hash works as an integrity check in `binc validate`.

### C8. No policy for clients running different versions

A newer client may submit an op that the server and older clients only know as `UnknownOperation`.
The server can't validate it. Newer clients apply it, older clients ignore it, and they silently
diverge.

**Recommendations:**
- Negotiate the op set in `Hello`/`Welcome` (capabilities).
- The server rejects ops outside the negotiated set.
- Clients refuse to edit, or open read-only, a document containing ops they don't understand.

### C9. Decoder hardening belongs in the library

Size limits in the server (phase 3) don't protect the decoders (section 1). Move this work into
phase 1:
- Bounded reads: cap every length against the remaining frame or op size.
- Parse known ops inside their declared `size`, skipping any trailing bytes.
- Use `with_capacity` only after the length has been checked.

The fuzz targets in phase 0 will find these quickly once they exist.

## 3. Significant findings

### S1. Don't make sync wait for inverses

The sync engine's rebase is planned as "undo pending via inverses, apply remote, replay pending". That
puts the riskiest library work (C1) on the critical path to a working server. The text is also unclear
about whether "confirmed" is a separate copy of the document.

**Recommendation:** start with two copies:
- Keep `confirmed` as a real document at server rev N.
- On a remote change, apply it to `confirmed`, then rebuild the view by cloning `confirmed` and
  replaying pending.
- Process all remote messages that arrived within one UI frame together.

The clone costs time proportional to document size per batch. That is fine for documents in the tens
of thousands of nodes. Switch to inverses later, as an optimisation, once C1 is settled. Inverses are
then needed only for undo, which can ship after collaboration works.

### S2. Undo in a shared document can overwrite other people's work

"Append the inverse at head; skip it if it doesn't validate" handles deleted nodes. It doesn't handle
inverses that still validate but are wrong:
- Undoing a rename restores the old name over a later rename by someone else.
- Undoing a move restores a stored index that now points at a different position.

**Recommendation:** each undo step remembers what it set, and becomes a no-op for any field whose
current value is no longer that ("compare-and-set"). For moves, use a target expressed relative to a
sibling instead of a raw index. Write this policy into phase 1 item 4, and add undo under concurrent
editing to the simulator.

### S3. Coalescing needs redefining, not just moving

The roadmap moves `can_replace_last` into the session and limits it to unsent ops. That is necessary
but not sufficient: `MoveNode` coalescing is wrong even locally (section 1).

**Recommendations:**
- Fix the current bug now. A small, separate change: drop the `MoveNode` case.
- Allow only coalescing that is provably equivalent to replaying both ops: setting the same field on
  the same node.
- Make "coalescing then replaying equals the cached state" a property test.

### S4. Opening large documents

`Opened` sends the whole history in one message. Large journals would hit WebSocket message limits and
memory spikes.

**Recommendations:**
- Stream the history in chunks with flow control, or download it over HTTP (the roadmap already
  mentions `GET /docs/{path}`), then subscribe from the downloaded revision.
- With the checkpoint file, send the checkpoint plus the tail, not the full history.

### S5. Phasing is waterfall-shaped, with no exit criteria

Phase 1 holds nine items, several of them breaking and two of them hard (inverses, `RemoveNode`
recreation). Nothing usable comes out of the server work until phase 4.

**Recommendation:** cut a thin vertical slice first:
1. Phase 0, plus the decoder hardening (C9) and the `MoveNode` fix (S3).
2. The format decisions D7 and C2, with a written spec change.
3. A minimal phase 1: errors, validation, sparse store, transaction framing, document id. No inverses
   yet.
4. Sync engine with two copies (S1) and the simulator, covering C3, C4 and C5.
5. Server, client, and explorer collaboration.
6. Inverses, shared-document undo (S2), history and the remaining explorer features.

Give each phase a concrete exit criterion. For example: "the simulator converges for 10k seeded runs
with 8 clients, delays, reordering and disconnects", or "the explorer opens a 100k-node document in
under 1 s".

## 4. Minor findings

- **Seeded simulator.** It must be deterministic: seeded RNG, simulated clock, failing seed printed.
  A proptest state machine gives shrinking, so failures reduce to small cases.
- **Hash map iteration order.** It is random. Anything that lists or exports nodes must sort, or tests
  and output become flaky.
- **History scrubbing.** "View at any revision" means replaying from zero each time. Keep periodic
  in-memory checkpoints. Derive revision diffs from the ops between the two revisions rather than
  diffing two trees.
- **Local undo grows the file.** Undo by appending makes local-only files accumulate undo churn.
  Offer compaction on save for documents that were never shared.
- **Tree rows cache.** "Rebuilt incrementally" is more work than it's worth at first. Rebuild the
  visible-rows list only when the revision or the expanded set changes. That is fast enough well past
  100k nodes.
- **egui risks to test in the spike.** Long multi-line text in string attributes, IME input, and
  WebSocket on wasm. The `ewebsock` crate covers native and web in one API and is what egui apps
  typically use.
- **URL scheme.** `binc://` doesn't say whether TLS is used. Either use `ws://` and `wss://` directly,
  or define a separate secure scheme alongside `binc://`.
- **Naming clash.** The existing `Snapshot` op is a commit message, not a state snapshot. Rename it,
  or fold it into the transaction framing (C2), so it isn't confused with checkpoints.
- **Pasting between documents** needs ids from the target document's lease and name ids remapped.
  Worth one line in the plan.

## 5. Changes to make in the roadmap

1. Add D7 (op set changes, C1) and D8 (transaction framing and revision definition, C2) to the design
   decisions. State their v1 compatibility impact.
2. Rewrite D3 to cover lease persistence, scope, lazy sizing and the offline fallback (C4), and to
   keep names unique by renumbering on rebase (C5).
3. Pick option (a) or (b) for clamping (C6).
4. Add to the protocol table:
   - the rejection epoch (C3);
   - document UUID and running hash in `Opened`/`Appended` (C7);
   - capability negotiation of the op set (C8);
   - chunked open (S4).
5. Move decoder hardening and the `MoveNode` fix into phase 0 or 1 (C9, S3).
6. Change the sync engine to two copies first (S1). Add the undo policy (S2).
7. Reorder phases as a vertical slice with exit criteria (S5).
8. Add the "readers that assume dense ids" concern to the open questions (C4).
9. Fix the `MoveNode` coalescing bug in the current code now, regardless of the roadmap.
