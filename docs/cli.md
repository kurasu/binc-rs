# A new command line for binc

Status: **accepted** by the owner on 2026-12-22. Steps 0 to 5 are built. The last one, the installation, is [prepared](#getting-it-as-it-is-prepared), but nothing is published. The commands are described [below](#commands-as-they-are-built). The versions of libraries were looked up on that day.

## Why

`binc` has 415 lines, and was written to try the library. It can list, print and copy, and check files. It can't change a document, a script
can't read its output safely, and there is no way to look around on a server.

**The goal:** the program that people reach for first, in three ways:

1. **`binc <place>`** opens a full-screen program in the terminal, to browse a server, a folder or a document, and edit it live with others.
2. **`binc <command>`** does one thing, with output that is made for reading.
3. **`binc <command> --json`** is the same for scripts and AI agents.

All of them are one program, without anything else to install, and all use `binc-repo`. So files and servers always work the same.

## The toolkit

| Toolkit | Language | For us |
|---|---|---|
| **[Ratatui](https://ratatui.org/)** 0.30 | Rust | Uses `binc-repo` directly. One small program. Large ecosystem, and Codex CLI is made with it. |
| [Bubble Tea](https://github.com/charmbracelet/bubbletea) 2 | Go | Looks great by default, but needs a C interface to our library, or a second implementation of the live sync protocol |
| [OpenTUI](https://github.com/anomalyco/opentui) | Zig and TypeScript | The newest, and the same problem. The Rust port, `opentui_rust`, is at 0.2. |
| [Ink](https://github.com/vadimdemedes/ink) | TypeScript | The same problem, and needs Node or a program that contains it |
| [Textual](https://textual.textualize.io/) | Python | The same problem, and needs Python |

**Suggested: Ratatui.** Offline edits, undo, logging in and waiting for unclear changes are all in `binc-repo`. Another language would mean to
build that again, or to keep a bridge to it. How good it looks depends on the design more than on the toolkit.

What goes with it:

| Library | Version | For |
|---|---|---|
| `ratatui`, `crossterm` | 0.30, 0.29 | Drawing and keys |
| `ratatui-image` | 12 (13 is not final) | Pictures, in terminals that can show them, such as Kitty, Ghostty, WezTerm and iTerm2. Others get coloured blocks. |
| `ratatui-textarea` | 0.9 | Editing text |
| `nucleo-matcher` | 0.3 | Fuzzy search, as in the Helix editor. **Not used:** words are easier to predict, and need no library. |
| `tachyonfx` | 0.25 | Short effects, such as a glow on what others have just changed |
| `clap`, `clap_complete` | 4.6 | Commands, and completion that knows documents on the server |
| `indicatif` | 0.18 | Progress of uploads and downloads. **Not used:** `binc-repo` doesn't report any yet. |
| `insta` | 1.49 | Tests that compare whole screens |

Not `tui-tree-widget`: it needs an item for every node, and our trees can have more than 100,000, and be deeper than the stack. The explorer
has a list of visible rows for the same reason.

## Browsing

`binc binc://host` starts here, and so does `binc` alone, with the servers and files that were used last:

```
 binc   nas.local › recipes                                             ● live   anna
┌ Places ─────────┬ recipes ─────────────────────────────┬ soups.binc ───────────────┐
│ ▸ nas.local     │   ..                                 │ Recipes · 48 kB           │
│   work.example  │   archive/                           │ changed 3 minutes ago     │
│                 │ ▌ soups.binc     recipes   48 kB  3m │                           │
│ Recent          │   cakes.binc     recipes   12 kB  2d │ ▾ Soups                   │
│   ~/notes.binc  │   shopping.binc  todo       3 kB  5d │   ▸ Tomato                │
│   todo.binc     │   photo.jpg                1.2 MB 9d │   ▸ Pumpkin               │
└─────────────────┴──────────────────────────────────────┴───────────────────────────┘
 ↵ open   / search   n new   u upload   d download   : commands   ? help
```

- Folders open at once, because the connection stays open, and what was seen before is shown while the new list is on its way.
- Sizes, times and types need [SP15](spec-proposals/sp15-document-lists.md). With an older server, the columns are missing.
- The preview opens a document, which means to receive all of it. So it does that by itself only for small ones, and asks with a key for the others.
- If the server wants a login, a dialog shows the provider and asks. It uses the browser, or a code over SSH.

Opening a document:

```
 binc   nas.local › recipes › soups.binc                ● live   ◆ anna  ◆ bob   412 nodes
┌ Tree ──────────────────────────────────────┬ Tomato ─────────────────────────────────┐
│ ▾ Soups                                    │ type       recipe                       │
│ ▌ ▾ Tomato                          ◆ bob  │ minutes    25                           │
│     • Tomatoes, 1 kg                       │ vegan      ✔                            │
│     • Basil                         ✎ 2    │ photo      ▒▓█▓▒ 640×480, PNG           │
│   ▸ Pumpkin                                ├ Comments ───────────────────────────────┤
│   ▸ Leek and potato                        │ bob  More basil?            2 min ago   │
│                                            │  └ you  Yes                 just now    │
├ History ───────────────────────────────────┴─────────────────────────────────────────┤
│ 14:02 bob   Named “Basil”        ●━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━○──── v3 ──── now │
└──────────────────────────────────────────────────────────────────────────────────────┘
 a add   e edit   m move   c comment   s snapshot   ^Z undo   H history   / search   ? help
```

- **Live:** changes by others appear at once and glow for a moment. Coloured marks show what the others have selected.
- **Edit:** names, types, attributes of every kind, tags, moving nodes, comments, undo and redo. Long text can be opened in `$EDITOR`.
- **History:** move along the line, and the tree shows the document as it was, with what changed. Snapshots are marks on it.
- **Search** in names, attributes and comments. `:` opens a list of everything that the program can do.
- **Without a connection** it goes on as usual, and says how many changes wait. It also asks about [unclear changes](spec-proposals/sp11-compaction.md).
- Mouse, light and dark terminals, narrow windows (one column instead of three), and 16 colours all work. Effects can be turned off.

## Commands

A node is written after `#`, as an id or as names: `soups.binc#12`, or `soups.binc#/Soups/Tomato`. If several nodes have that name, the command fails and
lists their ids.

| Command | What it does | Before |
|---|---|---|
| `binc [place]` | The program above. In a pipe, it prints the help instead. | |
| `ls`, `tree`, `cat` | A folder, the nodes, or one node with everything in it. `ls -l` shows the details of SP15. | `list`, `tree` |
| `new`, `cp` | Make or copy a document, also to and from servers | `create`, `copy` |
| `add`, `set`, `unset`, `mv`, `rm` | Edit nodes. Each command is one transaction, `-m` gives it a message. | |
| `edit` | Read many edits from the input, as JSON, and make them one transaction | |
| `comment` | Add, answer, resolve | |
| `rename` (or `move`), `delete`, `restore`, `trash` | Documents and folders on a server ([SP18](spec-proposals/sp18-move-and-delete.md)). `mv` and `rm` are for nodes. | |
| `rights` | Who may do what in a folder on a server ([SP27](spec-proposals/sp27-rights.md)) | |
| `source` | List the other documents to which this one refers, or add one ([SP17](spec-proposals/sp17-references.md)) | |
| `log`, `diff`, `snapshot` | Who changed what, between any two versions, and marking one | `history` |
| `watch` | Print changes as they happen | |
| `export`, `import` | JSON in both directions, and XML only to import, as in the explorer | |
| `check`, `repair`, `compact` | Care for files | `validate`, `repair`, `compact` |
| `login`, `logout`, `servers` | Servers that you use, and as whom | `login`, `logout` |
| `completions` | For the shell | |
| `conformance` | Stays exactly as it is, but hidden, because the test suite runs it | `conformance` |

```bash
binc add binc://nas.local/recipes/soups.binc#/Soups --name "Leek and potato" --type recipe minutes=40 vegan=true
```

```bash
binc watch binc://nas.local/todo.binc --json | jq 'select(.author != "anna")'
```

The old names can go, since there are no programs that depend on them.

**Rules for all commands**
- Results go to the output, everything else to the error output. Colours only in a terminal, and never with `NO_COLOR`.
- `--json` prints one object, or one per line for lists and `watch`. It has a version, and fields are only ever added. Errors are JSON as well. Integers with 64 bits are
  strings, because JavaScript would round them.
- Different exit codes for: wrong use, not found, no connection, login needed, rejected by the server, and damaged file.
- Without a terminal, it never asks. What needs a yes fails, and names the option `--yes`.
- An edit on a server ends once the server has confirmed it.

## Safety

**Names could control the terminal.** `binc tree` printed a name as it is, so a document from somebody else could contain escape codes, which
change colours, the title, or in some terminals the clipboard. I tried it with a colour, and it worked. Now it shows such characters as text, everywhere, and a test
with every control character makes sure of it. This was fixed first, for all commands that print text of others, in `cli/src/text.rs`.

For AI agents, all text in a document is data by somebody else. The help says so.

## How it is built

```
binc-repo ── documents, live changes, login
    │
binc-view (new) ── visible rows, selection, search, words for changes, values as text
    │                         │
binc-cli ── commands      binc-explorer
    └─ tui ── screens
```

- **`binc-view`** has what the explorer and the terminal both need, without drawing. Much of it was in the old explorer: `describe_operation` and
  `describe_difference`, walking the tree, and values. It is the `explorer-core` of the [roadmap](roadmap.md#9-the-explorer-and-the-example-apps).
- **The screens** follow one pattern: an event changes the state, and drawing only reads it. Keys, changes to documents and answers from servers are all events in
  one channel. So a test sends events and compares the screen, without a terminal.
- **Nothing blocks drawing.** Opening, lists and logins happen in other threads.
- **Effects** never delay a key, and there is no drawing when nothing happens.

**Needed in `binc-repo`**
- A connection for lists that stays open. Today, every `Repo::list` connects and logs in again.
- The details of SP15, for servers and for folders.
- `Logins` that lists its servers.

**Added later:** deleting and renaming on a server, for which the protocol had no messages at first ([SP18](spec-proposals/sp18-move-and-delete.md)).

## Steps

| Step | Contents | Done when |
|---|---|---|
| **0. Trial** | Two days at most: a folder on a server and a tree with 100,000 nodes in Ratatui, also with a picture | We like how it feels, and scrolling takes less than 16 ms for each frame. Otherwise we choose again. |
| **1. Basis** | Safe text, `binc-view` taken out of the explorer, the lasting connection | The explorer works as before. No control character gets through. |
| **2. Browsing** | Places, folders, preview, login, opening documents to read them, search | You can find and read any document on a server without typing an address |
| **3. Live editing** | Editing, presence, comments, undo, unclear changes | Two terminals and the explorer edit one document, and the server is killed meanwhile |
| **4. Commands** | The table above, `--json`, exit codes, completion | A script makes, edits and compares documents, on files and on a server, in the tests |
| **5. History and polish** | The line of history, pictures, effects, themes, help | A recording of 30 seconds that makes somebody want to try it |
| **6. Getting it** | Programs for macOS, Linux and Windows, and a Homebrew formula. **Prepared 2027-01-01.** | One line installs it. This means to publish, so it needs your decision then. |

### The trial

`binc <place>` opens the full-screen program, for folders, servers and documents. It shows and edits them. Measured
on a Mac, in a release build:

| | Time |
|---|---|
| First frame, from the start of the program | 13 ms |
| Opening all 101,001 nodes of a tree | 6 ms |
| A frame while scrolling through them, 200 by 60 characters | 0.2 ms, at worst 0.4 ms |
| A frame after somebody else changed something there | 4 ms, at worst 6 ms |
| A list from a server on the same computer, with a new connection each time | 0.4 ms |

The limit was 16 ms, so Ratatui is fast enough. When nothing happens, nothing is drawn. To measure again:

```bash
cargo test --release -p binc-cli frame_times -- --nocapture --ignored
```

What we learned:
- A new connection for each list is fine at home. It takes several round trips, so it matters for servers far away, and stays in step 1.
- The glow of changes is two styles, without `tachyonfx`. Colours are only the 16 of the terminal, so they fit to light and dark themes.
- The program was looked at in an emulated terminal, where pictures are coloured blocks. **Real pictures, in Kitty, Ghostty, WezTerm or iTerm2, were not
  tried yet.**

### Browsing, as it is built

- **Places:** `binc` alone starts with the servers and documents that were used last, and the servers with a login. `p` goes there from
  anywhere, and `o` opens an address. A window with at least 108 columns always has them on the left. They are in a file `recent` in the folder
  for settings of the user, with one address in each line.
- **Folders** have the type, size and age of documents. Files that are no documents are dimmed, and never received. Documents on a server with up to 1 MB
  are shown without asking.
- **Login:** a dialog shows the server and the provider, and asks. It uses the browser, or a code if the program runs over SSH. Both are always
  offered. Then it goes on with what somebody wanted to open.
- **Search:** `/` filters a folder while typing. In a document it looks in names, types, tags, texts, numbers and comments, and goes to the first match.
  All words have to occur, in any order. It doesn't look inside of the documents of a folder, because all of them would have to be received.
- **Comments** are below the attributes.

Searching in a tree with 101,001 nodes takes 10 ms for each key, at worst 12 ms, with drawing.

Known limits:
- At the start, the program asks the terminal whether it can show pictures. What is typed in that moment, usually some milliseconds, is lost.
- Servers from logins of older versions are only listed after the login is renewed, because the password store can't list them.

### Live editing, as it is built

| Keys | What they do |
|---|---|
| `a`, `A` | Add a node after the selected one, or in it. It gets the type of its neighbour. |
| `e`, `t`, `#` | Change the name or the type. Add a tag, or take it away. |
| `Tab` | To the values and comments on the right, and back. There, `Enter` changes the selected one, `a` adds a value, `x` removes it. |
| `f` | Go to the node that the selected reference means, also in another document. `Enter` does the same, and `Esc` goes back to where one was. |
| `c` | Write a comment. On a comment, `Enter` answers, `e` changes one of your own, `v` resolves it or opens it again. |
| `m` | Pick up a node, go anywhere, also by searching, and put it below (`Enter`) or inside (`i`) the selected one |
| `Shift` and an arrow | Move the node by one step |
| `x` | Remove |
| `u`, `U` | Undo, and do it again. `^Z` and `^R` as well. |
| `s`, `^S` | Mark a version with a name. Save a file, which also marks a version, as in the explorer. |
| `r` | Connect now. Without it, the program tries again after a while, at most 30 seconds. |
| `n` in a folder | Make a new document, here or on a server |

- **Values** are written as `minutes=40`. The type is the one that this attribute has elsewhere in the document. Otherwise `true`, `40` and `1.5` are a bool, an
  integer and a float, and everything else is text, also `007`. `minutes:u8=40` sets the type, and `photo:image=~/a.jpg` or `:binary=` reads a file. Arrays can't
  be changed in the terminal. The code for this is in `binc-view`, because the commands of step 4 need the same.
- **References** are written as `who:reference=#/Soups/Leek`, or `who:reference=People#/Walter Sobchak` for a node of the source with that name. The other documents are at the root of the tree. One that is on another
  server, or neither in the folder of the document nor below it, is only opened after a question, once. The names of nodes in other documents are those from when the reference was made.
- **Text and comments** have a field with several lines, where `^S` saves. `^E` opens it in `$VISUAL` or `$EDITOR`. The file for that can only be read by
  the user, and is removed afterwards.
- **Changes by others while somebody types:** if the same value was changed, the dialog says so and asks once. If the node is gone, the text stays in the dialog.
- **Pasting** only puts text into a field, and never means keys. Otherwise a text with an `x` in it could remove something.
- **Without a connection** everything works, and the title says how many changes wait. Documents on servers that somebody opens are stored in `binc/documents`
  in the folder for local data of the user, with what was not sent, so it is safe to quit. The program says that these changes are sent when the document is
  opened again, and not before.
- **Files with changes** are never closed without a question.

Known limits:
- Several moves of one node after each other are undone together, because they are one edit in the journal.
- With the same document of a server open twice on one computer, only the first program stores changes without a connection. The other one asks before it
  is closed with some.

### Renaming and deleting on a server, as it is built

| Keys | What they do |
|---|---|
| `R` | Rename the selected document or folder, or the open document. With a path, it goes to another folder: `/old/` keeps the name, and `/old/plan.binc` changes both. |
| `x` in a folder | Put it into the trash of the server, after a question |
| `T` in a folder | Show the trash. There, `x` removes something for good, and `b` puts it back. |
| `b` in a document | Put it back, if it is in the trash or gone |

- **A document that somebody else moves stays open,** and the list of places has its new address. An old address leads to the new one.
- **If somebody deletes it,** the program says so. It still works in the trash, so nothing that was typed is lost.
- **If it was removed for good,** the program asks whether to put it back from the copy here, or to discard that. `!` asks again.
- For files on this computer, there are other programs.

As commands:

```bash
binc rename binc://nas.local/team/plan.binc /old/
```

```bash
binc delete binc://nas.local/team/plan.binc
```

```bash
binc trash binc://nas.local
```

```bash
binc restore binc://nas.local/team/plan.binc
```

`rename` corrects the relative addresses of sources (SP17) in a document that gets into another folder. `delete` asks before something in the trash is removed for good, or needs `--yes`. `restore` takes the old address or the one in the trash,
and also a new one.

`rights` shows who may do what in a folder, or changes it. Somebody without a right after the `=` loses it. A folder that isn't there is made, so nobody can look into it before:

```bash
binc rights binc://nas.local/accounts "Ann Berg=manage" group:family=read
```

### History and polish, as it is built

Step 5 came before step 4. The recording is [binc.gif](binc.gif), of the real program with a real server that is killed in between.

| Keys in the history | What they do |
|---|---|
| `H` | Open it, and go back to now. `Esc` does the latter as well. It isn't `h`, because that is ← in the tree. |
| `←` `→` | One change earlier or later. A click on the line goes there. |
| `[` `]` | To the snapshot before or after |
| `<` `>`, `g` `G` | A tenth of the history, and its start and end |
| `n` `N` | To the next or previous node that is different |
| `d` | Show what has changed since then, instead of what this change did |

- **The tree and the values** are those of the time that is shown, with `+`, `-` and `~` at nodes that are different, so it works without colours. For a snapshot, it is
  everything since the one before.
- **Nothing can be edited there.** To get something back, somebody has to do it by hand so far.
- **Changes by others** go on in the background. The history says that there are newer ones, and doesn't move.
- **`:` or `?`** opens a list of everything that is possible at this place. Typing searches in it, and `Enter` does it. It took the place of the help.
- **`BINC_EFFECTS=off`** stops everything that flashes or turns. `NO_COLOR` works as well.

In a document with 100,000 nodes and 20,000 changes, another state appears after 38 ms, at worst 97 ms. That happens in another thread, and a
frame takes at most 10 ms meanwhile.

Known limits:
- Differences are listed up to the first 1000, and counted beyond that.
- Pictures: for a terminal that answers as Kitty does, the program sends the right pixels, and Sixel to one that has it. **Real ones were still not tried.**

### Commands, as they are built

`binc help <command>` has the details. `binc help edit` shows every edit, and `binc --help` the exit codes:

| Code | Meaning | `kind` in JSON |
|---|---|---|
| 0 | Done | |
| 1 | Something else went wrong | `failed`, `in_use`, `exists` |
| 2 | Wrong use, or a yes is needed | `usage`, `needs_yes` |
| 3 | There is no such file, document, node or version, or several nodes have that name | `not_found`, `ambiguous` |
| 4 | No connection | `no_connection` |
| 5 | A login is needed | `login_needed` |
| 6 | Refused, by the server or by the rules for documents | `refused` |
| 7 | The file is damaged | `damaged` |
| 8 | Nobody can tell whether the server has made the change | `unclear` |

**JSON.** Every object has `"version": 1`. An error is `{"error": {"kind": …, "message": …}}` on the error output. A node:

```json
{"id": 2, "parent": 1, "type": "recipe", "name": "Tomato", "tags": ["cheap"],
 "attributes": {"minutes": {"type": "u8", "value": 25}}, "comments": [], "children": []}
```

- Integers with 64 bits are strings, and so are NaN and infinity. Binary data, images and arrays are Base64. `tree` and `cat` print only their sizes, and `export` and
  `cat DOCUMENT ATTRIBUTE` everything.
- **Units** ([SP21](spec-proposals/sp21-units.md)) are next to the value, if it has one: `{"type": "f64", "value": 82.5, "unit": "kg"}`. They are written the same way, or as `binc set a.binc#1 weight=82.5 --unit weight=kg`. Without that, the unit stays, and an empty one removes it. `cat a.binc#1 weight` prints only
  the number. In `diff`, a unit that is different is a change of its own. The full-screen program and the explorer show units, but can't change them yet.
- **Exact numbers** ([SP24](spec-proposals/sp24-decimal.md)), such as amounts of money, are text with their digits: `{"type": "i64", "value": "12.50", "unit": "EUR", "digits": 2}`. They are written the same way, or as `binc set a.binc#1 price:decimal=12.50 --unit price=EUR`. After that, `price=20` is 20.00, and
  `price=19.999` is an error. In `diff`, a unit has `old_digits` and `new_digits`.
- Times ([SP16](spec-proposals/sp16-times.md)) are text, such as `{"type": "time", "value": "2027-03-20"}`. The type has to be there, as in `due:time=2027-03-20`, unless the attribute already is a time.
- `rename` and `restore` print `{"address": …, "corrected_sources": 1}`, and `delete` `{"address": …, "forever": false}` for each address. `trash` prints one object for each thing in it: `address` in the trash, `old_address`,
  `deleted` in milliseconds since 1970 or null, `directory` and `type`.
- `rights` prints `{"who": "person", "name": "Ann Berg", "may": "write"}` for each. `who` is `person`, `group` or `everybody`, and `may` is `read`, `write` or `manage`.
- References ([SP17](spec-proposals/sp17-references.md)) are `{"type": "reference", "value": "People#2", "node": 2, "name": "Walter Sobchak", "source": {"id": 1, "document": …, "name": "People", "address": "people.binc"}}`,
  without `source` for a node of the same document. To write one, the `value` is enough, also with names, such as `/Soups/Leek`, or the `node` with the `source`.
- Characters that could control a terminal are written as `\u001b`, so the meaning stays the same.
- `export` prints one node on each line, parents first, because a tree can be deeper than a JSON parser allows. `import` gives the nodes new ids. The root goes into the node
  where it is imported. References to nodes of the export lead to the new ones. For others, the document that they are from becomes a source, so an export with references has the whole paths or addresses of documents.

**Editing**
- Each command is one transaction. Setting a value to what it is already changes nothing, and isn't in the history.
- If the connection breaks after an edit was sent, the program connects again, for up to 15 seconds, and finds out whether the server has it. So an edit is never made twice. If that
  fails, the exit code is 8.
- Commands wait up to 3 seconds for a file that is open in another program, so several of them can run at the same time.
- A file with a damaged end is not edited, since saving would remove what is after the damage. `repair` writes what is before the damage to another file, and says what it has left out. It refuses if a checkpoint doesn't match, because then nobody knows where the damage is.
- `edit` and `import` never read other files, whatever the JSON says. Only arguments such as `photo:image=a.jpg` do. The one exception is a reference such as `People#/Walter Sobchak` in `edit`, for which the source is read. It has to be
  in the document already, not only in the same JSON.
- A source that is elsewhere needs a yes. Adding it with `binc source` is one, and otherwise `binc source plan.binc --allow People`. The full-screen program has the same answers, which are in `binc/documents/sources`.
- `cp` never replaces another document. Copying the same one again to a server is fine, because an answer may have been lost.

**Completion** knows files, the servers that were used, documents on them, and nodes after `#/`. It gives up after 1.5 seconds, and doesn't read files with more than 20 MB. It was
tried with zsh, fish 3.6 and bash 3.2. `binc help completions` says how to turn it on.

Measured with a file of 11 MB, which has 200,000 nodes: adding a node takes 0.15 s, printing the tree 0.28 s, exporting 0.67 s, and importing that 0.56 s.

Known limits:
- `watch` is only for documents on servers.
- `diff` ends with 0 also if there are differences.
- Arrays can be exported and imported, but no command changes a part of one.
- After completing a node or document, zsh adds a space, as it does for files. If a node has others in it, it doesn't.

**Tests:** screens with `insta`, the real server with two clients as in `server/tests/live.rs`, and the time to draw the first frame and to scroll a large tree.
The first frame should appear in less than 100 ms, before any answer from a server.

**Risks**
- `ratatui-image` and terminals disagree about details. Pictures are optional, so a problem there never stops a release.
- Taking `binc-view` out of the explorer can break it. Its tests stay as they are, and have to pass.
- It is easy to add effects for ever. They are in step 5 for that reason.

### Getting it, as it is prepared

**Nothing is published yet.** A tag such as `v0.1.0` starts [`release.yml`](../.github/workflows/release.yml), which makes a *draft* of a release on GitHub. Nobody
else sees it until you publish it. It has:

- An archive for each system, with `binc`, `binc-server` and the license: macOS (Apple silicon and Intel), Linux (x86-64 and ARM, with glibc 2.35 or newer, such as
  Ubuntu 22.04 and Debian 12) and Windows (x86-64). Those for macOS and Linux also have completions for bash, fish and zsh.
- `SHA256SUMS`. All of them are built with the versions of dependencies in `Cargo.lock`.
- `binc.rb`, the Homebrew formula with the right checksums, made from [`packaging/binc.rb`](../packaging/binc.rb).

**Not `cargo-dist`,** as this plan said at first. It is maintained (0.34.0 is from November 2026), but it makes the workflow itself, and regards every change to that as an error. So it has to be
installed to prepare or change anything, and its version has to be kept up to date. To put the formula into its repository, it wants a token that can write to all of your repositories, and its page about Homebrew doesn't mention completions.
Ours has about 100 lines and two short scripts, and uses only actions by GitHub. What we do without is an installer for `curl | sh`, and one for Windows.

#### Publishing

1. Set the same `version` in `cli/Cargo.toml` and `server/Cargo.toml`. The workflow stops if the tag is another one.
2. Push the commit, and wait until the checks in `rust.yml` are green. Those for Windows and for the explorer are new, and have never run.
3. Make the tag and push it:

   ```bash
   git tag v0.1.0
   ```

   ```bash
   git push origin v0.1.0
   ```

4. Wait for the workflow *Release* under [Actions](https://github.com/kurasu/binc-rs/actions), and look at the draft under [Releases](https://github.com/kurasu/binc-rs/releases). Try a program from it. If something is wrong, delete the draft and the tag,
   and start again:

   ```bash
   git push --delete origin v0.1.0
   ```

   ```bash
   git tag --delete v0.1.0
   ```

5. Press *Publish release*. From then on, the addresses in the formula work. They need the repository to be public.
6. The first time, make a public repository `kurasu/homebrew-tap` on GitHub. Put `binc.rb` from the release into it, as `Formula/binc.rb`, now and after every release.
7. Try the one line, and add it to the README:

   ```bash
   brew install kurasu/tap/binc
   ```

#### To decide

- **`Cargo.lock`.** Decided 2027-01-01: it is committed, and so is `explorer/Cargo.lock`. So a release has the dependencies that were tested. They only get newer with `cargo update`, also when there is a fix for a security problem.
- **Signatures.** The programs aren't signed by Apple or Microsoft. With Homebrew or `curl` that doesn't matter, but macOS refuses programs that were downloaded with a browser until somebody allows them in the settings, and Windows warns. Signing needs
  paid accounts.
- **crates.io.** The crates have a license, a description and the repository, but they depend on each other only by path. To publish them there, those need versions too.

#### What was tried

On a Mac with Apple silicon: the release build, the archive, the formula with the checksums of made-up archives, and the completions from the archive in zsh and fish. For the other systems:

| System | What was tried |
|---|---|
| macOS, Intel | Both programs compile and link. They weren't started, because this Mac has no Rosetta. |
| Linux, x86-64 and ARM | Both compile and link, with Zig in place of the compiler there and glibc 2.35. They weren't started. |
| Windows | Both pass the compiler's checks and Clippy, also their tests. They weren't linked, and no C code was compiled. |

Not tried: the workflows themselves, installing with Homebrew, and running anything on Windows. By reading, three mistakes were found in how the server used files there, and fixed: it couldn't start, it didn't lock documents, and it
couldn't move a folder in which something had just been changed. Known limits on Windows: completion only knows paths with `/`, and a document that is open in one program can't be read by others.

## Later, or not at all

- **`binc mcp`,** a server for AI agents with the official library `rmcp`. An agent that can run commands has everything with `--json`, so this only
  matters for those that can't.
- Extensions and scripts inside the program.
- Views for single document types, such as checklists for todo documents.

## Decided

The owner accepted all five as suggested, on 2026-12-22.

1. **Ratatui,** and Rust as now. Yes.
2. **`binc` alone opens the full-screen program.** Yes.
3. **New names for the commands,** without the old ones. Yes.
4. **Browsing before scripting.** Yes.
5. **`binc mcp`.** Not now.
