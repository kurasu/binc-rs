# binc-rs — agent overview

Rust implementation of the **binc** file format (spec: https://github.com/kurasu/binc). A binc file is
an append-only **journal of operations** that, replayed in order, builds a tree of nodes. This repo is
experimental: it carries operations beyond the v1 spec, a toy network protocol, a CLI/server, and egui
apps. ~6k lines total; reading a whole module is usually cheaper than searching.

## Layout (Cargo workspace)

| Crate | Path | What it is |
|---|---|---|
| `binc` | `binc/` | The library: format, document model, network protocol. Edition 2024. |
| `cli` | `cli/` | `cli` binary: inspect files, and act as a toy server (TCP and WebSocket). Edition 2024. |
| `binc-fuzz` | `fuzz/` | Fuzz targets. Outside the workspace, because fuzzing needs nightly. |
| `gui` | `gui/` | Lib `bincgui` + bins `binc-explorer`, `binc-notes`, `binc-issues` (eframe/egui 0.31). |

`server/` is an empty, untracked leftover — ignore it. `binc/src/util.rs` is empty.

## Core model (`binc/src`)

- `operation.rs` — **the heart.** `enum Operation` (AddNode, MoveNode, RemoveNode, SetType, SetName,
  SetAttribute, Define{Type,Attribute,Tag}Name, SetTag/RemoveTag, Snapshot, Checksum, AddComment,
  UnknownOperation). Wire IDs in `OperationIds` (0x01–0x09 are v1; the rest are work in progress).
  Each op has `apply` (mutate a `NodeStore`), `read`, `write`/`write_content`, `operation_id`,
  `Display`, and `can_replace_last`.
- `journal.rs` — `Journal { operations: Vec<Operation> }`; file = `b"binc"` magic + u32 version 1 +
  operations. `read`/`append` stop at the **first op that fails to parse** without reporting an error.
- `document.rs` — `Document` = journal + cached `NodeStore` + undo state + `NodeIdGenerator`.
  `add_and_apply` is the normal way to mutate: truncates redo history, drops the previous op if
  `can_replace_last` says the new one supersedes it, applies, appends. Undo/redo rebuild the node
  store by replaying a journal prefix.
- `node_store.rs` — `FlatNodeStore` (aliased `NodeStore`): `Vec<Node>` indexed directly by `NodeId`;
  index 0 is the implicit root. Also holds the type/attribute/tag `NameDictionary`s.
- `node_id.rs` — `NodeId` is a dense `usize` index. `ROOT_NODE` = 0, `NO_NODE` = 0xFFFFFFFF;
  `NodeId::new` asserts against both. IDs are allocated sequentially by `NodeIdGenerator`.
- `attributes.rs` — `AttributeValue` (String, Bool, Uuid, U8…I64 incl. 24-bit, F32, F64) and a
  small linear `AttributeStore` keyed by attribute-name id.
- `builder.rs` — `NodeBuilder` trait on `Document`: string-named convenience API that defines
  type/attribute/tag names on demand. `changes.rs` — `Changes`, a batch builder of raw operations.
- `readwrite.rs` — `ReadExt`/`WriteExt` extension traits. Fixed-width ints are **big-endian**.
  `read/write_length` is a custom varint; operation IDs are written with the *flipped* variant
  (`write_length_flipped`) for resilience. Operation framing: flipped id, size, content — so unknown
  ops round-trip as `UnknownOperation`. Known ops are parsed inside their size; extra bytes at the end
  are skipped (and lost when the journal is written again). **Never allocate from a length in the
  input:** use `read_vec`, and no `with_capacity`.
- `network_protocol.rs` — `NetworkRequest`/`NetworkResponse` (Disconnect, ListFiles, CreateFile,
  GetFileData{from}, AppendFile), binary-encoded with the same traits. `client.rs` — blocking TCP
  `Client` (sends Disconnect on drop).

### Adding or changing an operation

Touch every place in `operation.rs`: the enum variant, an `OperationIds` constant, `apply`, `read`,
`write_content`, `operation_id`, `Display`, and `can_replace_last` if consecutive ops should collapse.
Add it to `operation()` in `binc/tests/properties.rs`, which checks the round trip. Changing the wire layout of v1 ops breaks compatibility with the spec and the
Java implementation — avoid unless asked.

## CLI / server (`cli/src`)

`main.rs` (clap): `list`, `create-file`, `history`, `tree`, `serve <dir> <port>`,
`ws-serve <dir> <port>`; `--remote host:port` runs list/create-file/tree/history against a server.
`serve` is a raw TCP server speaking `network_protocol` (the help text says "HTTP"; it isn't).
`ws-serve` carries the same messages in binary WebSocket frames (tungstenite). `store.rs` maps
request paths onto a local directory. Thread per connection.

```bash
cargo run -p cli -- serve . 2525
```

## GUI (`gui/src`)

`app.rs`: `Application` wraps a `Document` + UI state; UI widgets emit `GuiAction`s handled by
`process_action`. `tree.rs` and `column.rs` are the two tree views, `history.rs` the journal view,
`importer.rs` imports XML into a journal, `persistent_client.rs` syncs a document with a server
(`host:port/path`). Bins live in `src/bin/`.

```bash
cargo run -p gui --bin binc-explorer
```

## Build and test

```bash
cargo build --workspace
```

```bash
cargo test --workspace
```

Tests: unit tests inside `binc` modules (`node_store`, `readwrite`, `operation`, …), integration
tests in `binc/tests/tests.rs`, property tests in `binc/tests/properties.rs`, and `gui` tests for
navigation and XML import. CI (`.github/workflows/rust.yml`) runs on pushes/PRs to `main` and `next`,
and requires these to be clean as well:

```bash
cargo fmt --all --check
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

After changing a decoder, fuzz it (targets `journal` and `protocol`; needs nightly and `cargo-fuzz`):

```bash
cargo +nightly fuzz run journal -- -max_total_time=60 -malloc_limit_mb=64
```

`binc` is meant to compile for `wasm32` (target-specific `uuid` features in `binc/Cargo.toml`) for a
web client: don't add native-only dependencies to `binc` without gating them on
`cfg(not(target_arch = "wasm32"))`.

## Plans

`docs/roadmap.md` is the plan for turning binc into a framework (format + protocols, unified
`binc-repo` API, server, explorer). Changes to the binc spec, and to the protocol appendices that
ship with it, go through the spec owner: implement them only as proposals on experimental op ids.

## Conventions and gotchas

- Development happens on `next`; `main` is the PR target.
- `Cargo.lock` is not committed (`.gitignore` lists it), so CI resolves the newest compatible
  dependencies on every run.
- `apply` uses `expect("Node not found")` — an op that references a missing node panics. Ops in a
  journal must be valid in order.
- Because `add_and_apply` collapses redundant consecutive ops, the journal can be shorter than the
  number of ops you added; account for that in tests.
- Name ids (type/attribute/tag) are per-document indices defined by `Define*Name` ops; always define
  before use (the builder does this for you).
