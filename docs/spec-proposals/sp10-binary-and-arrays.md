# SP10: Binary data and arrays

Status: **draft**, 2026-12-22, for the spec owner to decide. Part of the [draft of v2](binc-v2.md). Format change: four new operations.
Nothing is implemented.

## Problem

An attribute can be a text, a number or a UUID. There is no good way to store a picture, a recording or a matrix. There are two
different needs:

- **Something whole,** such as the picture of a person. It has a file format of its own, and is replaced, not edited.
- **Something that is worked on,** such as the pixels in an image editor. Small changes must be small in the file, and it must be
  possible to undo them.

## Proposal

Two new kinds of attribute values. As with all others, an attribute has one value, and setting another replaces it. Ids are from
80, which nothing has used so far.

### Set Binary (80)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | string | media type, such as `image/png`. Empty if unknown. |
| 1+ | bytes (varint length + data) | the data |

The format doesn't look into the data, and doesn't compress it: PNG, JPEG and most others are compressed already.

### Set Array (81)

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

### Update Array (82)

Replaces the elements in a range.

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

### Resize Array (83)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | number of dimensions, the same as before |
| 1+ each | varint | new size of each dimension |

Elements that are in both sizes keep their index. The others are removed, or are zero. To add something at the start, resize and
then update, or set the array again.

### What is invalid

In addition to SP6:

- a node that doesn't exist, or for 82 and 83, an attribute that is not an array
- an unknown element type or compression, no dimensions or more than 8, or another number of dimensions than the array has
- a range that ends outside the array
- elements that don't have exactly the expected size, after decompression
- **an array with more than 2<sup>30</sup> bytes of elements,** without compression. All implementations have to agree on what is
  valid, so there has to be one limit. This one fits into an array in Java. Larger data can be split over several nodes.

A few bytes can describe an array of 1 GiB. A reader should not reserve memory for zeros before they are needed, and
should stop decompressing as soon as there is more than expected.

## Undo

| Operation | Reversed by |
|---|---|
| Set Binary, Set Array | setting the old value, or `Remove Attribute` |
| Update Array | `Update Array` for the same range, with the old elements |
| Resize Array | `Resize Array`, and one `Update Array` for each dimension that had become smaller |

In a file, undo goes back in the journal, as for all operations. In a shared document it adds the operations above. As usual, it
leaves out what others have changed since: here, an update is undone only if the range still has the elements that it wrote.

A brush stroke is one transaction with an update for each rectangle that it touched.

## Editing together

- Where two updates overlap, the later one wins, for each element. Everything outside of the overlap is kept.
- If the array was replaced by another type, or made smaller, an update that no longer fits is rejected, and the user is told, like for
  any other conflict.
- **Adding at the end is not safe.** If two people both resize from 10 to 11 and write element 10, one value is lost. Use nodes for
  that.
- The live sync protocol doesn't change. An operation has to fit into a message, so a large array is set to zero first and
  then filled with updates. `Set Binary` can't be split. That is fine for a picture, and a reason to use an array of uint 8 for
  something huge.

## Lists

**No new operation is suggested.** What people call a list is one of these:

- **Many numbers:** an array with one dimension.
- **Things that people add, move and edit,** maybe together: child nodes. They are a list already, with ids, moving, places in the
  live sync protocol, and undo. A list inside an attribute would need all of that again.

What is left are short lists of text, such as other names of a person. They can be nodes as well.

## Alternatives considered

- **An operation for each element type,** as the ids 96–111 were meant in binc-rs. That is a dozen operations instead of one, and
  three times that with update and resize.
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
| `af 11 01 02 09 696d6167652f706e67 04 89504e47` | set attribute 2 of node 1 to 4 bytes of `image/png` |
| `ae 0e 01 02 43 02 02 03 00 06 01 02 03 04 05 06` | set it to 2 rows of 3 uint 8: 1 2 3, 4 5 6 |
| `ad 0e 01 02 43 02 00 01 02 02 00 04 07 08 09 0a` | update rows 0–1, columns 1–2: now 1 7 8, 4 9 10 |
| `ac 05 01 02 02 03 02` | resize to 3 rows of 2: now 1 7, 4 9, 0 0 |
| `ae 0b 01 02 43 03 d06c d3b4 04 00 00` | a transparent image with 1080 × 1920 pixels in RGBA |

## Evidence

A throwaway prototype in Python made the examples, and undid 18,000 random updates and resizes in 1 to 4 dimensions with the
operations above; every array was the same again. A soft brush of 64 × 64 pixels in RGBA takes 2.4 KB instead of 16 KB with
zlib. Speed and memory with large images were not measured.

## To be decided

1. **The two kinds of values,** binary and array, with these four operations. Suggested: yes.
2. **Lists are nodes or arrays,** without operations of their own. Suggested: yes.
3. **zlib** as the only compression to start with. Suggested: yes.
4. **At most 1 GiB** for each array. Suggested: yes.
5. **Ids 80–83.** Suggested: yes. They are ordinary edits, so SP8 can stay on hold.
