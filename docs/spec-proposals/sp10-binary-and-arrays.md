# SP10: Images, binary data and arrays

Status: **accepted** by the spec owner, 2026-12-22. Part of the [draft of v2](binc-v2.md). Format change: five new operations.
Implemented in binc-rs. The operations are not declared frozen (SP9) yet.

While implementing it, four rules had to be made more exact than in the version that was accepted. They are marked with **†**, for the
spec owner to confirm.

## Problem

An attribute can be a text, a number or a UUID. There is no good way to store a picture, a recording or a matrix. There are two
different needs:

- **Something whole,** such as the picture of a person. It has a file format of its own, and is replaced, not edited.
- **Something that is worked on,** such as the pixels in an image editor. Small changes must be small in the file, and it must be
  possible to undo them.

## Proposal

Three new kinds of attribute values: images, binary data and arrays. As with all others, an attribute has one value, and setting another replaces it. Ids are from
80, which nothing has used so far.

### Set Binary (80)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | bytes (varint length + data) | the data |

Bytes that only the application understands. The attribute's name says what they are. An application that needs a media type,
for example for attached files, can store it in a string next to it.

### Set Image (81)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | format: 1 PNG, 2 JPEG, 3 GIF, 4 WebP |
| 1+ | bytes (varint length + data) | the image, as in a file of that format |

**A number and not a media type,** because media types are free text: `image/jpg` and `image/jpeg`, upper case, parameters, and
types that somebody made up. With a short list in the specification, every tool knows what it can expect.

- A program that shows images should support PNG and JPEG. It shows that there is an image if it doesn't know the format.
- An unknown number is valid, so formats can be added later. Nobody has to decode the image to validate a document.
- The width and height are not repeated, because they are in the image, and could contradict it.
- SVG is not on the list: it is text, can contain scripts, and needs a much larger decoder.

An image that is being edited is an array. Which attribute that is, and what the channels mean, is up to the application.

### Set Array (82)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | element type |
| 1+ | varint | number of dimensions, 1 to 8 |
| 1+ each | varint | size of each dimension, which may be 0 |
| 1+ | varint | compression |
| 1+ | bytes (varint length + data) | the elements |

**Element types** have the number of the operation that sets a single value of that type, so there is no second list to remember:

| Number | 8 | 67 | 68 | 70 | 71 | 72 | 73 | 75 | 76 | 77 | 78 | 79 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Type | bool | uint 8 | uint 16 | uint 32 | uint 64 | int 8 | int 16 | int 32 | int 64 | float 16 | float 32 | float 64 |
| Bytes | 1 | 1 | 2 | 4 | 8 | 1 | 2 | 4 | 8 | 2 | 4 | 8 |

Float 16 (IEEE 754) only exists in arrays. Images and measurements use it.

**Order.** The last dimension changes fastest, as in C and NumPy. Elements are big-endian, like everything else. An image with
colours has three dimensions: height, width and channels. So a pixel is a row of 4 elements, and needs no type of its own.

**Compression** is 0 for none, or 1 for zlib (RFC 1950), which is in the standard library of Java and Python, and built into
browsers.

**No data,** with a length of 0 and compression 0, means that all elements are zero. A new canvas takes 13 bytes that way.

### Update Array (83)

Replaces the elements in a range, which can have any number of dimensions. The size of the array stays the same.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | element type |
| 1+ | varint | number of dimensions |
| 2+ each | varint, varint | start and size of the range, for each dimension |
| 1+ | varint | compression |
| 1+ | bytes (varint length + data) | the new elements, in the order above. No data means zero. |

The element type and the number of dimensions have to be those of the array. They are repeated so that the operation can be read
without the document, and so that numbers are never taken for another type if somebody else has replaced the array.

### Splice Array (84)

