# binc-explorer

Shows and edits any [binc](https://github.com/kurasu/binc) document, in files and on servers. Written with
[GPUI](https://gpui.rs). It replaced an older one with egui, which is in the git history before 2026-12-23.

```bash
cargo run --release
```

It takes files and addresses as arguments, such as `binc://localhost/name.binc`. Every document has a window of its own.
`cmd-shift-p` lists all commands with their keys (`ctrl` instead of `cmd` on Linux and Windows).

This is a workspace of its own, because GPUI has hundreds of dependencies. In the workspace of the other crates, they would
be built for every test there, and could change the versions of what those use. So run `cargo` in this folder.

## What it does

The features of the old explorer, where a tick means that this one has it as well:

- [x] Create, open, save and save as, with a named snapshot if wanted
- [x] Import XML
- [x] Damaged files, as far as they can be read, and notices about those that are damaged, in use or read-only
- [x] Open, create and upload documents on a server
- [x] Log in with the browser, also if only a server asks for it, log out, and tokens
- [x] Changes without a connection, which are kept and sent later, and how many they are
- [x] The question about changes that may have been received, and messages about those that were rejected
- [x] Who else has the document open, and at which node they are
- [x] The tree, and the same in columns, with keys and the mouse
- [x] Add, remove and move nodes, also by dragging above, below or into another one
- [x] Type, name and tags
- [x] Attributes with all types of values: text, numbers, times, references, pictures, binary data, arrays as tables
- [x] References as links, also to other documents, which open only for reading and are asked for if they are elsewhere
- [x] Comments: threads, answer, resolve, edit, remove. What was typed but not sent stays with its node.
- [x] History: all changes or only snapshots, every earlier state, what a change did, and the differences to the last snapshot
  and to now
- [x] Undo and redo, light and dark
- [ ] In a browser, see below

And new:

- Folders, here and on servers, next to the tree, and a list of what was opened last, which `binc` on the command line shares
- Rename, move and delete documents and folders on servers, with a right click or from the menu. The trash of the server shows
  what was deleted, to put it back or remove it for good. A document that somebody else moves stays open, and one that was
  removed for good can be put back from the copy here.
- A window for each document, and a question before changes are lost
- Search in names, types and values
- A list of all commands, and more keys

## Forms

For these types, next to the list of all values, which is always one click away:

| Type | What can be edited |
|---|---|
| `binc.task` | status, due, start, who is responsible, text, participants, smaller tasks |
| `binc.person` | organization, birthday, photo, contacts, text |
| `binc.event` | start, duration, status, location, repetition and its end, text, participants, single times |
| `binc.bookmark` | address, which can be opened, icon, text. In a task, a person or an event, it is a link. |
| `binc.folder` | text |
| `binc.event.change` | everything about a single time that is different |
| `binc.participant` | person, answer |

What a form doesn't know stays in the document. An unknown status or rule is shown as it is. If the start of an event moves, the
single times that are different, and the weekdays and the end of the rule, move along. A start on another day is refused if the rule can't
follow, such as one for each last Friday of a month.

## What is missing

From the old explorer:

- **The version for browsers.** This one is only a program, because GPUI in a browser wasn't part of the plan.

Of what one could expect:

- An event can't be split into "this one and all that follow". End the rule, and add a second event.
- The rule for repeating is a list of the usual ones, or text. There is no dialog for others, such as every last Friday.
- Times are typed, without a calendar to choose from.
- Tables show the first 16 rows and 8 columns of an array, like in the old explorer, and can't be edited.
- Pictures can be replaced but not changed.
- The reason why a server can't be reached is the raw text of the library.

Not tried: Linux and Windows, screen readers.

## Large documents

Only the rows that are visible are drawn. Opening, saving, searching, importing, earlier states and undo run in other threads.
In milliseconds, on an M-series Mac, how long the window is busy:

| | 200,000 nodes | 1,000,000 nodes |
|---|---|---|
| draw | < 1 | < 1 |
| select, expand a node | 1–2 | 1–3 |
| type a letter | 2 | 3 |
| expand all | 11 | 52 |
| add or remove a node | 10 | 45 |
| start to search | 25 | 126 |

And how long the other threads take:

| | 200,000 nodes | 1,000,000 nodes |
|---|---|---|
| open | 180 | 510 |
| undo | 60 | 320 |
| save | 40 | 150 |
| an earlier state | 135 | 780 |

```bash
cargo test --release --test ui -- speed
```

With `EXPLORER_NODES=1000000`, there are more. Undo is fast on a server, where it only adds changes.

## The code

`app.rs` has the window and all commands, `store.rs` the open document and everything that is known about it, and `editing.rs`
its edits. The parts of the window only read the store: `tree.rs`, `inspector.rs`, `browser.rs`, `history.rs`, `comments.rs`.
`moving.rs` renames, deletes and restores what is on a server.
`field.rs` is the field for text, `fields.rs` connects fields with values, and `overlays.rs` has menus, dialogs and questions.

`conventions.rs` knows what the shared types mean, and `events.rs` has the texts for times, both without drawing. `binc-conventions` finds the times of events, and has the edits that move them.
**For another type,** write a function in `forms/` and add it to `FORMS` in `forms/mod.rs`.

## Tests

```bash
cargo test
```

`tests/ui.rs` uses the program as people do, with keys and clicks in windows that aren't on the screen, and with real servers.
It needs a Mac. The names of tests run only those, and `EXPLORER_PICTURES` is a folder for pictures of the windows:

```bash
EXPLORER_PICTURES=/tmp/pictures cargo test --test ui -- tasks events
```

Tests never use the files, the logins or the browser of whoever runs them. To try the program by hand without them, set `HOME`
and `BINC_LOGIN_DIR` to temporary folders. The tests don't cover how the program starts, so do this after changing `main.rs`.
