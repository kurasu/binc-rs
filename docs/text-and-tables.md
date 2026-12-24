# A text editor and a spreadsheet for several people, with binc

Status: **a contemplation** of 2026-12-24, which the spec owner asked for. **Nothing here is decided,** no type or attribute below is a convention, and nothing was changed in the format,
the crates or the spec. The [questions](#questions-for-the-spec-owner) are at the end. The general question, whether a node should have one list of children or several, is in
[child-lists.md](child-lists.md).

The goal: editors like Google Docs and Google Sheets, where several people work in the same document at the same time. How would a text and a spreadsheet be stored for that, with what
binc has, and what is the least that has to be added?

## Summary

- **Both can be built on binc as it is.** The server puts all changes in one order, nodes have ids, and a new node says which sibling it goes after. That is most of what editing
  together needs, and it is simpler than a CRDT.
- **A text is a flat list of small nodes:** a run for each word, and between them a node that starts each paragraph, heading or item. Typing, Enter and Backspace then add, change and remove
  single nodes, and never move or rewrite what others are working on. Formats, comments and suggestions stay on their words, because they are on nodes.
- **A spreadsheet has rows and columns as nodes,** and cells in rows that refer to their column. Whatever people do to rows and columns collides with nobody who edits cells, and no
  formula has to change. Every program calculates for itself, and results are not stored.
- **One operation is missing:** editing a string by ranges, `Splice String`, with positions that the server shifts. Without it, two people in the same word at the same moment lose
  letters. Two small rules for the protocol belong to it. Everything else is code, or can wait. See [the smallest additions](#the-smallest-additions).
- **Typing makes a lot of history:** 57 bytes for each key when each is sent on its own, 11 when an editor sends a word at a time. Loading stays fast. The size is what compaction is for.

Sizes and times were measured with a throwaway program. What happens when several people edit was worked out from the text of the [live sync protocol](spec-proposals/live-sync-protocol.md)
and from the code, and **not run** in the simulator.

## What the server's order makes possible

A CRDT has to work when nobody decides the order of changes. So every character gets an id that is unique in the world, removed characters are kept for ever, and every change says what
its author had seen. Programs keep all of that in memory.

binc has a server that decides the order, and clients that show its state with their own unsent changes on top. With that, two simpler tools are enough:

1. **Places, for nodes.** A new node says which sibling it goes after, and the server finds the index. Of two that go after the same sibling, the later one ends up closer. That is the
   rule of the CRDTs for sequences, without their bookkeeping. binc has it.
2. **Shifted positions, for ranges inside a value.** A change says "at position 10" and which revision its author had seen. The server moves the position past everything that others
   inserted or removed in front of it since then. The client does the same with its queue. There is one history and one direction, so none of the hard parts of transforming
   operations between equals come up. binc doesn't have this yet. It rejects such changes instead, for arrays.

What is given up: editing between two programs without a server, and merging branches. If that is ever wanted, the journal has every change in its order, with its position, and
[Eg-walker](https://arxiv.org/abs/2409.14252) merges from just that, while it keeps only the text in memory.

## How others do it

| | How changes meet | The text |
|---|---|---|
| [Google Docs](https://drive.googleblog.com/2010/09/whats-different-about-new-google-docs.html) | The server transforms each change against those that came before it. A client applies its own changes at once. | One sequence of characters |
| [ProseMirror](https://marijnhaverbeke.nl/blog/collaborative-editing.html) | One authority decides the order. A client puts its unconfirmed changes on top of what it receives, and maps their positions. | A tree of blocks, with flat text and marks in them |
| [Automerge](https://automerge.org/docs/reference/documents/rich-text/) | A CRDT | One sequence. The start of a block is a marker in it, so splitting and joining blocks adds and removes one element. Marks say if they grow at their ends. |
| [Peritext](https://www.inkandswitch.com/peritext/) | A CRDT | Formats are ranges between the ids of two characters |
| [Notion](https://www.notion.com/blog/how-notion-handles-concurrent-editing-with-crdts) | The server orders changes to blocks. For the text in a block, it built a CRDT later. | A tree of blocks |
| [Figma](https://www.figma.com/blog/how-figmas-multiplayer-technology-works/) | The server's order, and the last writer wins for each property | |
| [Google Sheets](https://web.dev/case-studies/google-sheets-wasmgc) | | Formulas are calculated in the browser, since 2013 |

- **Everybody with a server uses positions, and moves them.** Ids for each character are for those without one.
- **Where blocks are split and joined all the time, they are elements of the sequence,** and not containers. Then Enter and Backspace change one element.
- **Formats are ranges that are tied to the text,** never numbers that somebody has to correct.

## The text

### Three ways to hold the words

The three that were asked about, and the lean one that the third makes possible. For a megabyte of text:

| | **Small nodes:** a run for each word | **An array of bytes** (SP10) for each paragraph | **A string for each paragraph,** with a new operation that edits a range | The same, with positions as values, and operations that split and join |
|---|---|---|---|---|
| Works today | **Yes** | Yes | No | No |
| Two people in one paragraph | Kept | **The second one is rejected,** and told | Kept | Kept |
| Two people in one word, at the same moment | The last one wins, until `Splice String` exists | Rejected | Kept | Kept |
| Formats stay on their words | Yes: they are attributes of the run | No: a range is two numbers that nothing moves | Only by cutting paragraphs into runs | Yes: positions move |
| Comments and suggestions on a range | A node that refers to two runs | No | As for formats | A node with two positions |
| Enter and Backspace while somebody types there | One node is added or removed | Text is copied to another array | Text is copied: can be doubled or lost | Right, but only as operations of their own |
| Undo of one's own typing | As for all nodes, today | Only if nobody else touched the array | Has to shift positions too | The same |
| After typing without a connection | Merges, word by word | Mostly rejected | Merges | Merges |
| Generic tools show | The words, one line each | Numbers | Paragraphs, one line each | Paragraphs, and positions as numbers |
| Memory | 60 MB | 1.2 MB | 1.8 MB | 1.8 MB |
| File, without history | 3.7 MB | 0.7 MB | 1.1 MB | 1.1 MB |
| Needs in the format | Nothing. Better with one operation. | Nothing | One operation | Three operations and a type of value, whose meaning every reader has to implement |

- **Arrays are the wrong tool.** Their positions are rejected when somebody else has changed the array, which is right for a picture and useless for two people in a paragraph. If positions
  were shifted, an array of bytes would still be numbers for every tool, and nothing would check that it is text.
- **A string for each paragraph is not enough by itself,** even with the new operation. Formats, Enter and Backspace cut and join strings, and that copies text. If Ann joins two
  paragraphs while Ben types into the first, the last writer wins, and with today's `Set String` **the second paragraph can be gone, and nobody is told.**
- **The lean way is what ProseMirror does,** and the best result: little memory, and paragraphs that tools can read. But stored positions have to move whenever a string changes, also when a
  file is read. So the rule would be part of the format, and of every implementation. binc has kept such rules in the protocol so far: SP10 says that files don't depend on them.
- **Small nodes need nothing,** and use what binc is good at. Their price is memory, and that is the code: a node takes 277 bytes in binc-rs.

**Suggested: small nodes, and `Splice String` for the letters in them.** The lean way stays possible later, as another convention.

### The tree

As `binc tree` would print it. Words in quotes are names of nodes:

```
Trip report  text
  heading  level=1
  "Trip "  run
  "report"  run
  paragraph
  "We "  run
  "went "  run
  "by "  run
  "train"  run  strong=true
  ", "  run
  "which "  run
  "took "  run
  "six "  run  link=https://example.com/times                         #13
  "hours"  run  link=https://example.com/times                        #14
  note
    "Both "  run
    "ways."  run
  "."  run
  item  indent=1
  "Tickets"  run
  item  indent=2
  "Return, "  run
  "second "  run  emphasis=true
  "class "  run  emphasis=true
  "or "  run  added=→ #40
  "first"  run  added=→ #40
  code  language=sh
  "make "  run
  "test"  run
  The station  image  source=station.jpg
  table
    column                                                            #33
    column  align=right                                               #34
    row
      cell  column=→ #33
        "City"  run
      cell  column=→ #34
        "Hours"  run
  "six hours"  range  from=→ #13  to=→ #14          with a comment (SP14): "Was it not seven?"
  suggestion                                                          #40
```

- **A run is a word with the space behind it.** That is a habit of the editor, and not a rule: a run can hold any text. Its words are its name, which the conventions give to what
  generic tools should show. So the explorer and `binc tree` show the text, and the search finds it.
- **A block starts with a node,** and its runs follow as siblings: `paragraph`, `heading`, `item`, `code`. Lists don't nest: an item has an `indent`. Automerge has blocks like this, and in
  [Google Docs](https://developers.google.com/docs/api/concepts/structure) a paragraph ends with a character of the text. The reason is in [Enter and Backspace](#enter-and-backspace).
- **Only what people don't split while they type is a container:** a table with its cells, a footnote, which is where it is referred to. Each has its own text in it.
- **Formats are attributes of runs:** `strong`, `emphasis`, `link`. They are not tags, because tags belong to people.
- **A range that is a thing of its own is a node with references** (SP17) to its first and last run: what a comment is about, a bookmark. A comment of the format (SP14) on that node is a
  comment on the range, and generic tools show it. SP14 left ranges for later, and this needs no change there.
- **A suggestion is a node,** and the runs that it would add or remove refer to it. Accepting it removes that attribute, or those runs. The discussion about it is comments on the node.
- All of this is one list of children, in which types tell what is content and what is not.

### The edits

**Typing**

| | Operations |
|---|---|
| The first letter of a word | `Add Node` after the run in front, and `Set Name` |
| More letters | `Set Name` with the word so far. With `Splice String`, only the letter. |
| In the middle of a word | The same. A space there cuts the run in two: a `Set Name` for the front, and a new run for the rest. |
| Removing a word | `Remove Node` |

**Several people in the same paragraph**

| | What happens |
|---|---|
| In different words | Both are kept. Each changed only their own nodes. |
| Both start a word at the same place | Both words are kept, one after the other. Letters don't mix. |
| Both in the same word | **The last writer wins, and letters of the other one disappear,** while both watch. This is what `Splice String` is for. |
| Both cut the same run in two, at different places | A part of it is there twice. Nothing is lost. With runs of a word, it takes two people who cut the same word at the same moment. |
| One removes a word while another changes it | The change is rejected, and its author is told |

**Cursors and selections of others.** Presence has the ids of the selected nodes, so a cursor is "in this word", and a selection is its first and last run, today. For the exact
place of a caret, `Present` needs a number next to each id, see [below](#a-caret-in-present).

**Formats stay on their words,** because they are attributes of nodes that have ids. Nothing in front of a word can push its format off it. Setting a format on a range is a `Set Bool` for
each run. Words that somebody types into a run at the same moment get the format. A *new* run that they add at that moment doesn't: one plain word among bold ones. A range
with two references doesn't have that flaw, and could be used for formats too, at the price of more to compute when the text is drawn.

**Comments and suggestions on a range** are nodes that refer to runs, as above. If a range starts in the middle of a word, the editor cuts the run first.

<a id="enter-and-backspace"></a>**Enter and Backspace**

- Enter adds the node that starts the new block. Backspace at the start of a block removes it. **One operation each, and no run moves.**
- So what somebody else types there at the same moment is kept, wherever the two parts end up.
- With paragraphs as parents of their runs, Enter would move every run behind the cursor, and Backspace would remove a parent. **A run that somebody adds to a removed paragraph is
  rejected,** which after an hour without a connection can be a page. And two people who split the same paragraph would get its parts in the wrong order. That is why blocks are not
  containers here.

**Moving a section, or a paragraph,** is a `Move Node` for each of its nodes: 8 bytes each. What others do to those runs at the same moment goes along, since they are the same nodes. A
new run that they add there goes along if it arrives after the move, and stays behind otherwise. This is the price of the flat list. Editors whose changes are "insert" and "remove" have
the same, and worse: text that is cut and pasted is removed and added again, as other characters.

**Undo of only one's own typing** exists: in a shared document, binc-rs reverses what was done here, and only while nobody has changed the same thing since. A run that somebody else
has changed stays. Undo goes by transaction, so an editor that sends every key has to undo several at once for a word. That is a question for `binc-repo`.

**Typing without a connection**

- Changes wait in the queue, which `binc-repo` stores, and are shown at once. In a browser they are only in memory so far.
- When the connection is back, the client receives what others did, puts its queue on top, and sends it. Words in different places merge. A word that both changed has the last
  writer's letters.
- **One flaw:** a run that was added after a sibling which somebody has removed since. The place is gone, so the index counts, and that is the one from before the connection was
  lost. The words can end up paragraphs away. See [below](#a-place-after-a-sibling-that-was-removed).
- What was typed into a run that somebody removed is rejected. An editor should say that once, and not for each key.

### The history that typing makes

Typing a megabyte of text, 1,000,110 keys, into a shared document:

| | Operations | File | For each key | Read |
|---|---|---|---|---|
| A transaction for each key | 2.2 million | 56.8 MB | 56.8 bytes | 148 ms |
| A transaction for each word | 0.5 million | 11.3 MB | 11.3 bytes | 37 ms |
| A splice for each key, as `Splice String` would be | 2.0 million | 58.6 MB | 58.6 bytes | 255 ms |
| After compaction: runs | 0.3 million | 3.7 MB | | 36 ms |
| After compaction: one array for each paragraph | 4,467 | 0.7 MB | | 4 ms |

- **Yes, one operation for each key,** if each key is sent. And about 45 of the 57 bytes are the header of the transaction: its id, the time and the name of the author. The edit
  itself is 12.
- **Loading is not the problem:** a million keys are read in 0.15 s. Compacting them takes 0.19 s.
- **The size is,** for the disk, and for everybody who opens the document, because the server sends the whole history. A text that was typed is 15 times larger than it has to be.
- **binc-rs already makes one edit of keys that were not sent yet,** and only one `Submit` is on its way at a time. So keys join by themselves when the connection is slow, or gone. With a
  fast one, every key is sent, because `binc-repo` sends each edit at once. An editor that waits for the end of a word, or a third of a second, sends a fifth of the bytes, and others
  see the word a moment later. Where to wait is a question for the code.
- **Compaction** (SP11) is the answer for old history, and `--keep-history` on a server. An editor for long texts needs it turned on.

## The spreadsheet

### The tree

```
Budget  workbook
  Costs  sheet
    column  width=120                                              #3
    column  width=80  format=0.00                                  #4
    column  hidden=true                                            #5
    row                                                            #6
      cell  column=→ #3  value=Item
      cell  column=→ #4  value=Price
    row  height=30                                                 #9
      cell  column=→ #3  value=Paper
      cell  column=→ #4  value=4.5
    row                                                            #12
      cell  column=→ #3  value=Ink
      cell  column=→ #4  value=12
    row                                                            #15
      cell  column=→ #4  formula="=SUM({a}:{b})*{c}"
        a  ref  row=→ #9  column=→ #4
        b  ref  row=→ #12  column=→ #4
        c  ref  range=→ #21
    merge  from-row=→ #6  to-row=→ #6  from-column=→ #3  to-column=→ #4
    Tax  range  from-row=→ #9  to-row=→ #9  from-column=→ #5  to-column=→ #5     #21
  Summary  sheet
```

- **Rows and columns are nodes,** with ids and their own attributes: width, height, hidden, format. Their order in the sheet is the order on the screen.
- **Both are in the sheet's one list,** told apart by type, with ranges, charts and whatever comes later. Nothing keeps the columns in front. A program reads all rows when it opens a
  sheet, and finds the columns on the way.
- **A `value` is one attribute of any type:** text, a number, a truth value, or a time (SP16). The last writer wins for each cell, as in every spreadsheet. What somebody types into a
  cell is one change when they leave the cell, and not one for each key.
- **A range is a node with four references:** a merged area, a named range, the source of a chart, a filter. It grows when rows are inserted in it. A named range has its name as the
  name of the node, so a formula that refers to the node doesn't change when it is renamed.

### Cells in two dimensions

A cell belongs to a row and to a column, and a node has one parent.

| | A cell's column is | Insert a column | A row that somebody adds at the same moment | 1000 × 1000 numbers |
|---|---|---|---|---|
| **By position** | Its place among the cells of the row | A new cell in every row | Has one cell too few: **everything behind is one column off** | 24.8 MB |
| **By reference** | A reference to the column | One operation | Has no cell there, which is right | 34.6 MB |
| **An array** (SP10) | The second dimension | One splice | Rejected, if it changes the same array | 5.3 MB |

**Suggested: children of rows, with a reference to the column.** A cell that doesn't exist is empty, and the cells of a row are a set. Rows own the cells because rows are what is sorted,
filtered and removed. A table in a text has the same structure.

### Formulas and ranges that follow

**The text of a formula has names in braces, and a child node for each name** with references to a row and a column, or to a range. Two of them are the ends of an area.

| | |
|---|---|
| A row or a column is inserted, removed or moved | No formula changes. An area is what lies between two rows and two columns, so it grows, shrinks and moves. |
| A row that a formula uses is removed | The reference leads nowhere: the `#REF!` of other programs. Undo adds the row again with the same id, and the formula works again. |
| Rows are sorted | References follow their row. `{price}*{amount}` in the same row stays right. |
| A range is renamed | No formula changes |
| Another sheet, another workbook | The same. Ids are those of the document, and another document is a source (SP17). |
| A cell is cut and pasted elsewhere | `Move Node` to the other row, and another column. It keeps its id and its comments. Formulas that used its old place are written again by the editor, in the same transaction. |

- **Sorting behaves as in a database, and not as in a spreadsheet.** In Excel, a formula elsewhere that uses `B2` shows what is in the second row after sorting. Here it follows the row
  that was there. A program that wants the other behaviour has to move values instead of rows.
- **Why not `=SUM(B2:B9)` as text:** inserting a row would write every formula below it again. A formula that somebody writes at the same moment, with the old numbers, would be **off
  by one row, and nobody is told.** With many people, that happens all day.

### Editing together

| Somebody | Operations | For those who edit cells at that moment |
|---|---|---|
| Changes a cell | `Set Attribute`: 58 bytes with its header | The last one wins for that cell |
| Fills an empty cell | `Add Node`, `Set Reference`, `Set Attribute` | If two fill the same one, the row has two cells for that column. The last one counts, and the other is kept until the cell is cleared. |
| Inserts a row or a column | `Add Node`: about 9 bytes, and the header | Nothing collides. Their changes name cells by id. |
| Moves a row or a column | `Move Node` | The same. A cell that they add to a moved row is in that row. |
| Removes a row | `Remove Node` | A change to a cell in it is rejected, and they are told |
| Removes a column | `Remove Node` for it, and for its cells | A cell that they add for it doesn't count, since its column is gone |
| Sorts 10,000 rows | 10,000 `Move Node`: 70 kB, 0.03 s | Kept. Two sorts at once give a mix of both orders. |
| Sorts 100,000 rows | 0.88 MB, 3 s | The same |
| Merges cells, names a range | `Add Node` and four references | The area follows its rows and columns |

- **The selection of others** is a row and a column in `Present`, two ids. That also works for a cell that is empty and has no node. Nothing has to be added.
- **Undo** needs nothing new. An inserted row is removed again, unless somebody has put a cell into it. A removed row or column comes back with its id, and references to it work again.
  A sort moves each row back, except those that somebody has moved since.
- **Without a connection,** all of this waits in the queue and merges in the same way, since rows, columns and cells are named by id.

### Calculating

**Every program calculates what it shows, and results are not in the document.**

- **What is calculated again:** a program keeps its own list of which formula uses which rows, columns and ranges, from the reference nodes. When a change arrives, by anybody, it
  calculates the formulas that use that cell. For an inserted, removed or moved row, those whose area it is in.
- **Its own changes show at once,** because a client shows the server's state with its queue on top.
- **Why not store results:** every calculation would be a change by somebody. With five people in a sheet, five would write the same numbers, and each change of a cell would write all
  that depend on it into the history. Until those arrive, others would see old results for new values.
- **Google Sheets** calculates in the browser too.
- **The price:** a program without the formulas shows none of their results, such as `binc tree` and the explorer. And all programs have to calculate alike. A convention should take
  the functions of [OpenFormula](https://docs.oasis-open.org/office/v1.2/OpenDocument-v1.2-part2.html), which is what OpenDocument did.
- **Later, if needed:** one program that is trusted with it, such as a service, writes results into a document of its own next to the workbook, which others only read (SP17). Not now.

### Large sheets

1000 × 1000 numbers, read on 18 cores:

| | Nodes | Operations | File | Read | Memory of the tree |
|---|---|---|---|---|---|
| Cells by position | 1,002,002 | 2.0 million | 24.8 MB | 229 ms | 350 MB |
| Cells with a reference to the column | 1,002,002 | 3.0 million | 34.6 MB | 274 ms | 422 MB |
| One array of 64-bit floats | 2 | 6 | 5.3 MB | 3 ms | 8 MB |

binc-rs also keeps the operations in memory, which doubles the first two.

- **Showing only a part** is the program's work. The children of a sheet are a list, so "the rows from 40,000 on" is direct. "Where is this row" is a search through the list today,
  so a program keeps its own index.
- **Loading only a part is not possible.** A document is opened whole. So up to about 100,000 cells are comfortable, at a tenth of the numbers above. A million work and are heavy.
- **A sheet for each document** helps with what exists: the workbook is a folder, and formulas reach other sheets through sources. Only the sheets that somebody looks at are loaded.
  Not tried.
- **Large and dense numbers belong in arrays:** a node in the sheet that stands for many rows. But an array has only numbers, its elements have no ids for formulas and comments, and
  when somebody inserts a row, what others changed in it at that moment is rejected. So it suits measurements that were imported, and not what people work on together. How such a
  block sits among the rows was not worked out.

## The smallest additions

### Splice String

To the format. The one operation that a text editor for several people can't do without:

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID, with a way to mean the name of the node |
| 1+ | varint | start |
| 1+ | varint | how many to remove |
| 1+ | string | what to insert there |

- It is `Splice Array` (SP10) for a string. In a file, it has the final position, and a reader needs no rule.
- **In the live sync protocol, the position is shifted, and not rejected.** The server knows which revision the sender had seen. For each splice of the same string that came after it,
  the position moves: past what was inserted in front of it, and back by what was removed. A range to remove loses what somebody else has removed already. The client does the same with
  its queue when it receives a change. SP10 planned this as the later step for arrays.
- After a `Set String` or `Set Name` by somebody else, positions are unknown, and the change is rejected, as for arrays today.
- **Undo** is the splice the other way round, with its position shifted like any other, and only while the inserted text is still there.
- **To be chosen:** whether positions count bytes of UTF-8, where one inside a character is invalid, or characters.
- Programs from before skip it and open the document read-only, as for every new edit.
- **What it doesn't give:** a safe way to cut a run in two. That copies the rest into a new node, and two people who do it at once get it twice. With runs of a word, it is rare enough.

### A place after a sibling that was removed

To the protocol, as text only. Today the index counts then, and after a while without a connection that index is old.

- When a client receives a `Remove Node`, it changes every place in its queue that is after that node: to the sibling that was in front of it at that moment, or to "first".
- The server does the same for a `Submit` that was sent before the removal: it remembers, for the revisions that clients can still refer to, what was in front of each removed node. It
  keeps such a list for arrays already.
- The index stays as the last resort.

This is the one thing that the CRDTs for sequences have and places lack: they keep removed elements for this. Here it is a short list on the server.

### A caret in Present

To the protocol: a list of numbers at the end of `Present` and `Person`, one for each id, which is a position in the name of that node. Older programs ignore it. An editor moves the
carets of others along when it changes a run, until their next message arrives.

### In the code

| | Why |
|---|---|
| **A node takes 277 bytes of memory,** and about 10 in the file | A megabyte of text is 60 MB, and a million cells are 420 MB. It decides how large both documents can be, more than the format does. |
| **Many children in one node are slow** | Moving a section of 2,000 runs in a text of 170,000 takes 177 ms. Sorting 100,000 rows takes 3 s. See [child-lists.md](child-lists.md#other-gaps). |
| **Sending every key** | 57 bytes for each. A short wait in `binc-repo`, or in the editor, makes it a word. |
| **Undo by transaction** | A typed word should be one step |
| **The web client keeps unsent changes in memory** | Typing without a connection is lost when the page is closed |

### Not now

- **An operation that cuts a node in two,** so that the server can do it right when two people do it at once. Only if cut runs turn out to be a problem.
- **Positions as values, and a string for each paragraph.** The lean way above. It would bring the memory of a text from 60 MB to 2 MB for each megabyte, and puts a rule into every
  reader. Making nodes smaller comes first.
- **Opening a part of a document,** and sending the state without its history. The protocol lists the second as not covered. Large sheets and long texts will ask for both.
- **A smaller header for transactions.** It is three quarters of every key.
- **Strings in arrays,** for columns of text in large tables, which SP10 mentions.
- **Stored results of formulas.**

## What it says about the one list

Added to [child-lists.md](child-lists.md) as arguments:

- **What people split and join while others type is better a sibling than a parent.** A paragraph that contains its words has to move them on Enter, and takes what others add with
  it when it is removed. A node that only starts the paragraph, in the same list as the words, has neither problem. That needs one list in which kinds are mixed and the order
  between them is the content. Named lists, and group nodes, would be the wrong tool here.
- **Both examples of named lists go away when they are worked out.** A footnote belongs where it is referred to, and not in a second list. Rows and columns can be in one list, and
  the hard part, the cells, needs references in every design.

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Are the words of a text small nodes, or a string for each paragraph? | **Small nodes,** a run for each word. It works today, and formats, comments and offline changes need nothing new. |
| 2 | Are blocks nodes that start a block among the runs, or containers of their runs? | **Nodes among the runs.** Enter and Backspace are then one operation that can't collide. Tables and footnotes stay containers. |
| 3 | Are the words of a run its name, or an attribute `text`? | **The name,** so that generic tools show the text |
| 4 | Should `Splice String` be written as a proposal, with positions that the server and the client shift? | **Yes, as the next one.** Without it, two people in one word lose letters. |
| 5 | Should a place follow the sibling in front when its own sibling was removed? | **Yes.** It only changes the text of the protocol, and matters after working without a connection. |
| 6 | A position for each id in `Present`? | **Yes, when an editor is built.** Until then a cursor is in a word. |
| 7 | Formats as attributes of runs, and comments and suggestions as nodes that refer to runs? | **Yes.** SP14 needs no change for ranges. |
| 8 | Are cells children of rows, with a reference to their column, and formulas with references as child nodes? | **Yes.** 40 % more bytes than by position, and no edit by others can shift a table or a formula. |
| 9 | May sorting behave as in a database, where references follow the row? | **Yes,** and say so in the convention |
| 10 | Does every program calculate for itself, with no results in the document? | **Yes,** with the functions of OpenFormula |
| 11 | What comes first in binc-rs: smaller nodes, faster lists of children, and a wait before sending keys? | **Smaller nodes.** Then the wait, which is a few lines. |
| 12 | The lean way for text, and opening a part of a document? | **Wait** for an editor that reaches the limits above |
