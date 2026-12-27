# SP19: Texts that several people edit

Status: **draft for v1.2.** Part of the [draft of v1.2](binc-v1.2.md), and not of v1.1: the spec owner moved it there on 2026-12-27, because it takes longer to decide, and v1.1 should not wait for it. The [answers](#decided) are where it stands,
and all of them can still change. The current form, with paragraphs as nodes and with edits of ranges for strings, is from 2026-12-26. Format change: four new operations.
Implemented in binc-rs, and the format also in the Python reader.

**What it adds to the [live sync protocol](live-sync-protocol.md) is for version 3 of that:** the rules for positions and places, and cursors in the presence. binc-rs has these already, but still announces version 2, and treats all of this as part of the v1.1 draft.

Some details were chosen while it was built, after that decision. The spec owner confirmed them on 2026-12-27. They are marked with **†**.

## Problem

A string can only be replaced. If two people type in the same string at the same time, the last one wins, and the letters of the other one are gone. A string also has no formats. And if paragraphs are nodes, Enter and Backspace cut and
join strings, which loses what others type there at that moment.

## Summary

- **Each paragraph is a node** with a text of its own, so comments, references and tools work for each of them. Sections can be nodes that contain some of them.
- **A text** is a new type of value: characters, of which each has formats, such as bold or a link.
- **Three operations edit it:** `Splice Text` removes and inserts characters, `Format Text` changes one format of a range, and `Move Text` moves a range to another node. With that, an editor splits and joins paragraphs.
- **The server shifts positions** past what others have changed, instead of rejecting the change. What others type in a range that is moved goes along. Clients do the same with what they haven't sent, with undo, and with cursors.
- **In a file, positions are final.** A reader applies one operation after the other, and needs none of these rules.
- **Strings and names** can be spliced and moved in the same way. They have no formats.

## The format

A format is an attribute name with a value, as on a node: `strong` = true, `link` = an address. The value can have any type except binary data, image, array, text and the old integer with 24 bits. Which formats, and which types of
paragraphs there are, belongs to a [convention](../conventions.md) that doesn't exist yet.

**All positions and lengths count bytes of UTF-8.** One that is inside a character, or outside of the text, makes the operation invalid.

Operations 88 to 90 name a text by two numbers: the node, and a **field:** 0 is the name of the node, and n + 1 is the attribute with the id n. † In the accepted version, it was only the attribute. But names are what most people
edit together.

### Set Text (87)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | string | all characters |
| 1+ | varint | number of ranges with formats |
| for each range: 1+ | varint | its length. The first one starts at 0, and each of the others at the end of the one before. |
| 1+ | varint | number of formats |
| for each format: 1+ | varint | Attribute ID, which is the name of the format |
| 1+ | varint | type of the value: the number of the operation that sets it, as in arrays |
| | | the value, as in that operation |

What is behind the last range has no formats.

A range can be empty, and a format can be in the same range twice, where the last one counts. The formats that have no effect for these reasons still have to be valid: their ids can't be too large, and the source of a reference has to
exist.

### Splice Text (88)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | field |
| 1+ | varint | formats of the new characters: 0 none, 1 those of the character before, 2 those of the character after |
| 1+ | varint | start |
| 1+ | varint | how many bytes to remove |
| 1+ | string | what to insert there |

- "Before" and "after" mean the text before the change, so 2 can be the first character that is removed. If there is no such character, the new ones have no formats.
- **Why formats are taken from a neighbour:** a letter in a bold word is bold, also if somebody made the word bold a moment ago and the author of the letter didn't know. And a key needs no list of formats.
- An attribute has to be a text or a string. A node without a name has an empty one, and a name that becomes empty is none.

### Format Text (89)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | field, which has to be a text |
| 1+ | varint | start |
| 1+ | varint | length |
| 1+ | varint | Attribute ID, which is the name of the format |
| 1+ | varint | type of the value as in `Set Text`, or 0 to remove the format |
| | | the value, unless the type is 0 |

It changes one format, and leaves all others.

### Move Text (90) †

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | field |
| 1+ | varint | start |
| 1+ | varint | length, which can be 0 |
| 1+ | varint | Node ID of the other text |
| 1+ | varint | its field |
| 1+ | varint | the position there |

- The characters keep their formats. Both have to be texts, or both strings or names.
- If the other attribute doesn't exist, it is an empty one of the same kind first. So splitting a paragraph needs no `Set Text`, which would replace what is there.
- A range can't be moved within a text. Splitting and joining never needs that.

**Enter** is `Add Node` behind the paragraph, and `Move Text` with everything behind the cursor. **Backspace** at the start of a paragraph is `Move Text` with all of it to the end of the one before, and `Remove Node`.

**Removing something that goes over several paragraphs:** first move the text of all of them into the first one, then remove the nodes, and then splice. A letter that somebody else types in one of them at that moment is in the first one
then, and not in a node that is gone.

### Examples

For node 1 with the text "We **go** home" in attribute 2, where 3 is `strong`. Node 7 is a new paragraph:

```
a8 16 01 02 0b 57 65 20 67 6f 20 68 6f 6d 65 0a 02 03 00 02 01 03 08 01
                                 Set Text: 11 bytes, and two ranges: 3 bytes without formats, and 2 bytes with one, strong = true
a7 08 01 03 01 05 00 02 65 73    Splice Text: at 5, remove nothing and insert "es", with the formats of the character before
a7 07 01 00 00 00 01 01 4c       Splice Text in the name: at 0, remove 1 byte and insert "L"
a6 06 01 03 03 04 03 00          Format Text: 4 bytes at 3: remove strong
a5 07 01 03 06 05 07 03 00       Move Text: 5 bytes at 6 to the start of attribute 2 of node 7
```

More are in [`conformance/vectors/texts`](../../conformance/README.md).

## The live sync protocol, version 3

Everything in this section is for version 3 of the protocol. In version 2, there are no rules for texts. The operations above are for v1.2 of the format.

### Positions

`Submit` already ends with the last revision that the client has received. For arrays, the server rejects outdated positions. For texts, strings and names, it moves them, past everything by others after that revision:

| Somebody else | What happens to the change |
|---|---|
| inserted or removed text in front of it | Its position moves by that length |
| inserted at the same position | **The later one goes in front.** So what somebody types stays together: whoever is first keeps typing behind their own letters. |
| removed a part of what it removes | It removes the rest |
| inserted text inside what it removes | **That text stays.** The change becomes two operations, one for each side. |
| removed the text around the position where it inserts | It is inserted where that text was |
| inserted text inside the range that it formats | The new text gets the format as well |
| moved the range where it is to another text | **It goes along.** If only a part was moved, the change becomes several operations. |
| replaced the text, or removed the attribute | The transaction is rejected, as for arrays, since nobody knows where the position went |

- The server writes the final positions into the file, and sends them to everybody.
- **Clients do exactly the same with their queue** when they receive something, so the text on the screen doesn't change when the server confirms it.
- **Undo** shifts its positions in the same way, and only takes back what was done here. If a paragraph was split or joined by others since, it finds the text where it is now.

### Moved ranges †

The rules for the ends of a range decide where letters go that are typed exactly there. They have to be the same in all clients and the server:

- **What is typed where a paragraph is split** stays in the first part. Only at the start of the paragraph, it goes along.
- **What is typed at the end of a range** goes along: usually, that is the end of the paragraph.
- **What is moved to a place** goes behind what somebody types there. What is moved to the end of a paragraph that was split there goes to the end of the new one.
- **Two people split the same paragraph:** the part that is between the two places is the one in the middle, whoever was first.
- **Two people move the same range:** the later one follows the text. From the start of a paragraph on, it gets what is there now instead, which others may have typed since.
- **A transaction is rejected** if a range is already in the text where it should go, or if somebody else has moved text into a node that it removes, or into a text that it replaces. Otherwise, text would disappear that its author has
  never seen.

### Places of new paragraphs †

`Submit` has a place for each new node, usually the sibling in front of it. After `Move Text` by others, that isn't enough:

- If the transaction moves text from that sibling into the new node, the node goes behind the one that has this part of the text now. So the parts are in the right order.
- Otherwise, it goes behind the one that has the end of the sibling's text now.
- A client names the paragraph that was split, also if the new one is the last. "Last" would put it behind what others have added.

### Cursors

`Present` and `Person` get an optional selection at the end. Older programs ignore it. Without one, the messages have the same bytes as before.

| Bytes | Type | Payload |
|---|---|---|
| 1 | bool | true |
| 3+ | 3 varints | where the selection was started: node, field, position |
| 3+ | 3 varints | where it ends, which is the cursor: node, field, position |
| 1+ | varint | only in `Present`: the last revision that the client has received |

- † Both ends have a node, because a selection can go over several paragraphs. In the accepted version, there was one text for both.
- The server shifts the selection to the current revision, **and everybody shifts all selections with every change** after that. If somebody inserts text at a cursor, their own cursor goes
  behind it, and those of others stay in front. If somebody splits a paragraph at their cursor, it goes along.
- So a client sends `Present` when somebody moves the cursor, **and never for typing.** Without this rule, each key would need two messages, or the cursors of others would be in the wrong places in between.
- A selection in a text that was replaced goes to its start.

```
07 04 01 03 61 6e 6e 00 01 00 04 04 00 04 09 07
                                 Present, request 4, channel 1, "ann", no selected nodes. In attribute 3 of the root
                                 from 4 to 9, at revision 7
```

## Measured

One megabyte of text with 153,760 words, every tenth of them bold (`cargo run --release -p binc --example typing`):

| | Operations | File | Memory of the nodes | Read |
|---|---|---|---|---|
| **A node for each of 1,922 paragraphs** | 3,848 | 1.1 MB | 8.2 MB | 3 ms |
| One text for everything | 4 | 1.1 MB | 7.2 MB | 4 ms |
| A node for each word | 322,899 | 3.5 MB | 48.9 MB | 46 ms |
| One text, typed key by key | 1,000,011 | 11.0 MB | 1.0 MB | 0.2 s |

| With paragraphs, and up to 1000 changes that wait for the server | |
|---|---|
| A key | 1.0 µs |
| Splitting a paragraph | 1.9 µs |
| To put 1500 waiting changes on top of what was received | 1.3 ms |

- The typed text is without headers. On a server, each transaction has an id, a time and an author, which is about 45 bytes for each key that is sent alone. Keys that wait while a `Submit` is on its way become one operation.
- **Nothing here is serial by design:** a paragraph only concerns those who edit it.

**Tested:**

- Every pair of edits in three short texts, 12,321 in all, gives the same texts in both orders.
- The simulator, where eight clients type, split, join and undo with late messages, broken connections, crashes and older copies, passed 15,000 random series. It checks that no letter disappears, that all are in the order in
  which people saw them, and that cursors stay behind the same letter.
- binc-rs and the Python reader agree on 23 files with texts, of which 19 are invalid.
- **An editor** with headings, lists, links, sections and the cursors of others uses it: the repository `binc-text`. In its test, four people type, format, split, join, move and undo everywhere at once, and end with the same
  document. In a text of 1.6 MB, a key takes 4 ms there, with drawing. About 30 of 8,700 changes were rejected in that test, with the reason that a paragraph was gone or its text replaced.

**Not tested:** the shifting rules in a second implementation.

## Instead of this

- **One text for everything,** as this was proposed first, with line feeds that carry the formats of paragraphs. It needs no `Move Text`. But nothing outside of the text could mean a paragraph, and a paragraph that is moved would
  leave behind what others type in it.
- **[A node for each word](../text-and-tables.md)**. Nothing has to be shifted except inside of words. But it takes six times the memory, a word that two people cut at once is there twice, and an editor has to turn nodes into a text and
  back.
- **Splitting and joining by copying the text.** What others type in the part that is copied stays in the old paragraph, or is lost with it.
- **`Split` and `Join` as operations of their own.** `Move Text` does both, and undo needs the general one: others can have added text on both sides of what it moves back.
- **An id for each character,** as in a CRDT. It works without a server that decides the order, which binc has. It takes much more memory and history.
- **Rejecting outdated positions,** as for arrays. With two people in a text, that would happen all the time.

## Limits

- **Work without a connection can be lost** in one case: if the server has removed the history that the client knew (SP11), nobody knows where the positions went. Changes of texts are given up then, like those of arrays, and the user
  is told. With `--keep-history 1y`, that takes a year without a connection. A client could compare the texts that it knew with the new ones, and find the places again. That would be code, and no change to the protocol.
- **Removing a paragraph without moving its text first** removes what others have just typed there. That is how `Remove Node` works for every node. The same goes for a section, so the demo editor leaves empty sections in the document.
- **Comments on a range of letters** don't work yet, only on a whole paragraph. A format can mark a range, but a character has only one value for each format, so two of them could not overlap.
- **Pictures and tables** can be nodes between paragraphs. Inside of a paragraph, they are not worked out.
- **Changes that were given up here, but accepted by the server after all:** nothing is lost, and all have the same text. But letters that were typed after that can be on the other side of the ones that came back.
- Older programs open such a document read-only, as for every operation that they don't know.

## Decided

On 2026-12-26:

| # | Question | Answer |
|---|---|---|
| 1 | One text for everything, or a node for each word? | Neither: **a node for each paragraph,** and sections. So `Move Text` was added. |
| 2 | Is the end of a paragraph a character with its formats? | Yes at first, but that is not needed with paragraphs as nodes. A line feed is only a new line in a paragraph. |
| 3 | Do positions count bytes of UTF-8? | Yes |
| 4 | Does the server shift positions in texts, and reject only when the text was replaced? | Yes |
| 5 | If two people insert at the same place, does the later one go in front? | Yes |
| 6 | Do new characters take their formats from a neighbour? | Yes |
| 7 | Cursors in `Present`, which the server and all clients shift? | Yes |
| 8 | The ids 87, 88 and 89? | Yes, and 90 for `Move Text` |
| 9 | Comments on ranges, and pictures and tables inside of a text? | Later |
| 10 | Can ordinary strings be edited by ranges too? | Yes |

**†** Details that were confirmed afterwards, on 2026-12-27: the field that can be the name of a node, the layout of `Move Text`, the rules for the ends of moved ranges and for places, and a node for each end of a selection. On the same day, the spec owner
moved all of SP19 to v1.2.
