# SP19: Texts that several people edit

Status: **proposed** on 2026-12-25, and **not decided.** Format change: three new operations. The live sync protocol gets a rule for positions, and cursors in the presence.
There is a prototype in binc-rs, with ids that are only for trying things out.

## Problem

A string can only be replaced. If two people type in the same string at the same time, the last one wins, and the letters of the other one are gone. And a string has no formats, so an
editor would have to cut a text into many strings, which then have to be split and joined while others type in them.

## Proposal in short

- **A text is one value:** a sequence of characters, and each character has formats, such as bold or a link.
- **The end of a paragraph is a character too,** a line feed, which has the formats of the paragraph, such as "heading". So Enter adds one character, and Backspace removes one.
- **Two operations edit it:** `Splice Text` removes and inserts characters, and `Format Text` changes one format of a range.
- **The server shifts positions** past what others have changed, instead of rejecting the change. Clients do the same with what they haven't sent, with undo, and with cursors.
- **In a file, positions are final.** A reader applies one operation after the other and needs none of these rules.

Strings stay as they are. What is short and has no formats, like a name or a cell, doesn't need this.

## The format

A new type of attribute value, `text`. It has characters in UTF-8, and formats for ranges of them. A format is an attribute name with a value, as on a node: `strong` = true, `link` = an address. The names belong to
conventions, and not to this proposal. The value can have any type except binary data, image, array, text and the old integer with 24 bits.

**All positions and lengths count bytes of UTF-8.** One that is inside a character, or outside of the text, makes the operation invalid.

The prototype uses 192, 193 and 194. **Suggested ids: 87, 88 and 89,** next to the other values.

### Set Text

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

### Splice Text

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | formats of the new characters: 0 none, 1 those of the character before, 2 those of the character after |
| 1+ | varint | start |
| 1+ | varint | how many bytes to remove |
| 1+ | string | what to insert there |

- "Before" and "after" mean the text before the change, so 2 can be the first character that is removed. If there is no such character, the new ones have no formats.
- **Why formats are taken from a neighbour:** a letter in a bold word is bold, also if somebody made the word bold a moment ago and the author of the letter didn't know. And a key needs no list of formats.
- It is invalid if the attribute is not a text.

### Format Text

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | start |
| 1+ | varint | length |
| 1+ | varint | Attribute ID, which is the name of the format |
| 1+ | varint | type of the value as in `Set Text`, or 0 to remove the format |
| | | the value, unless the type is 0 |

It changes one format, and leaves all others.

### Paragraphs

A line feed ends a paragraph, and its formats are those of the paragraph. What is behind the last line feed is a paragraph without formats. This is a rule for applications, and changes no operation:

- **Enter** inserts a line feed that has the formats of the line feed at the end of the paragraph, so both parts are headings, or whatever it was.
- **Backspace** at the start of a paragraph removes the line feed in front of it.
- Nested lists are a number for how far an item is indented, as in most editors.

### Examples

For the text "We **go** home" in attribute 2 of node 1, where attribute 3 is `strong` and 4 is `heading`:

```
3f 16 01 02 0b 57 65 20 67 6f 20 68 6f 6d 65 0a 02 03 00 02 01 03 08 01
                                 Set Text: 11 bytes, and two ranges: 3 bytes without formats, and 2 bytes with one, strong = true
3e 08 01 02 01 05 00 02 65 73    Splice Text: at 5, remove nothing and insert "es", with the formats of the character before
3d 07 01 02 0c 01 04 43 01       Format Text: 1 byte at 12, which is the line feed: heading = 1, a uint 8
3d 06 01 02 03 04 03 00          Format Text: 4 bytes at 3: remove strong
```

## The live sync protocol

### Positions in texts

`Submit` already ends with the last revision that the client has received. For arrays, the server rejects outdated positions. For texts, it moves them, past every `Splice Text` of others
after that revision:

| Somebody else | What happens to the change |
|---|---|
| inserted or removed text in front of it | Its position moves by that length |
| inserted at the same position | **The later one goes in front.** So what somebody types stays together: whoever is first keeps typing behind their own letters. |
| removed a part of what it removes | It removes the rest |
| inserted text inside what it removes | **That text stays.** The change becomes two operations, one for each side. |
| removed the text around the position where it inserts | It is inserted where that text was |
| inserted text inside the range that it formats | The new text gets the format as well |
| replaced the whole text with `Set Text`, or removed the attribute | The transaction is rejected, as for arrays, since nobody knows where the position went |

- The server writes the final positions into the file, and sends them to everybody.
- **Clients do exactly the same with their queue** when they receive something, so the text on the screen doesn't change when the server confirms it.
- **Undo** shifts its positions in the same way, and only removes what was typed here. If others have inserted text in a range that was removed here, undo puts the range back in one piece, in front of theirs.
- **Offline:** there is no limit for how old a revision can be, except when the server has removed that history (SP11). Then nobody knows where the positions went, and changes to texts are given up, like those of arrays.
  **So what somebody has typed since then is lost, and they are told.** With `--keep-history 1y`, that takes a year without a connection. A client could compare the text that it knew with the new one, and find the places again.
  That would be code, and no change to the protocol.

### Cursors

`Present` and `Person` get an optional selection at the end. Older programs ignore it. Without one, the messages have the same bytes as before.

