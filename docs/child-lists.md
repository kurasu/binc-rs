# One list of children, or several?

Status: **a contemplation** of 2026-12-24, which the spec owner asked for. **Nothing here is decided,** and nothing was changed in the format, the crates or the spec. The
[questions](#questions-for-the-spec-owner) are at the end. [text-and-tables.md](text-and-tables.md) works out two documents in detail.

A node in binc has a type, a name, attributes, tags, and **one ordered list of child nodes.** It doesn't have several lists with names, such as `rows` and `columns`, or `body` and
`footnotes`. Is that the right design, for all kinds of documents?

## Verdict

**One list is right for the format, and nothing has to change now.**

- A named list is the same as one list in which every child has a label, as long as the order *between* the lists means nothing. Where that order means something, as in the body of a
  text, only one list can hold it. So one list can do both, and named lists can do one.
- What named lists would add is real, but small: a role that isn't the type of the child, speed for a node with several large kinds of children, and no group that two people
  create twice. All three can be had today, with types, group nodes and a few [rules for conventions](#rules-that-conventions-could-take). Measured, that is free in most
  documents, and costs 75 % more bytes and memory in the worst kind, which is a syntax tree.
- Named lists would cost more than they give: they touch `Add Node` and `Move Node`, the heart of v1, in every implementation, and every tool gets a second way to go down the tree.
- **The decision can wait without a price.** The only form of named lists that readers of v1 survive is a label on each child of the one list. That can be added later as a field
  at the end of the two operations, and no file from before would be wrong.

What really limits demanding documents is not the number of lists. It is [five other gaps](#other-gaps), such as text that two people can't type into at once.

## The four ways

A track in a music project has devices, clips and automation. As `binc tree` would print it:

```
A. One list, types tell          B. Group nodes                  C. Named lists (not in binc)
   the children apart

Bass  track                      Bass  track                     Bass  track
  Compressor  device               devices                         devices:
  Intro  clip  start=0               Compressor  device              Compressor  device
  Verse  clip  start=16              Reverb  device                  Reverb  device
  Reverb  device                   clips                           clips:
  Volume  automation                 Intro  clip  start=0            Intro  clip  start=0
                                     Verse  clip  start=16           Verse  clip  start=16
                                   automation                      automation:
                                     Volume  automation              Volume  automation
```

**D. Not children at all,** where something else fits better: a reference ([SP17](spec-proposals/sp17-references.md)) for what belongs to two places, and an array
([SP10](spec-proposals/sp10-binary-and-arrays.md)) for many numbers, such as the points of the automation.

| Edit | A | B | C |
|---|---|---|---|
| Add a device at the end of the chain | `Add Node` in the track, after `Reverb` | `Add Node` in `devices`, last. If the group isn't there yet, add it first. | `Add Node` with one more field, the list |
| Move a clip to another track | `Move Node` | `Move Node` into the `clips` of that track, which has to exist | `Move Node` with the list |
| Turn a clip into another kind | `Set Type` | `Set Type` and `Move Node` | The same as B |
| Remove all clips | `Remove Node` for each | `Remove Node` of the group | `Remove Node` for each |
| Find the devices | Look at all children | The children of `devices` | The list |

In A, the order of the two devices is their order in the list, and the clips between them don't matter. Nobody has to keep the kinds together.

## The kinds of documents

Chosen to differ in two ways: whether a document is *content in an order* or *records with fields*, and whether it has few large lists or many small nodes. The first three exist
here as [conventions](conventions.md).

| Document | What a node holds | Does the order between the kinds mean something? | One list | Named lists |
|---|---|---|---|---|
| **Outline, notes, tasks** | More of the same, to any depth | There is one kind | Ideal | Which list is the outline? |
| **Calendar** | An event has participants, changes, and tasks or events in it | No | In use: three types in one list | Fine |
| **People** | A person has contacts, where `kind` says if it is a phone or an address | No | In use | Fine |
| **Text** | A body of paragraphs, pictures, tables and lists | **Yes, it is the content** | Needed | Only as one list named `body` |
| **Drawing, slides, scene** | Shapes of many kinds, in the order in which they cover each other | **Yes** | Needed | The same |
| **Diagram** | Boxes and lines. A line refers to two boxes. | Yes, if lines can cover boxes | Good | Two lists lose that order |
| **Music or video project** | A track has devices, clips, automation, and tracks in it | No. Clips are ordered by their time, not by the list. | Works by type | Natural |
| **Table, spreadsheet, database** | Rows and columns, both large, and cells that belong to both | No | Slow to search, see [below](#what-was-measured) | Natural, but the cells are still a problem |
| **Form, database with views** | Fields, records, and views that each have their own order of the same fields | No | Works | Doesn't help with the views |
| **Mail, chat** | A message has recipients in three roles, attachments and answers | No | Works: a `kind` for the role | Natural |
| **Settings** | Keys with values, and groups of them | No | Attributes, and a node for each group | Natural |
| **Syntax tree, formula** | Many small nodes, each with a few children in fixed roles: condition, then, else | No, the role is all | **Hurts most** | Natural |

What this shows:

- **Named lists never replace the one list.** Text, drawings and outlines need an order over children of different kinds. So the question is not "one or several", but
  whether there should be several *in addition*.
- **One list hurts most in a syntax tree.** The type of a child says what it is (`a < b` is a comparison), and not what it is for (the condition). So the role needs a label, and there
  are very many small nodes. This is the home of named fields: [ESTree](https://github.com/estree/estree/blob/master/es5.md) has `test`, `consequent` and `alternate`, and
  [MPS](https://www.jetbrains.com/help/mps/structure.html) declares children with a role.
- **One list is slow, not wrong, in a table,** where finding 50 fields among a million records means looking at all of them. A group node solves that.
- **Named lists would hurt most in outlines,** and wherever things of different conventions are put into each other. The convention for events says that "events and tasks can be in each
  other". With one list, the two conventions don't have to know each other. With named lists, a task in an event has to be in *some* list, which the convention for events would
  have to name. So there would have to be a list that belongs to nobody, and that is the one list again.
- **Most lists in records are sets.** Clips are ordered by their time, events by their start, messages by their date. For those, the list only says what belongs to what, and adding
  one at the end never collides with anybody.
- **The hard cases are hard in every design.** A cell belongs to a row and a column. A view has its own order of fields that are somewhere else. A slide has an order of animations over
  shapes that already have an order. A node has one parent and one place, with one list or with ten. These need references.

## What other formats do

| Format | Children | How kinds and roles are told apart |
|---|---|---|
| XML and the [DOM](https://dom.spec.whatwg.org/#concept-tree) | One ordered list, and attributes next to it | By the name of the element, and by elements that only group, such as `thead` and `tbody`. In HTML, a child can also carry a label for where it belongs, the [`slot`](https://html.spec.whatwg.org/multipage/scripting.html#the-slot-element) attribute. |
| [ProseMirror](https://prosemirror.net/docs/guide/#doc) | One list | A schema says which sequence of types a node allows. Text inside a paragraph is a flat sequence with marks, and not a tree. |
| [Notion](https://www.notion.com/blog/data-model-behind-notion) | One list: an array of the ids of its blocks | By the type of the block. Columns are [blocks that only group](https://developers.notion.com/changelog/column-list-and-column-support). |
| [Figma](https://www.figma.com/blog/how-figmas-multiplayer-technology-works/) | No list is stored: each object has its parent and a position, and the server orders the changes | By type. Small lists, such as the fills of a shape, are values, where the last writer wins. |
| [SpreadsheetML](https://learn.microsoft.com/en-us/office/open-xml/spreadsheet/structure-of-a-spreadsheetml-document) | XML | Elements that group, in a fixed order: `cols`, `sheetData`, `mergeCells` |
| [OpenDocument](https://docs.oasis-open.org/office/v1.2/OpenDocument-v1.2-part1.html) | XML | Columns and rows are both directly in the table, told apart by name, with the columns first |
| [DAWproject](https://github.com/bitwig/dawproject) | XML | Elements that group: `Structure`, `Lanes`, `Clips`, `Notes`, `Points`. Some have properties of their own, such as the unit of time of `Lanes`. |
| JSON, and with it Automerge and the maps of Yjs | Any number of named lists | By the name of the field. Moving something from one list to another is removing and adding it, which loses what others did to it. [Moving with identity](https://martin.kleppmann.com/2020/04/27/papoc-list-move.html) is research there. |
| [ESTree](https://github.com/estree/estree/blob/master/es5.md), [MPS](https://www.jetbrains.com/help/mps/structure.html) | Named fields or roles | By the field |
| [tree-sitter](https://tree-sitter.github.io/tree-sitter/using-parsers/2-basic-parsing.html) | One ordered list | Some children have the name of a field: a label on the child |
| [MathML](https://www.w3.org/TR/MathML3/chapter3.html#presm.mfrac), Lisp | One list | By position: the first child of a fraction is the numerator |

- **Formats for content that people write have one list. Formats for records that programs write have named fields.** binc is of the first family: attributes and one list, as XML.
  That was decided long ago, and it fits documents.
- **Every format with one list has grown elements that only group.** That is the usual price, and it is accepted.
- **The middle way exists twice,** in tree-sitter and in the slots of HTML: one list, and a label on the child that says what it is for.
- **binc has something that the formats with named lists lack:** a node keeps its id when it moves, so a move between lists loses nothing. It comes from the rule that a node has one
  parent, and Figma got it the same way.

## The case for named lists

As strong as it can be made:

1. **A role belongs to the connection, not to the child.** The same type can be in two roles: a person as `to` or `cc`, an expression as condition or as result. With one list,
   every convention has to put the role somewhere, and each will do it in its own way: a `kind`, a group, a type. Generic tools then can't know which children belong together.
   **This is the argument that made references part of the format** (SP17) instead of a convention with `uid`: so that tools can follow them without knowing the application.
2. **Older programs are not disturbed.** A list that a program doesn't know is not in its way. With one list, new kinds of children appear between those that it shows, and it must have
   been written to skip them.
3. **First and last are clear.** "The first row" is a place of its own. In one list it is "after the last column", or whatever happens to be there.
4. **Nothing is created twice.** A group node that is made when it is first needed is made twice when two people need it at the same moment. A named list can't be.
5. **Speed.** The fields of a table are a list of 50, and not 50 among a million.
6. **Fewer nodes.** No node for each group, which costs 277 bytes of memory in binc-rs today.
7. **Data in JSON, and from any API, fits without an extra node** for each array.

## The case against

1. **The one list is needed anyway,** so named lists are a second way to do the same. Two conventions would solve the same problem differently, and every generic tool
   would have to handle both.
2. **They touch v1.** `Add Node` and `Move Node` say where a node goes. See [below](#what-it-would-do-to-v1) for what that means for readers.
3. **Everything that knows about places gets a second axis:** places in the live sync protocol, positions for undo, the comparison of two states, compaction, the dumps and test files of the
   conformance suite, paths such as `People#/Walter Sobchak`, the JSON of the command line, the trees of the explorer and the terminal, and the import and export of XML.
4. **A list is not a thing, and a group node is.** A group can have attributes, such as the unit of time of the lanes in DAWproject. It can have comments (SP14), be the target of a
   reference (a chart that shows "the records of that table"), be selected, be moved and be removed with one operation. In formats with groups, some of them got properties
   later. A list could get none.
5. **Different conventions nest without knowing each other** only if there is a list that belongs to nobody.
6. **They solve none of the hard cases:** cells, views, a second order, one child in a role, ranges in a text.
7. **The reason for SP17 doesn't apply.** References had to be in the format because the server replaces aliases in them, and can't know that a number in an attribute is an id. Nothing in
   the server has to know what a child is for. And a tool can group children by their type by itself.

Arguments 1 to 4 for named lists are answered by rules, see [below](#rules-that-conventions-could-take), and 5 to 7 by measurements.

## What two worked examples add

[text-and-tables.md](text-and-tables.md) works out a text editor and a spreadsheet for several people at once, like Google Docs and Sheets. For this question, it shows:

- **Both examples from the top of this page go away when they are worked out.** A footnote is best where it is referred to, among the words, as in OpenDocument. So there is no list of
  footnotes next to the body. Rows and columns are fine in one list, because a program reads all rows of a sheet anyway. The hard part is the cells, which need a reference to their column in
  every design.
- **What people split and join while others type is better a sibling than a parent.** A paragraph that contains its words has to move them when somebody presses Enter, and takes
  along what others add when it is removed. A node that only starts the paragraph, in the same list as the words, has neither problem: Enter adds one node, and Backspace removes one.
  Automerge has blocks like that. It needs one list in which kinds are mixed, and where the order between them is the content. Named lists and group nodes would be
  the wrong tool there.
- **So a text is one long list:** words, the nodes that start blocks, and the nodes that ranges, comments and suggestions are, told apart by type. That makes
  [many children in one node](#other-gaps) the thing to make fast in the code.
- **What makes those two documents hard is elsewhere:** a string that can only be replaced as a whole, a place after a sibling that somebody has removed, and the memory that a node
  takes.

## Judged one by one

### Indexes and places when several people edit

- **An index in a file counts all children.** So in a list with several kinds, "the third column" is not index 2. A program finds it by going through the list. No program may give
  an index a meaning.
- **Places (after a sibling, first, last) work in a mixed list, if no kind has to be together.** A new column goes after another column, or last. The order of the columns comes out
  right, whatever is between them.
- **They break a rule that keeps kinds together.** Say that a table has its columns first: `C1 C2 R1 R2`. Ann adds a column after `C2`. At the same moment, Ben adds a row in front of
  `R1`, whose place is also "after `C2`". The later one ends up closer to it: `C1 C2 R0 C3 R1 R2`. No operation was invalid, and a column is among the rows. A program that
  reads "columns, then rows" is wrong now. One that only looks at the order within each kind sees three columns and three rows, in the right order. OpenDocument has this rule, and
  could not be edited this way.
- **Group nodes** make places independent for each kind. Their own problem: two people who add the first footnote both add the group. And if one person removes a group while
  another adds something to it, that change is rejected, and its author is told.
- **Named lists** would have neither problem. Here they are a little better than both.

### Undo

- With A and B, nothing is new: adding, moving and removing nodes is reversed as today, also in a shared document.
- **A role in an attribute can come apart from the place.** Moving somebody from `to` to `cc` is then one or two edits. In a shared document, undo reverses each edit only while nobody
  else has changed the same thing. So it can put a node back and leave its role. With group nodes and with named lists, the role *is* the place, and that can't happen.
- A group that was added together with its first child is only removed by undo if nobody else has put something into it. binc-rs does that already.

### Moving between lists

| | Operation | The node keeps its id and its comments |
|---|---|---|
| Another type in the same list (a paragraph becomes a heading) | `Set Type` | Yes |
| Another role in an attribute | `Set Attribute` | Yes |
| Another group | `Move Node`, as in v1 | Yes |
| Another named list | `Move Node` with a new field | Yes |

All four are fine. This is where formats with named lists in JSON have trouble, and binc has none in either design.

### Bytes, memory and speed

Measured, see [below](#what-was-measured):

- **Telling children apart by type is free.** It costs exactly as much as not telling them apart.
- **A group node for each role costs 75 % more** in the file and in memory, when every small node has three roles. That is the worst case. For a table with a million records, two group
  nodes cost nothing.
- **A role in an attribute nearly doubles the file,** because the value is text, and text is written every time. Only types, attributes and tags have their names once.
- **A mixed list is slow to search when it is large:** 29 ms to find the fields among a million records. A program can do that once and remember it.
- **Inserting among a million children takes 60 to 120 µs,** in any design, because binc-rs keeps children in a plain list. [throughput.md](throughput.md#what-is-still-serial)
  has that already. It is the code and not the format.
- Nothing here forces work through one core. A node with many children is read like any other.

### What generic tools can show

- **With one list, every document is an outline.** `binc tree`, the explorer and the terminal show everything, and paths lead everywhere. No tool has to know an application.
- **Small mixed lists read well.** The event in [conventions.md](conventions.md) has participants and changes mixed, and nobody is confused.
- **Large mixed lists don't:** 50 fields somewhere among a million records. Group nodes read best here, because the name of the group is a line in the tree. A tool can also
  offer to group children by type, without a change to any document.
- **Named lists** would look like group nodes in a tree, after every tool was changed to show them.

### How conventions grow

Rule 3 of the conventions says that a program keeps what it doesn't know, and moves it along. That works in the same way for all three designs:

- **One list:** a new kind of child is in the same list. An older program sees it, can show it as something unknown, and has to skip it. It breaks if it counts children.
- **Group nodes:** a new group is one unknown child, which is easy to skip. An older program finds what it knows inside by rule 1, which says to look for types anywhere.
- **Named lists:** an older program never sees the new list, unless it asks for all lists. When it copies or joins nodes, it has to ask for them anyway.

So named lists make it a little harder to do the wrong thing, and equally hard to do the right thing.

### What it would do to v1

| | What changes | A reader of v1 |
|---|---|---|
| **A label on the child.** One more field at the end of `Add Node` and `Move Node`: the role, an id with a name, as for types. The index still counts all children. | The meaning of nothing | Skips the field (SP3), and sees the same tree, with all children in one list and in a valid order |
| **Separate lists, each with its own indexes,** in new operations | Two operations, and the model of a node | Skips them, doesn't know those nodes, and fails at the next operation that uses one. So the file needs version 2. |
| **Separate lists in `Add Node` and `Move Node` themselves** | Two operations of v1 | Reads a wrong tree, or fails at an index |

- Only the first is compatible, **and it is not another data structure than one list.** It is a standard place for the label, with its name written once.
- **Java** ignores the size of the operations that it knows, so it has to follow SP3 before any field can be added: [`Operation.java`](https://github.com/kurasu/binc-java) reads four
  numbers for `Add Node` and goes on. **Python:** `pbinc` only has the encoding of numbers so far, and the reference reader in `conformance/reference` would change like the others.
  The **web client** uses the Rust crates, and needs changes only where it shows children.
- For separate lists, each implementation changes its node (one list becomes a map of lists), both operations, and everything that walks the tree.

The spec owner has said that v1 could change for a real roadblock. This is none: every document above can be stored today.

## What was measured

On 2026-12-24, on a Mac with 18 cores, with a throwaway program of 440 lines that uses `binc` as it is. It is not in the repository. Times for reading are the best of three,
with everything that belongs to reading a file. Memory is that of a copy of the tree, counted by the allocator, without the journal.

**100,000 nodes, each with three children in three roles,** as in a syntax tree:

| The role is told by | Nodes | Operations | File | Read | Memory |
|---|---|---|---|---|---|
| Nothing (the position) | 400,001 | 401,002 | 3.98 MB | 54 ms | 111 MB |
| The type of the child | 400,001 | 401,004 | 3.98 MB | 53 ms | 111 MB |
| The name of the child | 400,001 | 701,002 | 7.48 MB | 75 ms | 112 MB |
| An attribute with text | 400,001 | 701,003 | 7.78 MB | 79 ms | 134 MB |
| A group node for each role | 700,001 | 701,005 | 6.98 MB | 96 ms | 194 MB |
| A label in `Add Node` (estimated: one byte for each) | 400,001 | 401,004 | 4.28 MB | | |

A node takes about 10 bytes in the file and 277 bytes in memory. So whatever adds nodes costs memory first. That is the code: a node has three lists and a name, also when they are empty.

**A table with 50 fields and many records,** all in one node, or in two groups:

| | 100,000 records, one list | Groups | 1,000,000 records, one list | Groups |
|---|---|---|---|---|
| Find the fields | 2.7 ms | 0.001 ms | 29 ms | 0.001 ms |
| Add a field after the last field | 12 µs | 0.5 µs | 119 µs | 0.5 µs |
| Add a record in the middle | 6.5 µs | 6.4 µs | 60 µs | 61 µs |
| Add a record at the end | 0.5 µs | 0.6 µs | 0.5 µs | 0.6 µs |

Adding the field *last* instead, which a mixed list allows, takes 0.5 µs as well.

**Putting the children of one node into another order,** with a `Move Node` for each, in one transaction:

| Children | Time | In a shared document | In the file |
|---|---|---|---|
| 10,000 | 0.03 s | 0.06 s | 0.07 MB |
| 100,000 | 2.95 s | 5.9 s | 0.88 MB |

**Not measured:** named lists themselves, since no program has them. Their memory was not estimated either.

## Follows from the one list, or not

**These follow from it:**

| | How much it matters | What answers it |
|---|---|---|
| A role needs a label or a group | Free with types. 75 % more for groups in a syntax tree. | Rules 1, 2 and 5 below |
| Finding one kind means looking at all children | 29 ms for a million | A group, or the program remembers |
| An index means nothing for one kind | A mistake that is easy to make | Rule 4 |
| A group that is made late is made twice | Rare, and nothing is lost | Rule 5 |
| "First" and "last" are those of all children | Only matters if kinds must be together | Rule 3 |

### Other gaps

**These would be the same with named lists:**

1. **Text.** A string is one value, so two people can't type into the same word, and nothing can refer to a range of it. A node for each word gets around most of that. An operation that
   changes a range of a string is the largest thing that is missing for an office suite. See [text-and-tables.md](text-and-tables.md#the-smallest-additions).
2. **Two dimensions.** A cell belongs to a row and to a column, and a tree gives it one parent. The same goes for the grid of scenes and tracks in a music program. See the same page.
3. **A second order over the same nodes:** the fields in each view of a database, the animations of a slide. Today that is a node for each entry, with a reference. A value that is a
   list of references doesn't exist. *The smallest thing that would close it:* references as an element type of arrays with one dimension, so that the server can replace aliases in
   them. Then a view can set its whole order with one operation. Only if an application needs it.
4. **One child in a role.** When two people set "the header" at once, both nodes stay, with any kind of list. For an attribute, the last writer wins, and for children nobody does.
   *Without a change:* a rule that the last one of its kind counts, or a reference in the parent that says which one it is.
5. **Many children in one node,** in binc-rs: inserting takes time for each sibling behind, and sorting 100,000 children takes 3 s, because every move goes through the list
   twice. The format doesn't require that. A sort is also one `Move Node` for each child, 9 bytes. *If it matters:* a tree of children in the code. An operation that gives
   the whole new order would be smaller, but not worth an id yet.

Also noticed: the Java implementation doesn't skip fields at the end of an operation (SP3), which every later addition to an operation of v1 needs.

## Rules that conventions could take

As a proposal for [conventions.md](conventions.md), not written there:

1. **Tell children apart by their type.** It costs nothing.
2. **If the same type has several roles,** say it in an attribute of the child that the parent's type defines, as `kind` in `binc.contact`. For many small nodes, prefer a type
   for each role.
3. **The order between kinds means nothing,** unless the convention says that it is the content, as in the body of a text. No convention says that kinds are together, or
   which comes first. A program puts a new node after the last one of its kind, or last.
4. **An index is never a meaning.** Not "the first child is the title".
5. **Use a group node** when the list itself needs attributes, comments, or to be referred to, or when it is large, next to others, and programs need the others without it. It has a type, such as `binc.table.rows`,
   because names belong to people, who can change them. Add it together with its parent. **A reader takes all groups of that type in a node as one list,** in their order, because
   two people can add it at the same time.
6. **Groups that people make are another thing:** a [`binc.folder`](conventions/folder.md), or a node without a type, as rule 1 of the conventions says already. Programs look through them. A group of a
   convention has a type of that convention.
7. **Where only one child of a kind counts, it is the last one.** The others are kept.

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Does a node keep exactly one ordered list of children in v1.1? | **Yes.** Every kind of document above can be stored, and the kinds that people write need it. |
| 2 | Should a child be able to have a role in the format, as a field at the end of `Add Node` and `Move Node`? | **Not now.** It is the only form of named lists that v1 survives, and it can be added later without converting anything. Look at it again if documents like syntax trees become a goal, where it would save 40 % of the bytes against groups. |
| 3 | Separate lists with their own indexes? | **No.** They need version 2 of the file, and give nothing that a label doesn't. |
| 4 | Should the rules above go into the conventions? | **Yes,** after a convention with several kinds of children has tried them. A table is the obvious one. |
| 5 | Are group nodes typed, or nodes without a type and with a name? | **Typed,** with a type of their convention, for what programs look for. `binc.folder` and nodes without a type stay what people use for order. |
| 6 | References as elements of arrays, for a second order? | **Wait** for an application with views. |
| 7 | A tree instead of a plain list for children in binc-rs, and an index by type? | **When an application has 100,000 children in one node.** It is in [throughput.md](throughput.md) already, and no format question. |
| 8 | Should the Java implementation follow SP3 soon? | **Yes,** whatever is decided here. |