Removes and inserts elements along **one** dimension, the axis. The others stay as they are.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | element type, as in the array |
| 1+ | varint | axis, where 0 is the first dimension |
| 1+ | varint | start |
| 1+ | varint | how many to remove |
| 1+ | varint | how many to insert at the start |
| 1+ | varint | compression |
| 1+ | bytes (varint length + data) | the new elements. No data means zero. |

| Array | What it does |
|---|---|
| One dimension | Inserts, removes, replaces or appends elements, like in a text |
| A table | Inserts or removes whole rows (axis 0) or columns (axis 1) |
| An image | Adds or cuts off a border on any side |

One dimension is not a special case: it is the same operation with axis 0. What doesn't exist is to insert into only one row
of a table, because the array wouldn't be rectangular any more.

The new elements are in the usual order, as an array that has the size of the old one, except for the axis, where it has the number of
inserted elements. **Resizing** is a splice at the end of each dimension that changes, in one transaction.

### What is invalid

In addition to SP6:

- a node that doesn't exist, or for 83 and 84, an attribute that is not an array
- an unknown element type or compression, no dimensions or more than 8, or another number of dimensions than the array has
- a range, or elements to remove, that end outside the array, or an axis that it doesn't have
- elements that don't have exactly the expected size, after decompression
- **†** compressed data that is not exactly one complete zlib stream: it ends early, has a wrong checksum, or something follows it. So
  compression 1 without any data is invalid too.
- **†** a dimension larger than 2<sup>30</sup>, even if the array has no elements because another dimension is 0. Otherwise it would depend on
  the size of numbers in a language what is valid.
- **an array with more than 2<sup>30</sup> bytes of elements,** without compression, also after a splice. All implementations have to agree on what is
  valid, so there has to be one limit. This one fits into an array in Java. Larger data can be split over several nodes.

A few bytes can describe an array of 1 GiB. A reader should not reserve memory for zeros before they are needed, and
should stop decompressing as soon as there is more than expected.

## Undo

| Operation | Reversed by |
|---|---|
| Set Binary, Set Image, Set Array | setting the old value, or `Remove Attribute` |
| Update Array | `Update Array` for the same range, with the old elements |
| Splice Array | `Splice Array` at the same start, with the two numbers exchanged, and the removed elements |

In a file, undo goes back in the journal, as for all operations. In a shared document it adds the operations above. As usual, it
leaves out what others have changed since. **†** Here, an update or a splice is undone only if nobody else has spliced or replaced the
array since, it still has the same size, and the elements that the edit wrote are still there. The user's own later splices are
undone before it.

A brush stroke is one transaction with an update for each rectangle that it touched.

## Editing together

**Updates** work well, because they don't move anything. Where two overlap, the later one wins, for each element.

**Splices** have the problem of every index: if somebody inserts 3 elements at the start, position 10 is now position 13.
A change that somebody else made before they knew about it would land in the wrong place. Nodes solve this with ids and places, but
elements have no ids. So the live sync protocol needs a rule. In steps:

1. **First:** the client tells with a `Submit` which revision its changes are based on. If an array was spliced or set after that,
   the server rejects an update or splice of the same array, and the user is told. Nothing goes to the wrong place, and people
   who only paint never notice.
2. **Later,** if applications need it: shift the positions, as editors for shared text do. That is a well-known method, but has to
   be designed with care for queued changes and rejected ones.

**Files don't depend on this,** since they have the final positions. So the operations can be decided now, and the rule can be improved
later without touching the format. Step 1 adds a field to a message.

