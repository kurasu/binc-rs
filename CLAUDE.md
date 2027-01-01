# binc-rs — agent overview

Rust implementation of the **binc** file format (spec: https://github.com/kurasu/binc). A binc file is
an append-only **journal of operations** that, replayed in order, builds a tree of nodes. This repo is
experimental: it carries operations beyond the v1 spec, a toy network protocol, a CLI/server, and an
explorer. Reading a whole module is usually cheaper than searching.

## Layout (Cargo workspace)

| Crate | Path | What it is |
|---|---|---|
| `binc` | `binc/` | The library: format, document model, network protocol. Edition 2024. |
| `binc-protocol` | `protocol/` | The live sync protocol: messages, and client and server engines without I/O. WebSocket and TCP with the feature `transport`. |
| `binc-server` | `server/` | The server: `binc-server <dir>`. |
| `binc-repo` | `repo/` | What applications use: `Repo` and `DocHandle`, for files and for documents on a server. |
| `binc-login` | `login/` | Logging in with OpenID Connect, for programs and web pages. |
| `fake-provider` | `fake-provider/` | A provider for OpenID Connect, for tests and for trying logins by hand. |
| `binc-view` | `view/` | What the explorer and the terminal both show, without drawing: rows of the tree, changes in words, values, search, typed values. |
| `binc-cli` | `cli/` | The `binc` command, on paths and `binc://` addresses. |
| `binc-conventions` | `conventions/` | What applications share about the types in `docs/conventions`: when an event takes place, and which addresses can be opened. |
| `binc-conformance` | `conformance/` | Test files for any binc implementation, a runner, and a reference reader in Python. See its README. |
| `binc-fuzz` | `fuzz/` | Fuzz targets. Outside the workspace, because fuzzing needs nightly. |
| `binc-explorer` | `explorer/` | The explorer, which shows and edits any document, with forms for the types in `docs/conventions`. With GPUI, and outside the workspace. |

## Core model (`binc/src`)

- `operation.rs` — **the heart.** `enum Operation`: the edits (AddNode, MoveNode, RemoveNode, SetType, SetName,
  SetAttribute, RemoveAttribute (SP2), Define{Type,Attribute,Tag}Name, SetTag/RemoveTag), SetArray, UpdateArray, SpliceArray (SP10), SpliceText, FormatText and MoveText (SP19), SetTime (SP16) and SetReference (SP17), which are values of SetAttribute, SetUnit (SP21), SetSource (SP17), AddComment, SetCommentText, ResolveComment,
  RemoveComment (SP14), Transaction, Checkpoint (SP12), Snapshot (SP13) and UnknownOperation. Wire ids in `OperationIds` (0x01–0x09 are v1). `apply`
  validates an op and either succeeds or leaves the `NodeStore` as it was.
- `journal.rs` — `Journal`: ops grouped into whole transactions. File = `b"binc"` + u32 version 1 + ops. Keeps
  the original bytes of ops it would encode differently, because the hash depends on them.
  A *revision* is a number of ops from the start; `is_boundary` tells if it is between transactions.
- `hash.rs` — `RunningHash`: BLAKE3 of the operations since the last `Checkpoint`, which holds the hash before it (SP12). So the hash
  of a document only needs its last piece, and all pieces are checked in parallel. `repo` adds a checkpoint when it saves a file, and
  the server after a transaction, once the piece has 1 MB. A checkpoint isn't a change: undo and the history skip it.
- `document.rs` — `Document` = journal + `NodeStore` at the current revision. Its journal is always valid.
  **All edits go through `transact`** (or `apply` for one op), which changes nothing if it fails. A single edit
  that supersedes the previous single edit replaces it. Undo steps by transaction, removes it from the journal and replays the rest.
  `add_snapshot` marks a version. Undo never removes a snapshot, an operation that it doesn't know, or what is before them, but adds edits that reverse those. `same` tells where the next undo goes on then.
  `load` reads as much of a damaged file as possible and returns the `Problem`; `read` fails instead.
  After `mark_synced`, which clients call when they open or send a document, it is *shared*: synced ops are
  never replaced, and undo and redo add ops that reverse only what was done here (`reverse.rs`), and only
  while nobody changed it later.
- `compact.rs` — `Document::compact` removes the history before a revision (SP11). The result is an ordinary document, whose first transactions
  make the state. `Journal::beginning` recognises them by their message. It compares the result before it returns it, and refuses
  documents with anything unknown.
- `diff.rs` — `compare`: the differences between two `NodeStore`s, for the history.
- `replica.rs` — `Replica`: a client's copy of a document on a server. The confirmed `Document`, a queue of
  `Draft`s (transactions the server hasn't confirmed), and `nodes()`, the result of both, which is recomputed when
  something is received. It applies drafts exactly as the server will, so the view doesn't change when they are
  confirmed. After `restart`, everything is received again, and the old view stays until `KnownPoint`, the last thing that was known, is found in the new history or isn't.
  In that case drafts that were sent are `unclear`: nothing is sent until the user calls `send_again` or `discard_unclear`.
  `resume` continues with `Unconfirmed`, what was stored of an earlier run, also if the document is older than that.
- `alias.rs` — id aliases (SP5): new things in a `Replica` get ids from 2^31. `Document::accept` is what the server
  does with a transaction: replace aliases, set indexes from places, validate, add. Compare ids only after
  `NodeStore::resolve`.
- `array.rs` — `Array` (SP10): elements in chunks of 64 KB that copies share. Missing chunks are zero, and an array can be larger than
  the memory, so never loop over all chunks or call `to_bytes` on one from elsewhere. `InvalidOperation::TooLarge` is not an error in the file.
  `parallel.rs` — `in_parallel`, for work on all cores. `packed.rs` — `Data`, the elements in an operation, in blocks of Zstandard that are packed in parallel. Web pages use `ruzstd` for it.
- `text.rs` — `Text` (SP19): characters with `Formats`, in pieces that copies share. Positions are bytes of UTF-8. A `TextId` is a text, a string or the name of a node, and all of these can be spliced and moved. Paragraphs are nodes, and
  `Transaction::move_text` splits and joins them. **Before a paragraph is removed, move its text elsewhere,** or what others have just typed there is gone. `Selection` is a cursor. An editor reads its own from `Transaction::selection` **inside**
  the edit, because others can change the text at any time before.
- `shift.rs` — `Shift`: how edits are carried past changes by others, by the server, in the queue of a `Replica`, in undo and for all selections, always with these functions, and `Shifts::place` for new paragraphs. The test `both_ways` tries every pair
  of edits. **After a change here, run 10000 series of the simulation.** One in a thousand finds what the pairs don't.
- `moved.rs` — `Moved`: the arrays in which others have moved elements, so that old positions are rejected. In a
  `Replica`, `Draft::known` is `None` for a transaction that was given up for that reason.
- `place.rs` — `Place`: where a new or moved node goes among its siblings (last, first, after a sibling). Drafts have
  it next to the index, which others may have made wrong.
- `transaction.rs` — `Transaction`, the editing API: types, attributes and tags by name, defined on demand. `new_node.rs` — `NewNode`, for `add`, a node with its name, attributes and tags.
- `node_ref.rs` — `NodeRef`, for reading by name: `nodes.node(id)?.get::<u16>("amount")`. What `get` can return is `FromValue` in `attributes.rs`. **Don't write another function that finds attributes by name.** `docs/rust-api.md` has the reasons.
- `error.rs` — `Error`, `Problem` (with a file) and `InvalidOperation` (the rules in SP6).
- `summary.rs` — `Summary`: the type and id of a document, read without the rest of the file, for lists (SP15). `Summaries` remembers them.
- `dump.rs` — the text dumps defined in `conformance/README.md`.
- `save.rs` — `save!`, `impl_save!` and the trait `Save`: variables of a program in a file, as in `docs/saving-variables.md`. Values become operations before the file is locked, with ids that are replaced under the lock, so that other code can run meanwhile. Not for `wasm32`.
- `repair.rs` — rewrites files from before SP6, such as old XML imports, that are now invalid. `rescue` also leaves out everything from the first damage on, for `binc repair`. Opening a file never does that.
- `node_store.rs` — `NodeStore`: a map of `Node` by `NodeId`, with the `NameDictionary`s for types, attributes
  and tags. Maps, not vectors, because ids come from the file.
- `comments.rs` — `Comment` and `CommentId` (SP14), in one list next to the nodes, from which nothing is ever taken out: a comment is marked as
  removed, and doesn't count while its node is gone. `NodeStore::discussions` has those of a node as they are read.
- `node_id.rs` — `NodeId`, where 0 is the root. "No node" is `Option<NodeId>`. New ids come from
  `NodeStore::next_node_id`.
- `attributes.rs` — `AttributeValue` (String, Bool, Uuid, U8…I64 incl. 24-bit, F32, F64, Binary, Image, Array, Time) and a
  small linear `AttributeStore` keyed by attribute-name id. Units (SP21) of numbers and arrays are next to the values, and `Node::get_unit` and `NodeRef::unit` return them.
  **Set a number that has a unit with `set_attribute_with_unit`,** also if only one of them changes, or it could end up with the unit of somebody else. In the tools, `set_value` in `binc-view/units.rs` does that.
  `unit.rs` — `Unit`, which also says how many digits of a whole number are behind the point (SP24), and `Decimal`, for exact numbers. `get::<Decimal>` and `get::<f64>` return 19.99 for 1999 with two digits, and **`get` for an integer returns `None` then.**
  Whoever shows, compares or types an `AttributeValue` has to ask for the digits: in the tools, `describe_attribute`, `plain_text` and `digits_of` in `binc-view/units.rs`, never `to_string`.
  Undo in shared documents changes a number or a unit only while both are as the edit left them.
- `time.rs` — `Time` (SP16): moments, times on the clock with a time zone, days and lengths, as one number each. It is always valid, and has the only text for them,
  which the tools show and read. There is no database of time zones here, so nothing turns a time on the clock into a moment.
- `source.rs` — `Source` and `Reference` (SP17): other documents, by their `binc.id`, and attributes that mean a node there or here. A document never needs its sources to be valid. The node of a reference may not exist.
- `readwrite.rs` — `ReadExt`/`WriteExt` extension traits. Fixed-width ints are **big-endian**.
  `read/write_length` is a custom varint; operation IDs are written with the *flipped* variant
  (`write_length_flipped`) for resilience. Operation framing: flipped id, size, content — so unknown
  ops round-trip as `UnknownOperation`. Known ops are parsed inside their size; extra bytes at the end
  are ignored, but kept by the journal. **Never allocate from a length in the
  input:** use `read_vec`, and no `with_capacity`.

### Adding or changing an operation

Touch every place in `operation.rs`: the enum variant, an `OperationIds` constant (see SP8 for the ranges),
`apply` with its validation, `is_edit`, `read_content`, `write_content`, `operation_id`, `Display`, `for_each_id` (or aliases are not replaced), and
`can_replace` if consecutive ops should merge. One that sets an attribute also belongs in `read_change` in `summary.rs`, or lists show old values. Add it to `operation()` in `binc/tests/properties.rs`, which checks the round trip,
and to `binc/tests/decided.rs` if it is accepted. Only v1 (ids 1–9) is stable. The others are decided, and can change until v1.1 is published,
but **only by the spec owner's decision** (SP9): say which existing files have to be converted. Changing the wire layout of v1 ops breaks compatibility with the spec and the
Java implementation — avoid unless asked.

## Live sync protocol (`protocol/src`)

Specified in `docs/spec-proposals/live-sync-protocol.md`, which goes through the spec owner. What SP19 adds for texts is for **version 3** of it, but `PROTOCOL_VERSION` is still 2. `message.rs` has the
encoding, `url.rs` the addresses, `client.rs` and `server.rs` the engines: they take messages that arrived and return those to send. The
server's files are behind the `Storage` trait, and `directory.rs` makes the lists of folders, with the details of SP15 if they are wanted. With `with_history`, the server removes old history, when a document is opened and in `tick`, and
puts its time, from `set_time`, in transactions that have none. Presence (who has a document open, and what is selected) only goes to
clients that send it themselves, and is never stored. The server and all clients shift the cursors in it with every change, so nothing is sent about them for typing. `follow.rs` has who follows which folder (SP26): whoever changes files in the engine tells it with `changed`, `directory_gone` and `directory_appeared`, and `Server::tell`, which is called before `sync`, sends the news. `moves.rs` remembers where documents went that were moved or deleted (SP18), and has the paths of the trash. `rights.rs` has what a `.rights.binc` says (SP27), and `server/access.rs` who may do what: **every message that has a path or a channel must ask it,** and nothing may tell that something exists which that person may not read. A new message has to be added
to `expected` in `tests/rights.rs`, which tries every message with every right. `frame.rs` and `transport.rs` carry messages, for the server and
`binc-repo`. In a browser, `transport_web.rs` takes the place of the latter.

`tests/simulation.rs` runs eight clients against a server with late messages, broken connections, disk failures,
crashes, removed history, and programs that start again with older copies. `cargo test` tries 100 seeds. After a change to the engines, `Replica` or `accept`, run 10000 (30 s),
and repeat a failure with `BINC_SEED`:

```bash
BINC_SEEDS=10000 cargo test --release -p binc-protocol --test simulation -- --nocapture
```

After a change to what somebody may see or do, also run many series of the one for rights:

```bash
BINC_SEEDS=2000 cargo test --release -p binc-protocol --test rights
```

## Application API (`repo/src`)

`prelude.rs` has what most applications need. `handle.rs` — `Repo` opens documents and `DocHandle` edits them (`transact`, undo, save, events). A `View` is a
snapshot for reading; an edit copies the document while there is one, so drop views first. Applications use only
this and `binc`'s types for nodes and operations, never `Document`. `add_snapshot` marks a version, and the application decides when, such as before it saves. `compact` removes old history from files; on a server, only the server does. `Event::Unclear` and `unclear` are the question of SP11, which every application for servers has to ask. `Error::Server` means that the server refused something, and `NotFound`, `NoConnection` and `LoginNeeded` are separate. `timeline.rs` has the history: `log` lists
transactions and snapshots, and a `Timeline` has every earlier state. `set_presence` and `people` do nothing for files. `file.rs` locks files while they are open, only
appends when it can, otherwise replaces the file, and never overwrites a damaged file or changes by others.
`Repo::move_to`, `move_document`, `delete` and `trash` are for documents on servers (SP18). The address of an open document can change at any time: ask `location`, and never keep it. `Event::Moved` tells when, and it needs no lock of
the document, since edits need it. `is_in_trash` and `is_gone` have to be shown by every application, with `restore` and `discard`.
`sources.rs` opens sources (SP17) only for reading, files without a lock, which a thread reads again when they have changed. Those on other servers or outside of the folder need `allow_source` first, and a document from a server never leads to a local file.
`DocHandle::right` is what the server lets this person do, and applications ask `can_edit` before they let somebody type. `rights.rs` reads and changes the rights of a folder.
`folder.rs` has `Repo::follow`, for what is in a folder while it is shown, here or on a server. `remote.rs` has a thread with a connection for each document on a server, which connects again by itself. `lists.rs` has one connection for all lists of a
server, which stays open. `list_with` returns the details, also for local folders. `cache.rs`
stores a copy and the changes that were not sent. The changes must be saved **before** the copy, or some would be sent
twice after a crash.

In a browser there are no threads, and nothing may block: the connection is a task, `time.rs` has the timers, `wait` doesn't
exist, and `list` and `upload` are `list_async` and `upload_async`. Changes that were not sent are only in memory there.

`tokens.rs` has the hook `Tokens`, which is asked for a token before every connection. `Pending` has the person who made
the changes, and they are never sent with the token of somebody else.

## Logging in (`login/src`)

The design is in `docs/login.md`. `Logins` implements `Tokens`: it refreshes tokens, one program at a time, because
refresh tokens work only once. `oidc.rs` talks to the provider, `native.rs` has the browser and the device code,
`web.rs` the login window of web pages, and `store.rs` the files with logins, and their key in the password store of the system. **Tests must not use that:** use
`Logins::in_folder`, or the variable `BINC_LOGIN_DIR` for programs. The one test that does is ignored. In a web page,
`main` calls `finish_in_popup` first.

`login/tests/login.rs` tests all of it with a real server and `fake-provider`. By hand:

```bash
cargo run -p fake-provider -- 127.0.0.1:9000
```

It prints the file for `binc-server --config`.

## Server (`server/src`)

`lib.rs`: tokio tasks for the connections, and one thread with the engine for all documents. `storage.rs`: files, where
changes are synced before anyone hears of them, and paths can't leave the directory. Without a token it only listens
on this computer, and refuses web pages from elsewhere. `login.rs` checks the tokens of people who have logged in.

Changes are written by `Storage::append` and only safe after `Storage::sync`. The engine thread handles everything that has arrived, and then calls
`Server::sync` once with all actions: **nothing may be sent before that,** or an acknowledged change could be lost.
Lists are made by other threads, at most 8 at a time, because large folders take long. Beyond that, the engine makes them itself.
`Storage::replace` puts a file without its old history in place of the other one. `--keep-history 1y` turns that on; it is off by default.
`Storage::rename` is on the disk before it returns, with its line in `.binc-server.moves`, and deleting moves to `.trash`. `.binc-server.people` has the names that belong to people (`people.rs` in the protocol): **a name that somebody has is never given to another.** `.binc-server.rights` says that there were rights once. `--keep-trash 30d` empties that by age, which is also off by default.

`tests/live.rs` runs the real program with `binc-repo` clients, and kills both. Run it for longer after a change to
either:

```bash
BINC_SECONDS=40 cargo test -p binc-server --test live server_is_killed -- --nocapture
```

```bash
cargo run -p binc-server -- some/directory
```

## CLI (`cli/src`)

`main.rs` has the arguments (clap), and `commands/` what they do: `read.rs`, `edit.rs` (`Edit` is also the JSON for `binc edit`), `files.rs`, `transfer.rs` (export and
import), `watch.rs`, `login.rs`. Documents are paths or addresses, with a node after `#` (`address.rs`).
All output goes through `Output` and every error is a `Failure` with a `Kind` (`output.rs`), which has the exit code. Those codes, the kinds and the fields in `json.rs` are for
scripts: only add to them, and list new ones in the help and in `docs/cli.md`.
**Text from documents and servers must go through `text::safe` before it is printed,** or it could control
the terminal. JSON from outside must never be able to read files. `references.rs` finds the node for `People#/Walter Sobchak`. `completion.rs` answers shells. A token in `BINC_TOKEN` is used instead of a login.
`tests/scripts.rs` runs the program as a script would, on files and on a server.

```bash
cargo run -p binc-cli -- tree binc://localhost/name.binc
```

Without a command, `binc <place>` is a full-screen program (Ratatui), in `tui/`. `mod.rs` has the loop: everything is an `Event` in one channel, which changes
`App`, and drawing only reads it. Nothing there may wait for files or servers. `folder.rs` and `tree.rs` are the screens, `place.rs` is a folder or
document here or on a server, or `Home`, the list of `recent.rs` with what was used last. `tree/editing.rs` has the edits, each of which is one
transaction, `edit.rs` the dialog for typing, and `tree/details.rs` the values next to the tree. `tree/history.rs` shows earlier states, which a thread
finds with `binc-view/past.rs`. Drawing uses `Tree::view`, which is the state that is shown, and edits are refused while that is an earlier one. **New keys
have to be added to `menu.rs`,** the list of all commands, which is also the help. `tree/references.rs` follows references, also to other documents, and `App::trail` is the way back. Ids change when the server confirms a node, so `use_confirmed_ids` resolves
all that are kept. `moving.rs` renames, deletes and restores on servers, with `binc-view/moving.rs`. `binc-view/input.rs` turns typed text into values, and `binc-view/xml.rs` imports XML. `login.rs` is the dialog for logging in. Trying it changes that list, so set `HOME` and
`BINC_LOGIN_DIR` to a temporary folder. Opened documents of servers are stored below `HOME` as well. Views of the current state are never kept. Tests send events and look at the text on a `TestBackend`. Times: `docs/cli.md`.

```bash
cargo run --release -p binc-cli -- binc://localhost
```

## Explorer (`explorer/`)

A program with GPUI 0.3. **It is a workspace of its own,** so that its many dependencies don't affect the other crates: run `cargo` in that folder, also for `fmt`, `clippy` and tests. Its README
has the features, what is missing, and how long things take with large documents.

`app.rs` has the windows and all commands. `store.rs` is the document of a window with everything that is known about it, and draws nothing. The parts of the window only read it: `browser.rs` (folders
and servers), `tree.rs` (tree and columns, where only visible rows are drawn), `inspector.rs` (the selected node), `history.rs`, `comments.rs`, `overlays.rs` (menus and dialogs). `editing.rs` adds, moves and
removes nodes, each as one transaction. `moving.rs` renames, deletes and restores documents on servers. `field.rs` is the text field, which GPUI doesn't have, and `fields.rs` connects it with values. What takes long, such as opening and searching, runs in other threads.

`conventions.rs` has the edits of tasks, people and bookmarks, and `events.rs` the texts for times, without drawing. `forms/` has their forms. Open addresses only with `Services::open_url`, or tests would open the browser. **For another type,** write a function there and add it to `FORMS` in `forms/mod.rs`. When events take place, and the edits that change it, come from
`binc-conventions`.

```bash
cd explorer && cargo run --release
```

`tests/ui.rs` clicks and types in windows that aren't on the screen, and runs real servers. It only works on a Mac, and CI doesn't run it. After a change to the layout, look at the pictures that it writes. With names, only those tests run:

```bash
cd explorer && EXPLORER_PICTURES=/tmp/pictures cargo test --test ui -- tasks events
```

After a change to `repo`, `view`, `login` or `conventions`, also run its tests, because `cargo test --workspace` doesn't. To try it by hand, set `HOME` and `BINC_LOGIN_DIR` to temporary folders.

## Conventions (`conventions/src`)

`event.rs` — `Event::read` for a node of type `binc.event`, then `times`, which can have no end, or `between` for the days that a calendar shows. It skips what is before those, except with `COUNT`. An `Occurrence`
has the name, the location and the people at that time, with all changes, and `on_clock_of` its start and end for whoever looks at it. `edit.rs` changes when events take place: **set a start only with `Moved`,** which moves the changes, and the weekdays and the end of the rule, along, and says in `days_that_stay` when a rule can't move. `bookmark.rs` has `Address`: **ask it before anything opens an address from a document.** `rule.rs` has the rules for repeating, and `zone.rs` time zones, with `jiff`. Everything that reads events uses this. After a change, compare it with the reader in Python on random events:

```bash
BINC_SEEDS=20 cargo test -p binc-conventions -- --ignored
```

```bash
cargo run --release -p binc-conventions --example speed
```

## Build and test

```bash
cargo build --workspace
```

```bash
cargo test --workspace
```

Tests: unit tests inside `binc` modules (`node_store`, `readwrite`, `operation`, …), integration
tests in `binc/tests/tests.rs` (with a file from old binc-rs in `binc/tests/files`), property tests in `binc/tests/properties.rs`. CI (`.github/workflows/rust.yml`) runs on pushes/PRs to `main` and `next`,
and requires these to be clean as well, which don't include the explorer:

```bash
cargo fmt --all --check
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

`cargo test` also runs the conformance vectors. After a change to how files are read, check that the Python
reader still agrees, and never `bless` changed results without the spec owner's decision:

```bash
cargo run -p binc-conformance -- check python3 conformance/reference/binc.py
```

```bash
python3 conformance/reference/protocol.py conformance/vectors/protocol/*.exchange
```

The conventions have example files in `docs/conventions/examples`, made by `conformance/src/conventions.rs`, with results that are written by hand. This reads them:

```bash
python3 conformance/reference/conventions.py check docs/conventions/examples/*.binc
```

After changing a decoder, fuzz it (targets `journal` and `sync`; needs nightly and `cargo-fuzz`):

```bash
cargo +nightly fuzz run journal -- -max_total_time=60 -malloc_limit_mb=64
```

`binc`, `binc-protocol`, `binc-repo`, `binc-login`, `binc-view` and `binc-conventions` also compile for `wasm32`, for web pages. Don't add native-only dependencies to
them without `cfg(not(target_arch = "wasm32"))`. Tests only run natively, so after a change to `repo/src/remote.rs` or
`transport_web.rs`, try the web client (`trunk serve` in `../binc-leptos`) with a `binc-server` that is stopped and
started again:

```bash
cargo clippy --target wasm32-unknown-unknown -p binc-repo -p binc-login -p binc-view -p binc-conventions -- -D warnings
```

## Plans

`docs/spec-proposals/` holds changes to the binc spec that the published spec doesn't have yet. Its README has
the decisions, and `binc-v1.1.md` the overview: everything beyond v1 is the draft of binc v1.1, and the spec owner decides what goes in. Only texts (SP19) are for later, in `binc-v1.2.md`, so that v1.1 doesn't have to wait: **nothing in v1.1 may depend on them.** In the code they are not separate. `docs/specification-v1.1.md` is the draft of the whole text of v1.1, for the format only. **After a decision about the format, change it as well.** It is the published text of v1 with as few changes as possible, so that a diff stays readable: add to it, and don't rewrite. Its examples are one file, which `conformance/tests/specification.rs` reads. What it still leaves open is in `docs/spec-proposals/specification-questions.md`. `docs/login.md` is the design for logging in, with settings for Authelia and nginx. `docs/cli.md` is the plan for the new command line, of which only the installation is left. `docs/conventions.md` is a draft, all of it decided, of how applications store tasks, events and people so that others can use them, with a page for each in `docs/conventions/`. `docs/five-languages.md` is a post that compares the libraries, with quotes from the tour that each of them has. After a change to a tour, change it as well. `docs/roadmap.md` is the plan for turning binc into a framework (format + protocols, unified
`binc-repo` API, server, explorer). Changes to the binc spec, and to the protocol appendices that
ship with it, go through the spec owner: implement them only as proposals on experimental op ids.

## Conventions and gotchas

- **Performance is a high priority in the design of the format and the protocols.** Never rely on a hash or compression that forces
  everything through one serial stream: use independent parts that several cores can work on (D12 in the roadmap). Measure proposals
  with large data. `docs/throughput.md` has the results, and every serial step with its reason:
  `cargo run --release -p binc --example throughput`. Run it before and after changing `journal.rs`, `packed.rs` or `Operation::apply_all`.
- The sibling checkouts `../binc` (spec), `../binc-java`, `../binc-leptos` (web client, uses `binc` and
  `binc-repo` by path), `../binc-todo`, `../binc-calendar` and `../binc-text` (applications with GPUI, which use the crates by path; the last one is an editor for texts of SP19) and `../pbinc`
  (Python) are separate repositories. The Python one is
  for the format of v1.1 with the texts of SP19, but without the protocol and the conventions. After a change to the format, change it as well, and run it on the vectors:
  `cd ../pbinc && python3 -m unittest`. The same goes for `../binc-cpp`, `../binc-java` and `../binc-swift`, which cover the same as the Python one. Each README has the command for its tests. The Swift one also has the live sync protocol and logins, in `BincSync`, with its own code for shifting edits: after a change to the protocol, `shift.rs`, `Replica` or `accept`, change it as well, and run its tests, which use the server from here. `../binc-explorer-swift` is an explorer on it, which has its own code for when events take place: after a change to that in `binc-conventions`, change it as well. `../binc-chat` is a chat on the Swift one, which needs `binc-server`.
- A `MoveNode` index is the final position: remove the node, then insert it. Drop positions in the explorer are
  gaps between the current children; `drop_position` in `explorer/src/editing.rs` converts them.
- Development happens on `next`; `main` is the PR target.
- `Cargo.lock` and `explorer/Cargo.lock` are committed. After a change to dependencies, commit them as well, or a release can't be built.
  Newer versions only come with `cargo update`.
- Tags are a set.
- Comments change no node, so older programs skip their operations. The server sets the author of new ones for people who have logged in.
- Because a single edit can replace the previous one, the journal can be shorter than the number of edits.
  A transaction with several ops, or with an author or message, is never merged.
- A document with unknown ops that may have changed it is read-only: `transact` returns `Error::ReadOnly`.
  `append_operations`, which the server uses, still works.
- Type 0 means undefined (`type_id: None`) and can't be named. Two ids can't have the same name.
