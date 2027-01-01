# Ideas for more operations

Status: **a contemplation** of 2027-01-01, which the spec owner asked for. **Nothing here is decided or built,** and nothing was changed in the format, the crates or the spec. The [questions](#questions-for-the-spec-owner) are at the end.

Which other operations could the format get in [v1.2](spec-proposals/binc-v1.2.md) or after it, and would really be useful?

## Summary

- **Two operations are worth deciding for v1.2:** marks on ranges of a text, which comments and suggestions need, and an exact number for money.
- **The most useful idea is not an operation.** A condition on a change, "only if nobody has changed this since", belongs to the live sync protocol. It answers five of the directions that were looked at.
- **Most ideas fail at the same question:** a convention, the protocol or the code can do it, and then older programs keep working.
- **When to decide depends on the kind.** An operation that changes nodes makes every older program read-only for documents that use it. Today there are hardly any older programs, so such an operation is cheap now and dear after v1.2 is published. One that can be ignored (160 to 191) can come at any time.

| | Idea | Verdict | Reason |
|---|---|---|---|
| 1 | [Marks on ranges of a text](#1-mark-text) | **For v1.2** | Comments on words, suggestions and bookmarks all need a range that follows the text and can overlap. SP19 lists it as a limit. |
| 2 | [An exact number](#2-set-decimal) | **Decided** on 2027-01-02, as [digits in the unit](spec-proposals/sp24-decimal.md), for v1.1 | `12.50 EUR` is a float today. It is one more type of value, and those are cheapest to add before v1.2 is out. |
| 3 | [A condition on a change](#3-a-condition-on-a-change) | **Not an operation:** to the protocol, with version 3 | Claims, safe removals, and changes made offline that should not overwrite newer ones |
| 4 | [Copy Node](#4-copy-node) | Later | Duplicating a page, a sheet or a layer sends everything again today. The rules for new ids come first. |
| 5 | [Add To Number](#5-add-to-number) | Later, with the first program that counts | The only way for two people to add to the same number. No program needs it yet. |
| 6 | [Earlier History](#6-earlier-history) | Later, with references to large media | Compaction could keep the old history in a file next to the document. It is the same kind of reference. |
| 7 | [Authors by id](#7-smaller-things-for-later) | Later, after measuring | The header is 45 of the 57 bytes of each key that is typed |
| 8 | [A signature](#7-smaller-things-for-later) | Later, after rights | Can be ignored by older programs, but means little until people have keys |
| 9 | [Moving a part of an array](#7-smaller-things-for-later) | Later | Shifting positions in arrays comes first, and that is protocol |
| 10 | [The whole order of children at once](#7-smaller-things-for-later) | Later, if sorting turns out slow | A third of the bytes of one `Move Node` each. The 3 s for 100,000 rows are the code. |
| 11 | Bringing back a removed node | **Not an operation:** a convention for a trash | See [below](#the-trash) |
| | [Locks, rights, expiry, constraints, formulas and others](#not-at-all) | **Not at all** | Another layer does it, or the state of a document would depend on something outside of it |

## How they were judged

Each idea had to pass these, in this order. Most stop at the first:

1. **Can a convention, an attribute, the protocol or the code do it?** Then it is no operation. A file has final positions and final values, and the rules for people who edit at the same time are in the protocol ([SP10](spec-proposals/sp10-binary-and-arrays.md), [SP19](spec-proposals/sp19-texts.md)).
2. **Is there a program that had to work around it?** A need that nobody has met yet can wait.
3. **What does an older program see?** If nodes are the same without it, it can have an id from 160 to 191, and older programs go on editing. [Units](spec-proposals/sp21-units.md) were decided that way.
4. **Does it hold when two people do it at once, with undo, and after compaction?**
5. **What does it cost** in five libraries, in the two that shift edits (Rust and Swift), and when a file is read? Nothing may add a serial step.

One rule came out of this that every new operation should follow: **it is never invalid because of something that somebody else, or an older program, may have done at the same moment.** Then nothing happens instead, as for [`Set Unit`](spec-proposals/sp21-units.md#changed-while-it-was-built). Otherwise a whole transaction is lost, or two programs disagree about which file is valid.

## The best ones

### 1. Mark Text

**What for.** Ann selects "six hours" and writes a comment. Ben suggests to replace a sentence, and Ann accepts it later. A table of contents refers to a phrase. All three are a range of characters that belongs to something, moves when others type in front of it, and may overlap with other ranges.

**Today.** Comments are on whole paragraphs. A format can mark a range, but a character has one value for each format, so two comments can't overlap. The way around is a format name for each comment, and names are never removed from a document.

**Why an operation.** The range has to follow the text in every reader, also through `Move Text` when a paragraph is split. Formats already do that, because they are on the characters. So a mark is a second thing on a character: a set of nodes, next to its formats. Stored positions that every reader has to shift would be the other way, and a much larger rule.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | field, which has to be a text |
| 1+ | varint | start |
| 1+ | varint | length |
| 1+ | varint | Node ID of the mark: the node that the range belongs to |
| 1 | bool | true to add the mark, false to remove it |

- **The range of a mark is all characters that have it,** in all texts, in the order of the document. So it can go over several paragraphs.
- **What the range means is the type of its node:** a suggestion, a bookmark, or a node that only has comments ([SP14](spec-proposals/sp14-comments.md)) on it. That is a convention, like the names of formats.
- **New characters get the marks that the characters on both sides have.** So a comment doesn't grow at its ends, and a letter typed inside of it belongs to it. An editor that wants a suggestion to grow marks what it types.
- `Move Text` takes marks along. `Set Text` replaces the text, so they are gone, and compaction writes them after it.
- The node of a mark doesn't have to exist, as for references. If it is removed, the marks mean nothing, and undo brings the meaning back.
- **A suggestion needs nothing else.** Text that would be added is typed with a mark. Text that would be removed gets one. Accepting removes the mark or the text.

**At the same time.** The server shifts the range exactly as for `Format Text`. Undo removes the mark from where the range is now. Both are a few lines next to what exists, in Rust and in Swift.

**Older programs.** The characters and formats are the same without it, so its id can be one that is ignored. A program with texts but without marks keeps editing, and only its undo of removed text brings that back unmarked. For this, a range that doesn't fit the text must not be invalid: nothing happens to the part outside. A client sends it only to a server that lists it as known, because others wouldn't shift it.

**Cost.** A small set of ids on each piece of a text, in five libraries. Nothing is serial: a mark concerns one paragraph.

**Pictures inside of a paragraph need no operation.** A placeholder character (U+FFFC) with a format that refers to the picture's node works with SP19 as it is. So whatever a [reference to large media](spec-proposals/binc-v1.2.md#to-be-worked-out) becomes, it should be on a node, or allowed as the value of a format.

### 2. Set Decimal

**What for.** A receipt of 12.50 EUR, split among three people. [Expenses](conventions-ideas.md#12-expenses) wait for it, and a spreadsheet wants it for every column of money.

**Today.** A `float 64` with the unit `EUR`. It shows 12.5, and 0.1 + 0.2 isn't 0.3. A whole number of cents is exact, but every generic tool shows 1250 EUR.

**Why an operation.** It is a type of value, and those are operations here. [SP21](spec-proposals/sp21-units.md#money) already describes it: a whole number, and how many of its digits are behind the point.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 8 | int 64 | the number without its point |
| 1 | uint 8 | how many digits are behind the point, 0 to 18 |

- 12.50 is 1250 with 2 digits. It is another value than 12.5, so what was typed is kept.
- **It is a number:** its unit is set with `Set Unit`, and the same rules count.
- The last writer wins, and undo and compaction treat it like every other number. Nothing is calculated by the format.

**Older programs** open a document that has one read-only. That is the price, and the reason to decide it **before v1.2 is published:** after that, every type of value that is added costs all programs from before.

**The other way,** in the spirit of `Set Unit`: the float stays, and an operation that can be ignored says "this number has 2 digits". Programs that know it round to them, which is exact for up to 15 digits. Older programs keep editing. But exact then depends on every program rounding, and 15 digits are not enough for every currency. See [question 4](#questions-for-the-spec-owner).

**Cost.** The smallest of all: one more `Set` next to fourteen others, in five libraries.

### 3. A condition on a change

**Not an operation.** It is the best answer to five directions, so it is here.

**What for.**

- **A claim.** Ann and Ben both take the same task. The later one wins, and nobody is told.
- **A task that repeats.** Completing it moves `due` to the next day. From two devices without a connection, it moves twice.
- **A removal.** Ann removes a section while Ben adds a paragraph to it, and his paragraph is gone. The demo editor [leaves empty sections](spec-proposals/sp19-texts.md#limits) in the document for this reason.
- **An old change from a phone** that was offline for a week overwrites what was set yesterday, because it arrives later.
- **Locks.** A claim that is checked needs no lock.

**Why not an operation.** The file has what happened, and a condition that held needs no record. The server is the only one who can check it, in its order. `Submit` already ends with the last revision that the client has seen, and the server already rejects outdated positions in arrays, and removals of nodes that [text was moved into](spec-proposals/sp19-texts.md#moved-ranges-).

**The sketch,** for `Submit`, for each transaction: a list of what has to be as the client saw it.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | what: the name, one attribute, the list of its children, or everything below it |

- The server rejects the transaction if somebody else changed that after the revision in `Submit`. The client gives it up in its queue in the same way, and tells the user, as for arrays.
- If the history before that revision was removed, nobody knows, and it is rejected.
- An application asks for it in `transact`. Files need nothing: they are locked while open.

**Cost.** Rust and Swift, in the engines and the queue. The server looks through the operations since that revision, which it has. After a week offline that is many, so it should be measured.

### 4. Copy Node

**What for.** Duplicate a page, a sheet, a row with its cells, a layer of a painting. Today the program adds every node again and sets every value again. For a layer, that is tens of megabytes in the file and over the network, for data that the server has.

**The sketch.**

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | parent of the copy |
| 1+ | varint | index there |
| 1+ | varint | number of nodes |
| for each: 2+ | 2 varints | the node to copy, and the id of its copy. Parents come before their children. |

- Each copy has the type, name, attributes, units, tags and texts that its node has at that moment. So what somebody typed a moment before is in it. Comments are not copied.
- References and marks that lead to a copied node lead to its copy.
- **Every new id is written out.** A count would be shorter, but then the ids depend on what others added to the subtree, and a later change of the same person could end up in another node. Nodes that others added are not copied.
- Undo removes the copy, while nobody changed it. Compaction writes the copy out as nodes.

**Why later.** The protocol has an [open point](spec-proposals/live-sync-protocol.md#not-covered-yet) about operations other than `Add Node` that create ids, which has to be settled first. And if large media become references, copying a picture is cheap already. What stays are arrays that are worked on, and long texts.

**Cost.** Medium: the same deep copy, with redirected references, in five libraries. Applying it takes time for each node, but arrays can share their parts.

### 5. Add To Number

**What for.** The stock of a shop, how often a recipe was cooked, points in a game. Ann adds 2 and Ben adds 3, and with `Set` one of them is lost.

**Instead.** Where it matters who did it, such as a vote, a node for each is better, and works today. A condition (3) also works, but the second person has to try again.

**The sketch.** Node, attribute, and the amount: an `int 64` for whole numbers, a `float 64` for others. Nothing happens if the attribute isn't a number. A result outside of the type stays at its limit. The unit stays.

- Two people, or one of them offline: both count, in any order. Undo adds the opposite, also after others have changed the number. No other undo is that simple.
- Compaction writes the result.
- Older programs read-only. So it waits for a program that needs it.

### 6. Earlier History

**What for.** Compaction makes a document small and fast to open, and loses who changed what. The old file could be kept next to it, and the new one could say so. A history view then reads on into the old file, and everybody else never loads it.

**The sketch.** One operation that can be ignored, in the first transaction of a compacted file: the hash of the document at the new beginning, which the checkpoints give, how many operations were removed, and where the old file is.

**Why later.** "Where it is, with a hash" is what the reference to large media will be. Whoever drafts that should allow a document as the target. Until then, keeping the old file is something a program can do without telling anybody.

### 7. Smaller things for later

- **Authors by id.** `Define Author`, and a field at the end of `Transaction` ([SP3](spec-proposals/sp3-operation-size.md)) instead of the name. Both can be ignored. It saves the name, perhaps 20 of the [57 bytes for each key](text-and-tables.md#the-history-that-typing-makes). Waiting for the end of a word saves more, and is code. Measure first.
- **A signature.** An operation that can be ignored, with a key and a signature of the document's hash at that point, which covers all history before it. Useful when the server is a provider that people don't want to trust about who wrote what. But it signs history, which compaction removes, and people have no keys yet.
- **Moving a part of an array** along one axis, as `Move Text` does for texts: rows of numbers, or a piece of a recording. Today that is a removal and an insertion with all the data. First, positions in arrays should be shifted instead of rejected, which SP10 planned, and which is protocol.
- **The whole order of children at once.** Listed children take the places that they have together, in the new order, and others stay. Of two sorts at once, the later one wins, instead of a mix. It is about 3 bytes for each child instead of 9. [child-lists.md](child-lists.md#other-gaps) found it not worth an id yet, and that still holds.

## The trash

Removing a node is where programs had the most trouble:

- What others add to it at the same moment is gone, or rejected if it arrives later. After an hour offline, that can be a page.
- Undo adds the node again with everything below it. For a sheet, that is the whole sheet, sent again.
- `binc-todo` has its own `trashed`, which the calendar doesn't know (`FINDINGS.md` in `binc-calendar`).

An operation that brings a removed node back would make every reader keep removed nodes, and compaction could no longer really delete. **A convention does the same with what exists:** "delete" moves the node into a trash node of the document. Changes by others still fit, undo is one `Move Node`, and emptying the trash is the real removal. With a condition (3) on that, nothing of others is lost. The price: programs that don't know the convention show the trash as content.

## Not at all

| Idea | Why not |
|---|---|
| **Locks** | A lock outlives the program that took it. Presence shows who is there, and a condition (3) makes a claim safe. |
| **Who may do what** | The server enforces rights, and it stores operations that it doesn't know without acting on them. Rights to read a part are impossible while a document is sent whole. They belong to [logging in](login.md), for each path. |
| **Expiry** | What a document contains would depend on the clock, and two readers would disagree. A time in an attribute, and a program that removes, do it. |
| **Really deleting one thing** | That is compaction, and a request to the server for it is a message. |
| **Constraints, a schema** | An older program doesn't know them. Then either it writes files that are invalid, or they are only advice, which a convention is already ([SP7](spec-proposals/sp7-document-type.md)). |
| **Formulas and stored results** | Every program calculates for itself ([text-and-tables.md](text-and-tables.md#calculating)). The hard part is the list of functions, which is a convention. |
| **Rows and columns** | Nodes, with cells that refer to their column. Nothing collides, and no operation would make it better. |
| **Sets and lists as values** | A node for each entry has an id, a place and attributes, and merges well. If a list of plain references is ever needed, it is an element type of arrays, and no operation. Strings in arrays are the same. |
| **One change for many nodes** | 5,000 operations of 8 bytes are 40 kB and a fraction of a millisecond. |
| **A block of packed small operations** | A reader from before skips the block with all edits in it, which is why [SP1](spec-proposals/sp1-transactions.md#alternative-considered) has a header. Connections and disks can pack. |
| **Suggestions** | Marks (1) and a convention |
| **Encrypted parts** | The server checks and shifts what it stores, and can't do that with bytes it can't read. An application can put its own encrypted bytes into `Set Binary`. The history still keeps every old value. |
| **A node in two places** | References ([SP17](spec-proposals/sp17-references.md)) do it, and the tree stays a tree. |
| **Joining two nodes,** such as the same person twice | An attribute on the one that goes, which refers to the one that stays. References from other documents can follow it. |
| **Adding a node only if there is none,** such as the one header | The [rule](child-lists.md#rules-that-conventions-could-take) that the last one counts. Nothing is lost. |
| **Sorting by an attribute, on the server** | All five libraries would have to compare texts in the same way for ever. |
| **Cutting a node in two** | `Move Text` does it. |
| **A state that readers can start from, inside of the file** | A reader has to go through all sizes to find it, and a million operations are read in 67 ms. Sending the state instead of the history is for the protocol. |

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Do marks on ranges become a proposal for v1.2, next to SP19? | **Yes.** Comments on words and suggestions are what an office suite is asked for first, and SP19 can still change to fit them. |
| 2 | Is a mark an operation of its own that older programs may ignore, or a mode of `Format Text`? | **Its own, from 160 to 191.** Then it can also come after v1.2 without a price. |
| 3 | Does a mark lead to a node, or also to a comment directly? | **A node.** A comment on that node is a comment on the range, and SP14 doesn't change. |
| 4 | Exact numbers: a type of value, or digits for a float that older programs ignore? | **A type, in v1.2.** It is exact without a rule for every program. The other way is how units were decided, so it is a real choice. |
| 5 | Should conditions on a change be written as a proposal for version 3 of the protocol? | **Yes,** and tried in the simulation with a claim and a removal. |
| 6 | A trash by convention, instead of an operation that brings nodes back? | **Yes.** It also answers what the calendar found about `trashed`. |
| 7 | Should new operations follow the rule that nothing happens, instead of being invalid, when others could have caused it? | **Yes,** as a sentence in SP6. |
| 8 | Should the rule be written now that every new id is written out in the operation that creates it? | **Yes.** It closes the open point in the protocol, and `Copy Node` can be designed later. |
| 9 | Do `Add To Number` and `Copy Node` wait for a program that needs them? | **Yes.** Both cost older programs the editing, and no program has worked around them yet. |
| 10 | Should the draft for references to large media allow a document as the target? | **Yes,** so that compaction can keep the old history with it. |

## What this is based on

The proposals, the two contemplations about texts, tables and child lists, the findings of the calendar, and `operation.rs` in this repository. **Nothing was built or measured for this page.** The sizes and times are from those pages. How other systems do it, such as counters in Automerge, marks in Peritext, and suggestions in Google Docs, is from memory and was not looked up.
