# A text and a spreadsheet in binc as it is

Status: **a contemplation** of 2026-12-24, which the spec owner asked for. **Nothing here is decided,** no type or attribute below is a convention, and nothing was changed in the format,
the crates or the spec. The [questions](#questions-for-the-spec-owner) are at the end. The general question, whether a node should have one list of children or several, is in
[child-lists.md](child-lists.md).

How would two demanding documents be stored and edited with what binc has today: a text as in Markdown, and a spreadsheet? And what is missing?

## Summary

- **A text works** with a node for each block, and small child nodes, *runs*, for stretches of its words. Splitting, joining and moving text then moves nodes with their ids, and never
  writes the words again. So what others do at the same moment is kept. **It fails in one narrow place:** two people in the same run at the same moment, where the last writer wins.
- **A spreadsheet works** with rows and columns as nodes, and cells in rows that refer to their column. Inserting a row or a column is one operation, changes no cell and no formula, and
  never collides with somebody who edits cells. **It fails at size:** a million cells take 420 MB of memory in binc-rs.
- **The largest gap is editing a string by ranges.** It is the only one that needs a new operation. The others are code, or can wait. See [What is missing](#what-is-missing).

What happens when several people edit was worked out from the rules of the [live sync protocol](spec-proposals/live-sync-protocol.md) and of binc-rs. It was **not run** in the simulator.
Sizes and times were measured.

## The text

### The tree

As `binc tree` would print it, with ids for what is referred to. The words in quotes are names of nodes:

```
Trip report  text
  heading  level=1
    "Trip report"  run
  paragraph
    "We went by "  run
    "train"  run  strong=true
    ", which took "  run
    "six hours"  run  link=https://example.com/times                    #8
    note
      paragraph
        "Both ways."  run
    "."  run
  item  marker=bullet
    "Tickets"  run
    item  marker=bullet
      "Return, "  run
      "second class"  run  emphasis=true
  code  language=sh
    "make test"  run
  The station  image  source=station.jpg
  table
    column                                                              #22
    column  align=right                                                 #23
    row
      cell  column=→ #22
        "City"  run
      cell  column=→ #23
        "Hours"  run
  "six hours"  mark  from=→ #8  to=→ #8        with a comment (SP14): "Was it not seven?"
```

- **Blocks are nodes in one list,** in the order of the text: headings, paragraphs, items of lists, code, pictures, tables, quotes. This is where one list is needed, see
  [child-lists.md](child-lists.md#the-kinds-of-documents).
- **A heading is a block, and not a container** for what follows it. That is how Markdown has it. A paragraph becomes a heading with `Set Type` and a `level`, and keeps its id, its
  words and its comments. The price is in [Moving a section](#moving-a-section).
- **Items contain what is indented below them:** more items, or other blocks. An item has its own words and the blocks in it in the same list, told apart by type. Consecutive items
  are one list, and nothing groups them, as in Notion. So a paragraph becomes an item with `Set Type`, and indenting is one `Move Node`.
- **A footnote is where it is referred to,** as a `note` among the runs, with its blocks in it, as in OpenDocument. So it moves with its sentence, and its number is counted when it is
  shown. A list of footnotes at the end would be a second place to keep in step.
- **A table has columns and rows in one list,** and each cell says which column it is in. See [the spreadsheet](#the-spreadsheet), which has the same structure.
- **Pictures** are referred to, as decided for large media.

### Where the words are

Five ways, with a megabyte of text in 2,231 paragraphs, and typing 2,000 letters at the end of a paragraph of 600 in a shared document:

| | Nodes | File | Read | Memory | One typed letter | Two people in one paragraph |
|---|---|---|---|---|---|---|
| **One string for each paragraph** | 2,232 | 1.06 MB | 1 ms | 1.8 MB | The whole paragraph: 1,607 bytes on average | The last one wins, and the other one's letters are gone |
| **Runs of about a sentence** | 14,594 | 1.24 MB | 3 ms | 5.9 MB | The whole run: 26 bytes, with a new run every 40 letters | They only collide in the same run |
| **A run for each word** | 169,062 | 3.85 MB | 36 ms | 60 MB | A word | Only in the same word |
| **A node for each character** | 1,014,704 | 18.8 MB | 210 ms | 355 MB | Two operations: 18 bytes | Never |
| **An array of bytes** (SP10) | 2,232 | 0.74 MB | 3 ms | 1.2 MB | A splice: 13 bytes | The second change is rejected, and its author is told |

Each change in a shared document also has the header of its transaction, about 30 bytes. In a local file, typing costs nearly nothing, because a single edit replaces the one before.

- **One string** is what `text` in the conventions is today. It is fine for a description that one person writes. For a text that people write together, it is worse than it looks:
  whatever splits or joins paragraphs writes whole strings again. If Ann joins two paragraphs while Ben types a letter into the first, and Ben's change arrives later, the first
  paragraph is his version, and the second one is removed. **Its words are gone, and nobody is told.**
- **A node for each character** already merges like the data structures that were made for this: a new node goes after a sibling, and of two that go after the same one, the later is
  closer. But it takes 355 times the memory of the text.
- **An array** is small and has ranges, but elements have no ids, so the protocol rejects what it can't place. Generic tools would show numbers, and nothing checks that it is text.
- **Runs** are the middle. Their size is a choice of the editor, and not of the format: a sentence, or what somebody typed without a pause.

**Suggested: runs as child nodes,** with the words in the name of the node. Rule 7 of the conventions says that the name is what generic tools should show. With that, the tree
of the explorer and `binc tree` show the text itself, as above, and the search finds it.

What an editor does:

- **It types into a run that this person started,** and starts a new one after a pause or some 40 letters. Anywhere else, it adds a new run. In the middle of a run, it splits that
  first: the run gets the front as its name, and a new node behind it gets the rest, with the same attributes.
- **It never joins runs while others are there.** A joined run would lose the changes of whoever is in the second one.
- **It empties a run that something refers to,** instead of removing it.

### Formatting

- **Bold, italic, code and links are attributes of runs:** `strong`, `emphasis`, `link`. Formatting a range is to split the runs at both ends, and to set the attribute on each run
  between. That is what OOXML does, and how the marks of [ProseMirror](https://prosemirror.net/docs/guide/#doc) work: inline text is flat, and not a tree of nested formats. They are not tags,
  because tags belong to people.
- **A range that is a thing of its own is a node with two references** (SP17), to its first and last run: a comment, a bookmark, a suggestion. It has an id, can overlap others, and
  can reach over several paragraphs. New runs between the two are in it without a change. This is the idea of [Peritext](https://www.inkandswitch.com/peritext/), which ties ranges to
  the ids of characters, with runs instead.
- **A comment on a range** is a comment of the format (SP14) on such a node. Generic tools show it. The name of the node has the words as they were, to show when the runs are gone.
  SP14 left comments on ranges for later, and this needs no change there.

### The edits

**Two people typing in the same paragraph**

| | What happens |
|---|---|
| In different runs | Both are kept. Each changed only their own node. |
| Both start typing at the same place | Both new runs are kept, one after the other. The words of the two don't mix letter by letter. |
| Both split the same run, at different places | Each writes the front, and adds a node with the rest. The front of the later one wins. **Some words are there twice,** and none is lost. |
| One types at the end of their run, and the other splits it | The last writer wins. Either the rest is there twice, or **the new letters are lost.** Both see it happen. |

The last two need the same run and the same moment. With runs of a sentence that is rare, and it is still the reason why this is not good enough for an editor that people rely on.
Presence tells an editor which run somebody else has selected, so it can warn.

**Splitting a paragraph** (Enter)

- At the end, which is the usual case: one `Add Node`.
- In the middle: `Add Node` for the new paragraph, and a `Move Node` for each run behind the cursor.
- **What somebody else types into a run that moved is kept,** because the change names the run, and not the paragraph.
- A run that somebody else adds behind a run that has just moved stays in the old paragraph, usually at its end. The protocol says that the index counts if the sibling is not in that
  parent any more. Its words are kept, in the wrong paragraph.

**Joining two paragraphs** (Backspace at the start)

- A `Move Node` for each run of the second one, and `Remove Node` for the paragraph.
- What somebody else types into those runs is kept. A run that they *add* to the second paragraph at that moment is rejected, since its parent is gone, and they are told.
- Comments on the second paragraph are lost, because a comment can't move to another node. [conventions.md](conventions.md#in-binc-todo) found the same for tasks.

**Formatting a range while somebody types in it**

- Their letters go into a run, and the format into another attribute of it. Both are kept, and the new letters are bold.
- A run that they add at the same moment was made without the format: a few plain words inside the bold ones. The ranges with references don't have that problem.

**Moving a section** <a id="moving-a-section"></a>

- A `Move Node` for the heading and for each block until the next heading of that level: 9 bytes each, in one transaction.
- A paragraph that somebody adds to the section at the same moment goes along if it arrives after the move, because its place is "after that block". If it arrives before, it stays
  behind.
- With sections as nodes, it would be one operation, and the paragraph would always go along. But then every change of a heading's level would move blocks, and Markdown has no such
  node.

**A comment on a range:** split two runs, add the node with its two references, and `Add Comment`. About ten operations, however long the range is, and no other run changes.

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

- **Rows and columns are nodes,** so each has an id, and its own attributes: width, height, hidden, format. Their order in the sheet is the order on the screen.
- **Both are in the sheet's one list,** told apart by type, with ranges, charts and whatever comes later. Nothing keeps the columns in front. A program reads all rows when it opens a
  sheet, and finds the columns on the way. [child-lists.md](child-lists.md#what-was-measured) has what a group would save.
- **A `value` is one attribute of any type:** text, a number, a truth value, or a time (SP16). The last writer wins for each cell, which is what every spreadsheet does.
- **Results of formulas are not stored.** Every calculation would be a change by somebody. So a program without the formulas shows none of their results.
- **A range is a node with four references:** a merged area, a named range, the source of a chart, a filter. It grows when rows are inserted inside it. A named range has its name
  as the name of the node, so a formula that refers to the node doesn't change when it is renamed.

### Cells in two dimensions

A cell belongs to a row and to a column, and a node has one parent. Three ways:

| | A cell's column is | Insert a column | A row that is added at the same moment | 1000 × 1000 numbers |
|---|---|---|---|---|
| **By position** | Its place among the cells of the row | A new cell in every row | Has one cell too few: **everything behind is one column off** | 24.8 MB |
| **By reference** | A reference to the column | One operation | Has no cell there, which is right | 34.6 MB |
| **An array** (SP10) | The second dimension | One splice | Rejected, if it changes the same array | 5.3 MB |

**Suggested: children of rows, with a reference to the column.** A cell that doesn't exist is empty. The cells of a row are a set: their order means nothing. Rows own the cells
because rows are what is sorted, filtered and removed. A table in a text has the same structure.

If two people fill the same empty cell at the same moment, the row has two cells for that column. The last one counts, and the other is kept until somebody clears the cell.

### Formulas

**The text of a formula has names in braces, and a child node for each name** with references to a row and a column, or to a range. Two of them are the ends of an area.

| | |
|---|---|
| A row or a column is inserted or removed | No formula changes. An area grows or shrinks, because it is what lies between two rows. |
| A row that a formula uses is removed | The reference leads nowhere, which is the `#REF!` of other programs. Undo adds the row again with the same id, and the formula works again. |
| Rows are sorted | References follow the row, wherever it goes. `{price}*{amount}` of the same row stays right. |
| A range is renamed | No formula changes |
| Another sheet | The same, since ids are those of the document |
| Another workbook | The same, with a source (SP17). The name in the reference is shown while that document can't be read. |
| A cell is cut and pasted elsewhere | `Move Node` to the other row, and another column. The cell keeps its id and its comments. Formulas that used its old place still point there, so the editor writes those references again, in the same transaction. |

- **Sorting behaves as in a database, and not as in Excel.** There, a formula elsewhere that uses `B2` shows what is in the second row after sorting. Here it follows the row that was
  there. A program that wants the other behaviour has to move values instead of rows.
- **Why not `=SUM(B2:B9)` as text,** which generic tools could show better: inserting a row would write every formula below it again. A formula that somebody writes at the same
  moment, with the old numbers, would be **off by one row, and nobody is told.**
- When a formula is edited, its text is replaced and its references are added or removed. If two people do that at once, the last text wins, and the references of the other one
  are left over with names that nothing uses.

### The edits

| Edit | Operations | While others edit cells |
|---|---|---|
| Change a cell | `Set Attribute` | The last one wins for that cell |
| Fill an empty cell | `Add Node`, `Set Reference`, `Set Attribute` | See above |
| Insert a row or a column | `Add Node`: about 9 bytes | Nothing collides. Their changes name cells and rows by id. |
| Remove a row | `Remove Node` | A cell that somebody adds to it at that moment is rejected, and they are told |
| Remove a column | `Remove Node` for it, and for its cells | A cell that somebody adds for it doesn't count, since its column is gone |
| Sort 10,000 rows | 10,000 `Move Node`: 70 kB, 0.03 s | Kept. Two sorts at once give a mix of both orders. |
| Sort 100,000 rows | 0.88 MB, 3 s | The same |
| Width, format, hidden | `Set Attribute` on the row or the column | The last one wins |
| Merge cells, name a range | `Add Node` and four references | The area follows its rows and columns |

**Undo** needs nothing new. binc-rs reverses each edit only while nobody else has changed the same thing:

- Undoing an inserted row removes it, unless somebody has put a cell into it.
- Undoing a removed row or column adds it again with the same id. References to it work again.
- Undoing a sort moves each row back, except those that somebody has moved since.

### A million cells

1000 × 1000 numbers, read on 18 cores:

| | Nodes | Operations | File | Read | Memory of the tree |
|---|---|---|---|---|---|
| Cells by position | 1,002,002 | 2.0 million | 24.8 MB | 229 ms | 350 MB |
| Cells with a reference to the column | 1,002,002 | 3.0 million | 34.6 MB | 274 ms | 422 MB |
| One array of 64-bit floats | 2 | 6 | 5.3 MB | 3 ms | 8 MB |

binc-rs also keeps the operations in memory, which doubles the first two.

- **Up to about 100,000 cells, nodes are fine:** a tenth of the above, so 42 MB and 30 ms.
- **A million works, and is heavy.** Ten million don't.
- **Large and dense data belongs in arrays:** a node in the sheet that stands for many rows, with an array for its numbers. Updates of cells are small and merge well. But an array has
  only numbers, its elements have no ids for formulas and comments, and when somebody inserts a row, the changes that others made to it at the same moment are rejected. So it suits a
  block of measurements that was imported, and not the part of a sheet that people work on. How such a block sits among the rows was not worked out.

## What is missing

None of these is about the number of lists in a node. Sketches are proposals only.

| # | Gap | Where it hurts | The smallest thing that would close it |
|---|---|---|---|
| 1 | **A string can only be replaced as a whole** | Two people in one run. 1,607 bytes for a letter in a long paragraph. | A new operation, see below |
| 2 | **A node takes 277 bytes of memory in binc-rs,** and about 10 in the file | A million cells, or a run for each word | Code: a node has three lists and a name, also when they are empty. Worth more to both documents than any change to the format. |
| 3 | **Positions in arrays are rejected,** and not shifted (SP10 calls that the later step) | Inserting a row into a block of numbers that others edit | The same rule as for gap 1, for one dimension |
| 4 | **Arrays hold only numbers** | Columns of text in large tables | Strings as an element type, which SP10 mentions |
| 5 | **A place doesn't follow its sibling to another parent** | Somebody adds a run behind one that was just moved to a new paragraph | A flag for a place in `Submit`. Only the protocol, and only if it turns out to matter. |
| 6 | **A position in a text can't be a value** | Ranges have to end where runs end, so formatting splits runs | An attribute type for a position in a string, which every splice shifts. Much larger than the others, and maybe never needed. |
| 7 | **Many children in one node are slow** in binc-rs | Sorting 100,000 rows: 3 s | Code, see [child-lists.md](child-lists.md#other-gaps) |
| 8 | **A comment can't move to another node** | Joining paragraphs | Known since the conventions. Not looked at here. |
| 9 | **Presence only has nodes** | A cursor is "in this run", and not at a letter | Enough with small runs |

### Splice String

The gap that an office suite can't live with. As a sketch:

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID, with a way to mean the name of the node |
| 1+ | varint | start |
| 1+ | varint | how many to remove |
| 1+ | string | what to insert there |

- It is `Splice Array` (SP10) for a string. Undo is the same operation the other way round, with the text that was removed.
- **In the live sync protocol, positions are shifted,** and not rejected: the server knows which revision the sender had, and moves a position past the splices of the same string
  that came after it. The client does the same for its queue. SP10 calls this a well-known method, and it is: one string, one dimension, and a server that orders everything.
  After a `Set String` by somebody else, positions are unknown, and the change is rejected, as for arrays.
- **To be chosen:** whether positions count bytes of UTF-8, where one inside a character is invalid, or characters.
- Programs from before skip it and open the document read-only, as for every new edit.
- **What it gives:** two people can type in the same run, and a letter costs 13 bytes.
- **What it doesn't give:** a safe split. Splitting copies the rest of a run into a new node, and two people who do that at once still get it twice. So runs stay, and gap 6 stays open.

## What it says about the one list

Added to [child-lists.md](child-lists.md) as arguments:

- **Both examples of named lists go away when they are worked out.** A footnote belongs where it is referred to, and not in a second list. Rows and columns can be in one list, and
  the hard part, the cells, needs references in every design.
- **An item of a list has two lists in one node:** its words, and the blocks in it. Types tell them apart, which costs nothing. A group for each would add two nodes to every item.
- **The one list is what makes a text possible at all:** blocks of any kind in an order, and runs with notes and pictures between them.

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Are the words of a block child nodes, or one string? | **Child nodes** (runs). Splitting, joining and moving then never write words again. |
| 2 | Are the words of a run its name, or an attribute `text`? | **The name,** so that generic tools show the text. It would be the first use of names for long content. |
| 3 | Is a heading a block, or a node that contains its section? | **A block,** as in Markdown. Moving a section is then a move for each block. |
| 4 | Formats as attributes of runs, and ranges that are things as nodes with two references? | **Yes.** Comments on ranges then need no change to SP14. |
| 5 | Should `Splice String` be written as a proposal, with positions that the server shifts? | **Yes, as the next one.** It is the largest gap for texts, and SP10 already plans the same rule for arrays. |
| 6 | Are cells children of rows, with a reference to their column? | **Yes,** in sheets and in the tables of a text. 40 % more bytes than by position, and no edit can shift a table. |
| 7 | Do formulas have their references as child nodes, instead of `B2` in the text? | **Yes.** Inserting a row then changes no formula. |
| 8 | May sorting behave as in a database, where references follow the row? | **Yes,** and say so in the convention. |
| 9 | Should the memory of a node in binc-rs be reduced before any of this is built? | **Yes.** It decides how large both documents can be, more than the format does. |
| 10 | Strings in arrays, and blocks of numbers in a sheet? | **Wait** for an application that has such data. |
