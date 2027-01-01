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
- [ ] In a browser, see “In a browser”

And new:

- Folders, here and on servers, next to the tree, and a list of what was opened last, which `binc` on the command line shares
- Rename, move and delete documents and folders on servers, with a right click or from the menu. The trash of the server shows
  what was deleted, to put it back or remove it for good. A document that somebody else moves stays open, and one that was
  removed for good can be put back from the copy here.
- A window for each document, and a question before changes are lost
- Search in names, types and values
- Tables of any size, also larger than the memory, with the keys of a spreadsheet. They can take the place of the tree. Rows and
  columns can be added and removed, and parts copied and pasted, also from other programs.
- A calendar next to every field for a day
- Why a server can't be reached, in words. What the system said is in the tooltip, and is copied with the text.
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

Each of the next times of an event can be changed or cancelled alone, or together with all that follow, which become an event of
their own. Rules are shown in words, and a dialog has those for certain days, such as every last Friday or the first and the last day
of a month, and shows the first times. A rule that it can't show, such as every 20th Monday of a year, stays as it is until somebody
sets another one.

## What is missing

- The version for browsers, which the old explorer had
- Pictures can be replaced but not changed.

Not tried: Linux and Windows, screen readers.

### Linux

It was never built there. This is from reading its code and that of GPUI 0.3, and CI builds it for Linux once it runs. Nothing in it is only for a
Mac: the keys use `ctrl`, the menu is a button in the window, and files and addresses open with what the desktop has.

- With Wayland, GNOME leaves the title bar to each program, and GPUI doesn't draw one either. Then the toolbar is the title bar: it
  moves the window, a double click makes it as large as the screen, a right click shows the menu of the desktop, and it has the buttons
  that are set for the desktop, at the side where they are set. The edges change the size. It is the same with every desktop that
  isn't known to draw title bars, which are KDE, sway and Hyprland (`WITH_TITLE_BARS` in `frame.rs`). With X11, the window manager draws them.
  This was only tried with a desktop that the tests pretend to have. While a dialog is open, the toolbar doesn't move the window.
- Choosing files needs `xdg-desktop-portal`, which most desktops have. Without it, there is a message, and files can still be
  given as arguments.
- It is drawn with the graphics card, through wgpu. The font is IBM Plex Sans, and another one if that isn't installed.
- To build it, the development files of fontconfig, Wayland, X11 (`libx11-xcb`) and `libxkbcommon-x11` have to be installed.

### In a browser

GPUI 0.3 has a backend for browsers, with WebGPU or WebGL 2, so it is possible, but not today. This program would need other ways for
what there isn't: dialogs for files, more than one window, pasting at once, and threads, in which it now opens, searches and lists folders.
Threads only work on pages with special headers, and otherwise everything runs in the one that draws. `binc-repo` already works in
browsers. Until then, there is the web client in `binc-leptos`.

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

A table with 10^12 rows is drawn in 1 ms, and setting an element takes 6 ms.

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
`table.rs` shows arrays, of which it reads only what can be seen. It counts in rows and not in pixels, because there can be too many.
`moving.rs` renames, deletes and restores what is on a server.
`field.rs` is the field for text, `fields.rs` connects fields with values, and `overlays.rs` has menus, dialogs and questions.
`frame.rs` has the title bar and the edges of the window for desktops without them. `calendar.rs` is the calendar, and `reasons.rs` has the words for connections that don't work.

`conventions.rs` knows what the shared types mean, `events.rs` has the texts for times, and `rules.rs` the rules that the
dialog in `forms/rule.rs` knows, all without drawing. `binc-conventions` finds the times of events, and has the edits that move and split them.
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