**†** The [protocol](live-sync-protocol.md#positions-in-arrays) has the exact rule. Setting the whole array makes all positions known, so what
follows it in the same `Submit` is never outdated. And a rejected transaction takes those with it that rely on its splices.

An operation has to fit into a message. A large array is set to zero first, and then filled with updates. `Set Binary` and `Set
Image` can't be split.

## Lists

`Splice Array` makes an array with one dimension a real list of numbers. For lists of other things, no operation is
suggested: things that people add, move and edit, maybe together, are child nodes. They have ids, moving, places in the live
sync protocol, and undo.

If short lists of text turn out to be needed, the element type 9, a string, could be added for arrays with one dimension. The
operations would stay the same.

## Alternatives considered

- **One operation for binary data with a media type,** as in the first version of this proposal. Every reader would have to
  deal with whatever is in the text.
- **A resize operation,** also in the first version. It could only change the end of each dimension, and undoing it took several
  operations. Splicing does more, and one splice undoes another.
- **Inserting and removing only for one dimension.** It is not simpler: the general rule needs one more number, the axis.
- **An operation for each element type,** as the ids 96–111 were meant in binc-rs. That is a dozen operations instead of one, and
  three times that with update and splice.
- **Data in separate files,** referred to by hash. A document would not be one file any more.
- **Better compression,** such as zstd. Not in most standard libraries. It can be added later with another number, but
  readers from before that can't read those arrays.
- **Tiles in the format.** A program can use tiles in memory, and updates of any range already keep the file small.

## Compatibility

Readers from before skip these operations, show the rest, and don't edit the document, as for every unknown edit. Files grow with
every update until they are [compacted](sp11-compaction.md).

## Examples

| Bytes | Operation |
|---|---|
| `af 06 01 02 03 00 ff 10` | set attribute 2 of node 1 to 3 bytes |
| `ae 08 01 02 01 04 89 50 4e 47` | set it to a PNG image, of which these are only the first 4 bytes |
| `ad 0e 01 02 43 02 02 03 00 06 01 02 03 04 05 06` | set it to 2 rows of 3 uint 8: 1 2 3, 4 5 6 |
| `ac 0e 01 02 43 02 00 02 01 02 00 04 07 08 09 0a` | update rows 0–1, columns 1–2: now 1 7 8, 4 9 10 |
| `ab 0b 01 02 43 01 01 00 01 00 02 0b 0c` | insert column 1: now 1 11 7 8, 4 12 9 10 |
| `ab 09 01 02 43 00 00 01 00 00 00` | remove row 0: now 4 12 9 10 |
| `ad 0b 01 02 43 03 d0 6c d3 b4 04 00 00` | a transparent image with 1080 × 1920 pixels in RGBA |

## Evidence

A throwaway prototype in Python made the examples, and undid 30,000 random updates and splices in 1 to 4 dimensions with the
operations above; every array was the same again. 5,000 random resizes gave the same result with splices as when they were made
directly.

In binc-rs, eight simulated clients with bad connections insert, remove and update rows of the same arrays. Each row has a number, so that an
edit in a wrong place is noticed. 10,000 runs ended with the same document everywhere, and with every row where it belongs. binc-rs and
the Python reader agree about 38 test files.

A canvas with 3840 × 2160 pixels in RGBA (33 MB), on a Mac, with `cargo run --release -p binc --example large_image`:

| | |
|---|---|
| A dab of a brush with 64 × 64 pixels | 0.08 ms |
| Open the file, after 2,000 dabs (9 MB) | 73 ms |
| Undo a stroke of 20 dabs, in a document on a server | 1.6 ms |
| Undo it in a file, where the history is replayed | 68 ms, and more with a longer history |
| Insert 100 rows or columns at the start | 1.5 to 2.1 ms |
| Set all pixels at once | 58 ms |
| Memory for all of this together | 280 MB |

## Decisions

All were accepted as suggested.

1. **Images have an operation of their own,** with a number for the format. Suggested: yes, with PNG, JPEG, GIF and WebP.
2. **Binary data is only bytes,** without a media type. Suggested: yes.
3. **Inserting and removing along one axis,** for any number of dimensions. Suggested: yes.
4. **Editing together:** reject changes with old positions at first, and shift them later if needed. Suggested: yes.
5. **zlib** as the only compression to start with, and **at most 1 GiB** for each array. Suggested: yes.
6. **Ids 80–84.** Suggested: yes. They are ordinary edits, so SP8 can stay on hold.