| Bytes | Type | Payload |
|---|---|---|
| 1 | bool | true |
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | where the selection was started |
| 1+ | varint | where it ends, which is the cursor |
| 1+ | varint | only in `Present`: the last revision that the client has received |

- The server shifts the selection to the current revision, **and everybody shifts all selections with every change** after that. If somebody inserts text at a cursor, their own cursor goes
  behind it, and those of others stay in front.
- So a client sends `Present` when somebody moves the cursor, **and never for typing.** Without this rule, each key would need two messages, or the cursors of others would be in the wrong places in between.
- A selection in a text that was replaced goes to its start.

```
07 04 01 03 61 6e 6e 00 01 00 03 04 09 07
                                 Present, request 4, channel 1, "ann", no selected nodes. In attribute 3 of the root
                                 from 4 to 9, at revision 7
```

## Measured

One megabyte of text with 153,760 words, every tenth of them bold (`cargo run --release -p binc --example typing`):

| | Operations | File | Memory of the nodes | Read |
|---|---|---|---|---|
| **One text** | 4 | 1.1 MB | 7.2 MB | 4 ms |
| A node for each word | 322,899 | 3.5 MB | 48.9 MB | 60 ms |
| One text, typed key by key | 1,000,011 | 11.0 MB | 1.0 MB | 0.3 s |

| In a text of that size | |
|---|---|
| A key at the end | 1.1 µs |
| A key anywhere, with up to 1000 changes that wait for the server | 2.7 µs |
| To put 1000 waiting changes on top of what was received | 1.2 ms |
| A key while something else holds a view of the document | 11 µs |

- The typed text is without headers. On a server, each transaction has an id, a time and an author, which is about 45 bytes for each key that is sent alone. That is the same for every design. Keys that wait while
  a `Submit` is on its way become one operation.
- **Speed is no reason against one large value,** because binc-rs keeps a text in pieces of 2 kB that copies share. An implementation can also use one string and a list of ranges, which is
  simpler, and slower for large texts.

**Tested:** the simulator, where eight clients edit texts with late messages, broken connections, crashes and older copies, passed 10,000 random series. It compares all texts, and that every cursor is behind the same
letter for everybody. Two programs typing at once with a real server, and without a connection, are tested as well.
**An editor** with headings, lists, links and the cursors of others was built on it, in the repository `binc-text`. In its test, four people type, format and undo everywhere at once, about 1000 times each, and end with the same text and
the same cursors. In a text of 1.6 MB, a key takes 3.6 ms there, with drawing. **Not tested:** a second implementation. The Python reader doesn't know these operations yet.

## Instead of this

**[A node for each word](../text-and-tables.md)** is what the page about texts and tables recommends, with an operation `Splice String` for the letters. It needs less in the format, and generic tools show each word. This
proposal has a different answer to the page's first two questions, for these reasons:

| | A node for each word | One text |
|---|---|---|
| Two people cut the same word in two at once | Its rest is there twice | Right |
| A word that somebody adds while another makes the sentence bold | Stays plain | Bold |
| Bold for half a word | Cuts the node | A range |
| An editor | Turns nodes into a text and back, and has to clean up empty and tiny nodes | Has a text |
| Memory of a megabyte | 49 MB | 1 to 7 MB |
| Moving a paragraph while others type in it | **Their letters go along** | It is removed and inserted, and their letters stay behind |
| A comment on a range | A node that refers to two words | Not solved, see below |
| Generic tools show | Words, one in each line | The whole text as one value |
| Needs | One operation, and the same rule for positions | Three operations, and one type of value |

Others that were considered:

- **A string for each paragraph.** Enter and Backspace then need operations that split and join nodes, and formats need positions that every reader has to move.
- **An id for each character,** as in a CRDT. It works without a server that decides the order, which binc has. It takes much more memory and history.
- **`Splice Array` on bytes.** Nothing would check that it is text, and there are no formats.
- **Rejecting outdated positions,** as for arrays. With two people in a text, that would happen all the time.
- **`Splice String` for all strings,** in addition. Possible later, if there is a use. An editor for a string can already use a text without formats.

## Limits

- **Comments on a range** (SP14) don't work yet. A format `comment` with an id would mark the range, but a character has only one value for each format, so two comments could not overlap.
- **Moving a section** is removing and inserting. What somebody else types in it at that moment stays at the old place.
- **Pictures and tables in a text** are not worked out. A character that stands for a node, with a reference as its format, looks possible.
- **Changes that were given up here, but accepted by the server after all:** nothing is lost, and all have the same text. But letters that were typed after that can be on the other side of the ones that came back.
- Older programs open such a document read-only, as for every operation that they don't know.

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Is a text one value with formats, or a node for each word? | **One value** |
| 2 | Is the end of a paragraph a character with the formats of the paragraph? | **Yes** |
| 3 | Do positions count bytes of UTF-8? | **Yes.** It is what files have, and needs no table to find a position. Java and JavaScript have to convert, as they would for characters. |
| 4 | Does the server shift positions in texts, and reject only when the text was replaced? | **Yes** |
| 5 | If two people insert at the same place, does the later one go in front? | **Yes** |
| 6 | Do new characters take their formats from a neighbour? | **Yes** |
| 7 | Cursors in `Present`, which the server and all clients shift? | **Yes** |
| 8 | The ids 87, 88 and 89? | **Yes** |
| 9 | Comments on ranges, and pictures and tables in a text? | **Later,** with an editor that needs them |
