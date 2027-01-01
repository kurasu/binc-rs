# SP23: Marks on ranges of a text

Status: **proposal** of 2027-01-01, for the spec owner. For the [draft of v1.2](binc-v1.2.md), together with [SP19](sp19-texts.md). Nothing is built. Format change: one new operation. It needs version 3 of the live sync protocol, as all edits of texts do.

A range of characters can belong to a node: to a comment, a suggestion or a bookmark. It stays on the same characters while others type, and ranges can overlap.

## Problem

Ann selects "six hours" and comments on it. Ben selects "takes six" and comments on that.

- **Comments are on whole nodes** ([SP14](sp14-comments.md)), so on a whole paragraph.
- **A format can't do it.** A character has one value for each format, so the second comment would replace the first where they overlap. A format name for each comment would work, but names are never removed from a document.
- **Two positions in an attribute** are wrong as soon as somebody types in front of them. Every reader would have to shift them, also through `Move Text`.

## Proposal

Each character has a set of **marks,** next to its formats. A mark is the id of a node.

### Mark Text (168)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | field, as in SP19. Names and strings have no marks. |
| 1+ | varint | start, in bytes of UTF-8 |
| 1+ | varint | length |
| 1+ | varint | Node ID of the mark |
| 1 | bool | true to add the mark, false to remove it |

```
57 06 01 03 03 04 09 01    in attribute 2 of node 1, 4 bytes from 3 on get the mark of node 9
```

- **The range of a mark is all characters that have it,** in all texts. So it can go over several paragraphs, or have a gap.
- **What it means is up to the node:** its type, its attributes, and the comments on it.
- **It is invalid** only if the node with the text doesn't exist.
- **Nothing happens** if the field isn't a text, if the range doesn't fit the text or ends inside a character, or if a mark is added whose node doesn't exist. A program that ignores the operation accepts such a file, so the others have to as well.
- **If the node of a mark is removed,** its marks mean nothing, and programs skip them. They mean something again when undo brings the node back.

### What the other operations do

| Operation | Marks |
|---|---|
| `Splice Text` | New characters get the marks that the characters **on both sides** have. If characters are removed at the same time, they also get the marks that both the first and the last of those had. |
| `Move Text` | They go along |
| `Format Text` | They stay |
| `Set Text`, `Remove Attribute` | They are gone |

- **Typing inside of a comment belongs to it, and typing at its ends doesn't.**
- **A word that is replaced keeps its comment,** for example by the spelling correction.
- At the start and the end of a paragraph, there is no character on one side, so new ones get none. If a comment goes over two paragraphs and somebody types at the end of the first, that is a gap. An editor can mark what it types there.

## What it is used for

These would be conventions, and aren't part of this proposal.

**A comment on words:** a node without a text of its own, with the comment of SP14 on it. Its replies, and whether it is resolved, work as they do now.

```
Trip  (document)
  #1 paragraph   The drive takes six hours.
                           [#9    ]
  #8 marks
    #9 remark    💬 Ann: Isn't it five?
```

**A suggestion** has one node for what it would remove, and one for what it would add:

```
  #1 paragraph   The drive takes six five hours.
                                 [#11][#12]
  #10 suggestion by Ben
    #11 remove
    #12 add
```

- Text that it would add is typed into the paragraph, with a mark. Text that it would remove only gets a mark.
- **Accepting it** removes the text of #11 and the node #10. **Rejecting it** removes the text of #12 and the node.
- While Ben types at the end of his own suggestion, the editor sends `Mark Text` with each key, 8 bytes more.
- **Suggesting to split or join paragraphs, or to change formats,** is not covered.

**A bookmark** is a node that a [reference](sp17-references.md) can lead to, such as from a table of contents.

## Several people at once

The server shifts the range exactly as for [`Format Text`](sp19-texts.md#positions), and clients do the same with their queue:

- Text that somebody else inserts inside the range gets the mark, whoever is first.
- If a part was moved to another paragraph, it becomes two operations.
- If somebody has replaced the whole text, the transaction is rejected, as for all edits of texts.
- Two people can put different marks on the same characters, and both stay. If one adds and one removes the same mark, the later one wins.
- **One case depends on who is first:** somebody makes a range longer while somebody else types exactly at its old end. The new letters have the mark, or are a gap. All have the same result.

**Undo** removes the mark from where the range is now, and only from characters that didn't have it before. Undoing the removal of text brings its marks back, which takes one more operation for each.

**If all marked text is removed,** the node stays, and a program shows the comment without a place. Removing the node as well would lose the comment when somebody else undoes the removal.

**Removing old history** writes the marks after the text, and leaves out those of nodes that are gone.

## In older programs

The id is one that a program may ignore ([SP8](sp8-operation-ids.md)): characters, formats and nodes are the same.

- **A program without texts** opens the document read-only anyway, because of `Set Text`. So this only matters for programs that have texts, but no marks. **If both come in v1.2, there are none.**
- Such a program would show the text of a suggestion **as if it had been accepted,** and the text that it would remove as well. It would also lose marks when its undo brings back text.
- **A server has to know it,** or it doesn't shift the range and doesn't replace the ids of new nodes. The client sees that in `Connected`, and doesn't offer comments on words then.

## What it costs

- **A small set of ids on each piece of a text,** in five libraries. Text without marks needs no memory for it. A piece is split where a mark starts or ends, as for formats.
- **Shifting** in Rust and Swift: one more case next to `Format Text`. The test that tries every pair of edits, and the simulation, have to include it.
- **Finding the range of a mark** needs a look at all texts, once, and then a list that is kept up to date.
- Nothing is serial: a mark concerns one paragraph.

## Alternatives

| | Why not |
|---|---|
| **A mode of `Format Text`,** with a set as the value | The same work, but a program without it couldn't edit at all |
| **A mark leads to a comment,** and not to a node | Shorter for comments, but suggestions and bookmarks would need something else |
| **Two special characters in the text,** for start and end | Every search, every count and every program would have to skip them, and removing one of them breaks the range |
| **Stored positions that every reader shifts** | The rules for shifting would become part of the format. Now they are only in the protocol. |
| **Suggestions as copies of the paragraph** | What others change in the original then has to be merged |

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Marks as an operation, in v1.2? | **Yes,** together with SP19, so that no program has texts without marks |
| 2 | Can programs ignore it (168)? | **Yes,** although they then show suggested text as if it had been accepted. Nothing in the document is wrong for them, and they can go on editing. |
| 3 | Do new characters only get marks that are on both sides? | **Yes.** The other way, comments would grow with what is typed behind them. |
| 4 | Does nothing happen if a range doesn't fit, instead of an invalid file? | **Yes,** as for [units](sp21-units.md#changed-while-it-was-built) |
| 5 | Should suggestions become a convention soon after? | **Later,** with the one for texts, which doesn't exist yet. Comments on words come first. |
