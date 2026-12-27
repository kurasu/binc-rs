# Specification binc v1.1 (draft)

Status: **draft, not published.** Written on 2026-12-27 from the [specification of v1](https://github.com/kurasu/binc/blob/main/SPECIFICATION.md) and the [proposals](spec-proposals/README.md) that the spec owner has accepted for [v1.1](spec-proposals/binc-v1.1.md).
Where this text and a proposal differ, one of them has a mistake. What the proposals leave open, and what this text adds to them, is in [a list of its own](spec-proposals/specification-questions.md).

## Contents

1. [Overview](#1-overview)
2. [Data types](#2-data-types)
3. [The file](#3-the-file)
4. [The document](#4-the-document)
5. [Operations that change nodes](#5-operations-that-change-nodes)
6. [Operations that define names, tags and sources](#6-operations-that-define-names-tags-and-sources)
7. [Values of attributes](#7-values-of-attributes)
8. [Arrays](#8-arrays)
9. [Transactions, checkpoints and snapshots](#9-transactions-checkpoints-and-snapshots)
10. [Comments](#10-comments)
11. [Reading](#11-reading)
12. [Writing](#12-writing)
13. [Attributes with a meaning](#13-attributes-with-a-meaning)
14. [All operations](#14-all-operations)
15. [The example](#15-the-example)
16. [What is new since v1](#16-what-is-new-since-v1)

## 1. Overview

A binc file is a list of **operations.** Done one after the other, beginning with an empty document, they build a tree of **nodes.** A program changes a document by adding operations to the end of the file. So a file has the whole history of
its document, and every earlier state can be built again.

In this text:

- **Must** and **must not** are rules that every program has to follow. **Should** is a recommendation.
- A **reader** builds the document from a file, and a **writer** makes files or adds to them. Most programs are both.
- An operation is **valid** or **invalid.** Writers must not write invalid operations. What a reader does with one is in [chapter 11](#11-reading).
- Bytes in examples are hexadecimal.

**All examples of chapters 5 to 10, in their order, are one file.** Its result is in [chapter 15](#15-the-example), so an implementation can use them as a first test. There are many more test files in the
[conformance suite](../conformance/README.md).

## 2. Data types

All numbers with more than one byte are **big-endian:** the first byte is the most significant one.

### Varint

An unsigned number that takes fewer bytes if it is small. The first byte, b₀, tells how many follow:

| b₀ | Bytes | Value | Values that it is for |
|---|---|---|---|
| 0–204 | 1 | b₀ | 0 to 204 |
| 205–236 | 2 | (b₀ − 205) · 256 + b₁ + 204 | 205 to 8395 |
| 237–252 | 3 | (b₀ − 237) · 65536 + b₁ · 256 + b₂ + 8396 | 8396 to 1056971 |
| 253 | 4 | b₁ to b₃ as a number with 24 bits | 1056972 to 2<sup>24</sup> − 1 |
| 254 | 5 | b₁ to b₄ as a number with 32 bits | 2<sup>24</sup> to 2<sup>32</sup> − 1 |
| 255 | 9 | b₁ to b₈ as a number with 64 bits | 2<sup>32</sup> to 2<sup>64</sup> − 1 |

A writer must use the shortest form, as in the last column. A reader must accept every form.

| Value | Bytes |
|---|---|
| 0 | `00` |
| 204 | `cc` |
| 205 | `cd 01` |
| 8395 | `ec ff` |
| 8396 | `ed 00 00` |
| 1056971 | `fc ff ff` |
| 1056972 | `fd 10 20 cc` |
| 16777216 | `fe 01 00 00 00` |
| 4294967296 | `ff 00 00 00 01 00 00 00 00` |

An **inverted varint** is one in which all bits of every byte are flipped (XOR `ff`). Only the ids of operations are written like that. It makes it easier to see where an operation starts.

### Bytes and strings

**Bytes** are a varint with their number, and then the bytes themselves.

A **string** is bytes that have to be valid UTF-8. The length counts bytes and not characters. There is no zero at the end. Every character is allowed. Two strings are the same if their bytes are.

### Ids

Nodes, types, attributes, tags, sources and comments have ids. An **id** is a varint below 2<sup>31</sup>. A larger one makes the operation invalid. The six kinds are counted on their own, so node 1 and type 1 have nothing to do with each
other.

| Kind | Id 0 | The first one that a writer uses |
|---|---|---|
| Node | the root | 1 |
| Type | undefined, "no type" | 1 |
| Attribute | an ordinary id | 0 |
| Tag | an ordinary id | 0 |
| Source | this document. Not a source. | 1 |
| Comment | no comment | 1 |

Ids from 2<sup>31</sup> on are left for protocols, in which a client needs ids for new things before a server has given them one. They are never in a file.

### Moments

A **moment** in a transaction, a snapshot or a comment is a varint with the milliseconds since 1970-01-01 00:00 UTC, without leap seconds. 0 means that it is unknown.

## 3. The file

### Header

| Bytes | Payload |
|---|---|
| 4 | `62 69 6e 63`, which is "binc" in ASCII |
| 4 | version, a number with 32 bits: 1 |

**The version is 1, also for files with operations of v1.1.** It says how a file is built, and not which operations are in it. It only changes when an older program could no longer tell where one operation ends and the next one starts.

A reader must refuse a file with another version. If it is higher, the reader should say that a newer program is needed. A file that doesn't start with "binc", or that is shorter than the header, is not a binc file.

### Operations

After the header, there are any number of operations, each in this frame:

| Bytes | Type | Payload |
|---|---|---|
| 1+ | inverted varint | id of the operation |
| 1+ | varint | size of the data in bytes |
| size | | the data |

**The size decides where the next operation starts,** whatever is in the data. So a reader can skip an operation that it doesn't know.

- **The data is longer than the fields that a reader knows:** the rest are fields of a later version. The reader ignores them. A program that copies the operation keeps them.
- **The data is shorter,** or a length inside of it goes beyond its end: the operation is invalid.

A later version may add fields to the end of an operation only if a reader that ignores them still builds the same document. Anything else is a new operation with a new id.

### Revisions

**Revision n** is the document after the first n operations of the file. Every operation counts, also those that change nothing. Revision 0 is the empty document.

### Transactions

Operations that belong together are a **transaction.** It starts with the operation [`Transaction`](#transaction-160), which says how many operations follow that belong to it. An operation that is in no transaction is one of its own.

**A transaction is all or nothing.** If one of its operations is invalid or missing, none of them counts.

### An incomplete end

A program can stop in the middle of writing. If the file ends in the middle of an operation, or before all operations of a transaction, then this last operation or transaction was not completely written. A reader leaves out all of it. That is not
an error, and the document is the one before it. A writer must remove what is incomplete before it adds something.

An invalid operation in an incomplete transaction is still reported as an invalid one.

## 4. The document

### Nodes

A document is a tree of nodes. The **root** has the id 0. It is always there, and can't be added, moved or removed. Every other node has a parent.

A node has:

| | |
|---|---|
| Id | It never changes, also when the node is moved |
| Children | In an order, which has a meaning. An **index** counts them from 0. |
| Type | The id of a type, or 0 for none. What a type means is up to applications. |
| Name | A string. An empty one is the same as none. |
| Attributes | At most one value for each attribute id. Their order has no meaning. |
| Tags | A set of tag ids. A node has a tag or it doesn't. |

The empty document only has the root, without a type, a name, attributes, tags and children.

### Names of types, attributes and tags

Nodes only have the ids of types, attributes and tags. The document has a list for each of the three with the names of the ids. An id can be used without a name, and it can be used before its name is defined.

**Two ids in the same list can't have the same name,** not even an empty one. So a writer that wants to use an attribute by its name first looks for an id that has it.

### Sources

A **source** is another document whose nodes this one refers to, such as an address book. The document has a list of them. It never needs them to be valid: a reader can build a document without opening any other.

### Comments

Comments are in a list **next to the nodes,** and refer to them by id. They change nothing about the nodes, and nothing is ever taken out of the list. See [chapter 10](#10-comments).

## 5. Operations that change nodes

For all operations, a node that is mentioned has to exist, or the operation is invalid. A node that was removed doesn't exist any more. Exceptions are noted.

### Add Node (1)

Adds a node.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | the new node |
| 1+ | id | its type, or 0 |
| 1+ | id | the parent |
| 1+ | varint | index among the children of the parent |

The new node is inserted at the index. The children that had this index or a higher one move one place back.

Invalid if the id is 0 or in use, or if the index is larger than the number of children.

The id of a node that was removed can be added again. Writers do that only to undo the removal, see [chapter 12](#ids-for-new-things).

```text
fe 04 01 01 00 00  # add node 1 with type 1 to the root, at 0
fe 04 02 00 01 00  # add node 2 to node 1, at 0
fe 04 03 02 01 00  # add node 3 with type 2 to node 1, at 0, in front of node 2
fe 04 04 00 01 02  # add node 4 to node 1, at 2
```

### Remove Node (2)

Removes a node, with everything below it, and with the name, attributes and tags of all these nodes. The children behind it move one place forward.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |

Invalid for the root.

```text
fd 01 04  # remove node 4
```

### Move Node (3)

Moves a node, with everything below it, to a parent, which can be the same as before.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | the new parent |
| 1+ | varint | index among the children of the new parent |

**The node is first removed from its old parent, and then inserted at the index.** So if the parent stays the same, the index counts the children without the node itself, and is always the final place of the node. Moving A to index 2 in
A B C D gives B C A D.

Invalid for the root, if the new parent is the node itself or below it, or if the index is larger than the number of children, counted without the node.

```text
fc 03 03 01 01  # move node 3 to node 1, at 1, which is behind node 2
```

### Set Type (4)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | type, or 0 for none |

The type doesn't need a name.

```text
fb 02 02 02  # node 2 has type 2
```

### Set Name (6)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | string | name, or empty for none |

Several nodes can have the same name.

```text
f9 0a 01 08 53 68 6f 70 70 69 6e 67  # node 1 is called "Shopping"
f9 06 02 04 4d 69 6c 6b  # node 2 is called "Milk"
f9 07 03 05 42 72 65 61 64  # node 3 is called "Bread"
```

### Remove Attribute (10)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | attribute |

The node has no value for this attribute any more, whatever type it had. If there was none, nothing changes, and the operation is valid.

Example: see [below](#setting-a-value), after the first values.

### Set Tag (24) and Remove Tag (25)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | tag |

Setting a tag that the node has, or removing one that it doesn't have, is valid and changes nothing.

Example: see [Define Tag Name](#define-type-name-5-define-attribute-name-7-define-tag-name-20).

## 6. Operations that define names, tags and sources

### Define Type Name (5), Define Attribute Name (7), Define Tag Name (20)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | type, attribute or tag |
| 1+ | string | name |

Defining a name again for the same id renames it, for all nodes at once.

Invalid if another id of the same kind has this name, and for type 0.

```text
fa 06 01 04 6c 69 73 74  # type 1 is called "list"
fa 06 02 04 69 74 65 6d  # type 2 is called "item"
f8 06 00 04 64 6f 6e 65  # attribute 0 is called "done"
f8 06 01 04 6e 6f 74 65  # attribute 1 is called "note"
f8 08 02 06 61 6d 6f 75 6e 74  # attribute 2 is called "amount"
f8 09 03 07 70 69 63 74 75 72 65  # attribute 3 is called "picture"
f8 05 04 03 64 75 65  # attribute 4 is called "due"
f8 08 05 06 72 65 63 69 70 65  # attribute 5 is called "recipe"
eb 08 00 06 75 72 67 65 6e 74  # tag 0 is called "urgent"
e7 02 02 00  # node 2 has tag 0
e7 02 03 00  # node 3 has tag 0
e6 02 02 00  # node 2 does not have tag 0 any more
```

The last three of these are `Set Tag` and `Remove Tag`.

### Set Source (33)

Adds a source, or changes the name and the address of one.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | source |
| 16 | bytes | the [`binc.id`](#bincid) of the other document |
| 1+ | string | name for people, or empty |
| 1+ | string | address, or empty |

- The 16 bytes have no length in front of them.
- A source can't be removed, since references can use it. One without an address isn't opened.
- The address is a URL, such as `binc://example.com/recipes.binc`, or relative to the address of this document, such as `recipes.binc` or `../food/recipes.binc`. A relative one doesn't start with `/`. Characters that have a meaning in a URL are
  percent-encoded.

Invalid for the id 0, if another source has the same `binc.id`, or if this source exists with another `binc.id`.

```text
de 26 01 81 8f 28 ae f2 80 43 15 97 86 79 a2 55 ae 4f 2e 07 52 65 63 69 70 65 73 0c 72 65 63 69 70 65 73 2e 62 69 6e 63  # source 1 is "Recipes", at "recipes.binc"
```

What a program should do with sources is in [chapter 11](#sources-1).

## 7. Values of attributes

### Setting a value

All of these operations start in the same way:

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | attribute |
| | | the value |

**An attribute has one value.** Setting another one replaces it, also one of another type. The attribute doesn't need a name.

| Id | Operation | The value |
|---|---|---|
| 8 | Set Bool | 1 byte. 0 is false, and every other byte is true. A writer writes 1 for true. |
| 9 | Set String | a string |
| 66 | Set UUID | 16 bytes |
| 67 | Set Uint 8 | 1 byte |
| 68 | Set Uint 16 | 2 bytes |
| 70 | Set Uint 32 | 4 bytes |
| 71 | Set Uint 64 | 8 bytes |
| 72 | Set Int 8 | 1 byte |
| 73 | Set Int 16 | 2 bytes |
| 74 | Set Int 24 | 3 bytes |
| 75 | Set Int 32 | 4 bytes |
| 76 | Set Int 64 | 8 bytes |
| 78 | Set Float 32 | 4 bytes |
| 79 | Set Float 64 | 8 bytes |
| 80 | Set Binary | bytes, with their length |
| 81 | Set Image | see [below](#set-image-81) |
| 82 | Set Array | see [chapter 8](#8-arrays) |
| 85 | Set Time | see [below](#set-time-85) |
| 86 | Set Reference | see [below](#set-reference-86) |

Signed numbers are two's complement, and floats are IEEE 754. A program keeps the bytes of a float, also those of a NaN. There is no unsigned integer with 24 bits as a value.

**Binary** data is only bytes. What they are is up to the application, which can store a media type in another attribute.

```text
f7 03 02 00 01  # attribute 0 of node 2 is true
f6 0b 02 01 08 4f 61 74 20 6d 69 6c 6b  # attribute 1 of node 2 is "Oat milk"
f5 02 02 00  # node 2 has no attribute 0 any more
bc 03 02 02 02  # attribute 2 of node 2 is the uint 8 number 2
b4 06 03 02 ff ff ff ff  # attribute 2 of node 3 is the int 32 number -1
b0 0a 03 02 3f f8 00 00 00 00 00 00  # and now the float 64 number 1.5
af 06 01 03 03 00 ff 10  # attribute 3 of node 1 has 3 bytes
```

The third of these is `Remove Attribute`.

### Set Image (81)

A picture as a whole, in the format of an image file. A picture that is being edited is better an [array](#8-arrays).

| Bytes | Type | Value |
|---|---|---|
| 1+ | varint | format: 1 PNG, 2 JPEG, 3 GIF, 4 WebP |
| 1+ | bytes | the image, as in a file of that format |

An unknown format is valid, so others can be added. A reader doesn't check whether the bytes are an image. A program that shows images should support PNG and JPEG, and otherwise show that there is one.

```text
ae 08 01 03 01 04 89 50 4e 47  # and now a PNG image, of which these are only the first 4 bytes
```

### Set Time (85)

| Bytes | Type | Value |
|---|---|---|
| 1+ | varint | kind |
| 8 | int 64 | number |
| 1+ | string | time zone, or empty |

| Kind | Meaning | Number | Valid from | to |
|---|---|---|---|---|
| 1 | Moment | milliseconds since 1970-01-01 00:00 UTC | −62135596800000 | 253402300799999 |
| 2 | Time on the clock | milliseconds since 1970-01-01 00:00 **on that clock** | −62135596800000 | 253402300799999 |
| 3 | Day | days since 1970-01-01 | −719162 | 2932896 |
| 4 | Day in every year, such as a birthday | the same day in the year 2000, as in kind 3 | 10957 | 11322 |
| 5 | Length | milliseconds, which can be negative | | |
| 6 | Length in days | days, which can be negative | | |

- Kinds 1 to 3 are the years 1 to 9999. The calendar is the Gregorian one, also before it was introduced. Every day has 86,400,000 milliseconds, without leap seconds.
- **The time zone** is a name from the [IANA database](https://www.iana.org/time-zones), such as `Europe/Berlin`. A name that a program doesn't know is valid, and the program shows the time with it.
- Without a zone, kind 2 is the same time on every clock, such as an alarm at 7:00.
- **An unknown kind is valid,** with every number and every zone. A program keeps it and can show it as numbers.

Invalid if the number is outside of its range, or if kind 1, 3, 4, 5 or 6 has a zone.

**The moment of a time on the clock** is only needed by applications, for example for a reminder. All of them have to choose the same one when clocks change:

- A time that happens twice is the first one.
- A time that doesn't happen is counted as if the clock had not been changed yet. 02:30 in Berlin on 2027-03-28 becomes 03:30.

A length in milliseconds is the time that really passes. A length in days ends at the same time on the clock.

```text
aa 19 02 04 02 00 00 01 a3 05 e8 31 00 0d 45 75 72 6f 70 65 2f 42 65 72 6c 69 6e  # attribute 4 of node 2 is 18:00 on 2027-01-11 in Berlin
aa 0c 03 04 03 00 00 00 00 00 00 51 a1 00  # attribute 4 of node 3 is the day 2027-03-20
```

### Set Reference (86)

The value means a node, in this document or in a source.

| Bytes | Type | Value |
|---|---|---|
| 1+ | id | source, or 0 for this document |
| 1+ | id | node there. 0 is the root, which stands for the whole document. |
| 1+ | string | name, or empty |

- **The node doesn't have to exist,** also in this document: it can have been removed.
- The name is what the node was called when the reference was made. A program shows it if it can't find or read the node. For this document, it is usually empty.

Invalid if the source is neither 0 nor in the list of this document.

```text
a9 0d 02 05 01 07 08 50 6f 72 72 69 64 67 65  # attribute 5 of node 2 is node 7 of source 1, "Porridge"
a9 05 03 05 00 02 00  # attribute 5 of node 3 is node 2 of this document
```

## 8. Arrays

An array is a value with elements of the same type, in one to eight dimensions: a recording, a table of measurements, or the pixels of an image. Unlike other values, a part of it can be changed.

**Element types** have the number of the operation that sets a single value of that type:

| Number | Type | Bytes | | Number | Type | Bytes |
|---|---|---|---|---|---|---|
| 8 | bool | 1 | | 74 | int 24 | 3 |
| 67 | uint 8 | 1 | | 75 | int 32 | 4 |
| 68 | uint 16 | 2 | | 76 | int 64 | 8 |
| 70 | uint 32 | 4 | | 77 | float 16 | 2 |
| 71 | uint 64 | 8 | | 78 | float 32 | 4 |
| 72 | int 8 | 1 | | 79 | float 64 | 8 |
| 73 | int 16 | 2 | | | | |

Float 16 only exists in arrays. A bool is 0 for false, and every other byte is true. A program keeps the byte as it is. **The last dimension changes fastest:** the elements of a table are written row by row. An image with colors has the dimensions height, width and channels.

### Elements

Each of the three operations ends with its elements:

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | compression |
| 1+ | bytes | the elements |

| Compression | |
|---|---|
| 0 | None. **No bytes at all mean that all elements are zero.** Otherwise, there are exactly as many bytes as the elements need. |
| 1 | [Blocks](#compression) of Zstandard |
| 2 | The same, with differences |

### Set Array (82)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | attribute |
| 1+ | varint | element type |
| 1+ | varint | number of dimensions, 1 to 8 |
| 1+ each | varint | size of each dimension, which can be 0 |
| | | the [elements](#elements) |

```text
ad 0e 03 03 43 02 02 03 00 06 01 02 03 04 05 06  # attribute 3 of node 3 has 2 rows of 3 uint 8: 1 2 3, 4 5 6
```

### Update Array (83)

Replaces the elements in a range. The size of the array stays the same.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | attribute |
| 1+ | varint | element type, as in the array |
| 1+ | varint | number of dimensions, as in the array |
| 2+ each | varint, varint | start and size of the range, for each dimension |
| | | the new [elements](#elements) of the range |

```text
ac 0e 03 03 43 02 00 02 01 02 00 04 07 08 09 0a  # rows 0 to 1, columns 1 to 2: now 1 7 8, 4 9 10
```

### Splice Array (84)

Removes and inserts elements along one dimension, the **axis.** In a table, axis 0 inserts and removes rows, and axis 1 columns.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | node |
| 1+ | id | attribute |
| 1+ | varint | element type, as in the array |
| 1+ | varint | axis, where 0 is the first dimension |
| 1+ | varint | start |
| 1+ | varint | how many to remove |
| 1+ | varint | how many to insert at the start |
| | | the new [elements](#elements) |

The new elements are those of an array that has the size of the old one, except for the axis, where it has the number that is inserted.

```text
ab 0b 03 03 43 01 01 00 01 00 02 0b 0c  # insert column 1: now 1 11 7 8, 4 12 9 10
ab 09 03 03 43 00 00 01 00 00 00  # remove row 0: now 4 12 9 10
```

### What is invalid

- for 83 and 84: an attribute that is not an array, or another element type or number of dimensions than the array has
- an unknown element type or compression, no dimensions, or more than 8
- a range, or elements to remove, that end behind the end of the array, also if there are no elements in it. An axis that the array doesn't have.
- more or fewer elements than expected
- a dimension of 2<sup>63</sup> or more, also after a splice, and even if there are no elements because another one is 0
- 2<sup>63</sup> bytes of elements or more, counted without compression, also after a splice
- compressed data that breaks a rule in the next section

**A program may handle less than that.** Then it says that the document is too large for it, and doesn't open it. It must not treat the operation as invalid, because it would leave out the rest of the file. Every program should handle arrays with
2<sup>30</sup> bytes. A few bytes can describe a huge array of zeros, so a reader should not reserve memory for them before they are needed.

### Compression

The elements are cut into **blocks** of 2<sup>18</sup> (262,144) elements, and the last block has the rest. An array without elements has no blocks. Each block is a varint with its length, and then a frame of
[Zstandard (RFC 8878)](https://www.rfc-editor.org/rfc/rfc8878) of that length. No block needs another one, so several cores can work on them at the same time.

**Compression 1:** the frame has the elements of the block as they are.

**Compression 2:** the bytes start with a varint, the **distance,** in front of the first block. A writer changes the elements of each block like this, and a reader does the opposite:

1. Each element is replaced by its difference to the one that is `distance` elements before it in the block. Both are taken as unsigned big-endian integers with the size of the element, also floats, and the result wraps around. The first
   `distance` elements of the block stay as they are.
2. The bytes are sorted: first the first byte of every element, then the second byte of every element, and so on.
3. The result is what the frame has.

For the int 16 elements 256, 258 and 255, with the distance 1:

| | Elements | Bytes |
|---|---|---|
| Before | 256, 258, 255 | `01 00 01 02 00 ff` |
| Differences | 256, 2, −3 | `01 00 00 02 ff fd` |
| Sorted | | `01 00 ff 00 02 fd` |

A writer can choose any distance. The number of channels is a good one: 4 for pixels with red, green, blue and alpha, and 2 for stereo.

Invalid are:

- a block that is not exactly one complete frame, such as a damaged one, two of them, a frame to be skipped, or bytes behind the frame
- a frame with a dictionary id, also if it is 0, or with a window of more than 8 MB (2<sup>23</sup> bytes)
- a frame that doesn't have exactly the expected number of bytes, or says so, or that has a wrong checksum
- a missing block, or one more than expected
- a missing distance, also for an array without elements, or the distance 0

A reader should stop to unpack a frame as soon as there is more than expected.

## 9. Transactions, checkpoints and snapshots

These operations change nothing about the nodes. Each of them counts for [revisions](#revisions).

### Transaction (160)

It is written in front of the operations that belong to it, which follow as usual.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | number of operations that follow and belong to the transaction |
| 1+ | bytes | id of the transaction: 16 random bytes, or empty |
| 1+ | varint | [moment](#moments) |
| 1+ | string | author, or empty |
| 1+ | string | message, or empty |

- Unknown operations count like all others.
- 0 operations are allowed.
- A transaction can't contain another `Transaction`, a `Checkpoint` or a `Snapshot`. One of these inside is an invalid operation, so the whole transaction doesn't count.

Invalid if the id has another number of bytes than 0 or 16.

```text
5f 24 02 10 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 04 45 67 67 73  # 2 operations, at 2026-01-01T00:00:00Z, by "ann", with the message "Eggs"
fe 04 05 02 01 02  # add node 5 with type 2 to node 1, at 2
f9 06 05 04 45 67 67 73  # node 5 is called "Eggs"
```

### Checkpoint (161)

It has the hash of what is before it, so that damage can be found.

| Bytes | Type | Payload |
|---|---|---|
| 32 | bytes | hash |

The 32 bytes have no length in front of them.

**The hash of a document.** Each checkpoint starts a new **piece** of the file. The first piece starts with the file header. A checkpoint belongs to the piece that it starts.

> The hash at revision n is [BLAKE3](https://github.com/BLAKE3-team/BLAKE3-specs), with 32 bytes, of the bytes of the file from the start of the piece that operation n is in, to the end of operation n.

```text
| header, operations … | Checkpoint(a), operations … | Checkpoint(b), operations …
 ─────── a ───────────   ──────────── b ────────────   ──── the hash now ────
```

So the hash of a piece also covers the one of the piece before it, and only the last piece is needed to compute the hash of the whole document. The hash at revision 0 is that of the header.

- A checkpoint can be between any two transactions, also at the start of the file.
- **One that doesn't match** means that the piece before it, or the checkpoint itself, is damaged. The other pieces are not affected. It doesn't make the operation invalid: a reader reports the damage and can still show the document.
- Writers choose the distance. 1 MB is a good one. A small file needs none.

```text
5e 20 e5 e9 43 7c 62 a2 1d b9 87 38 77 0f a8 d5 d4 4d a5 a1 eb 18 71 7b 97 d0 4f d4 60 b8 ac 24 ca 4a  # the hash of everything before it, with the file header
```

### Snapshot (162)

It marks the document as it is at this place as a version that somebody may want to come back to, such as when it is saved. The message is the name of the version.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | bytes | id: 16 random bytes, or empty |
| 1+ | varint | [moment](#moments) |
| 1+ | string | author, or empty |
| 1+ | string | message, or empty |

It doesn't contain the document, which can be built again from the operations before it.

Invalid if the id has another number of bytes than 0 or 16.

```text
5d 11 00 ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 02 76 31  # "v1", by "ann"
```

## 10. Comments

A comment has:

| | |
|---|---|
| Id | from 1 |
| Node | It never changes. Comments on the document as a whole are on the root. |
| Parent | the comment that this one answers, if there is one. It never changes. Answers can have answers. |
| Moment, author, text | The text has no formats, and can have several lines |
| Edited | the moment when the text was changed last, or 0 |
| Resolved | whether it is settled, together with the answers below it |
| Removed | whether somebody has removed it |

**Nothing is taken out of the list of comments.** A comment that is marked as removed, or whose node doesn't exist, stays in it, but doesn't count and should not be shown. If the node is added again with the same id, the comment counts again.

### Add Comment (163)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | comment |
| 1+ | id | node |
| 1+ | id | parent, or 0 |
| 1+ | varint | [moment](#moments) |
| 1+ | string | author, or empty |
| 1+ | string | text |

Invalid if the id is 0 or in use, also by a comment that is removed, or if the node doesn't exist. A parent has to be in the list, with a lower id, and on the same node. It can be removed or resolved.

```text
5c 1b 01 02 00 ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 0a 57 68 69 63 68 20 6f 6e 65 3f  # comment 1 on node 2, by "ann"
5c 14 02 02 01 ff 00 00 01 9b 76 da a8 00 03 62 6f 62 03 4f 61 74  # comment 2 answers comment 1
```

### Set Comment Text (164)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | comment |
| 1+ | varint | [moment](#moments) of the change, which becomes "edited" |
| 1+ | string | text |

```text
5b 13 02 ff 00 00 01 9b 76 db 92 60 08 4f 61 74 20 6d 69 6c 6b  # the text of comment 2 is another one, one minute later
```

### Resolve Comment (165) and Remove Comment (166)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | id | comment |
| 1 | byte | 1 to resolve or remove it, 0 to open or restore it again |

Any other byte is invalid. Setting what is set already changes nothing.

```text
5a 02 01 01  # comment 1 is resolved
59 02 02 01  # comment 2 is removed
```

For 164 to 166, the comment has to be in the list. It can be removed, and its node can be gone.

## 11. Reading

A reader does the operations in the order of the file. What it does when something is wrong or unknown:

| | What it means | What the reader uses |
|---|---|---|
| [The end is incomplete](#an-incomplete-end) | The last change was not completely written. Not an error. | Everything before that operation or transaction |
| An invalid operation | The file was damaged, or written by a wrong program | Everything before the transaction with this operation |
| A [checkpoint](#checkpoint-161) that doesn't match | The file is damaged somewhere before it | Everything. Only checkpoints in the part of the file that is used are checked. |
| [An unknown operation](#unknown-operations) | The file was written by a newer program | Everything that it knows |

**A reader must not correct an invalid operation,** for example by using another index. Another reader would do something else. It reports the error, and can show the document before that transaction. It should not add anything to such a file, or
overwrite it, unless the user decides to.

### Unknown operations

| Id | What a program does |
|---|---|
| 160 to 191 | It ignores the operation. The nodes are the same with and without it. |
| all others | The operation can have changed the document. The program shows what it knows, tells the user, and **opens the document read-only.** |

In both cases it keeps the operation, with all of its bytes, when it writes the file again.

Behind an unknown operation that can have changed the document, a known one can be invalid only because of that, for example if it names a node that the unknown one has added. The reader stops there as well.

### Limits

Lengths, sizes and counts in a file can say anything. A reader should not reserve memory for them before the bytes are there. The tree can be deeper than the stack of a program.

### Sources

- A program opens a source only for reading. To change something in it, the user opens that document.
- It checks the `binc.id` of what it finds at the address. If it is another one, the source is missing.
- If a source is missing, the names in the references are shown.
- **It asks the user before it opens a source elsewhere,** which is on another server, or for a local file, outside of its folder: whoever has that document can see who opens it. A document from a server must never make a program open a local
  file.
- It doesn't open the sources of sources.

## 12. Writing

A writer adds whole transactions to the end of the file. Earlier bytes don't change, except when a program undoes something, or removes [old history](#removing-old-history).

- It must not write invalid operations, operations that this specification doesn't have, or fields that it doesn't have.
- It must not edit a document with [unknown operations](#unknown-operations) that can have changed it.
- What belongs together, such as adding a node and naming it, should be one transaction.

### Ids for new things

- A new node, type, attribute, tag, source or comment gets **the number after the highest one of its kind that was ever used in the file,** also by a node that is removed. If there is none, it gets the first one from the [table](#ids).
- So ids are not used for a second thing, and references and comments never mean another node by accident. Implementations can rely on ids without large gaps, for example to keep nodes in a list.
- The one exception is a node that is added again to undo its removal. It gets the id that it had.

### Undo

A program can undo in two ways:

- **Remove** the last transactions from the end of the file.
- **Add** operations that reverse them. That is the only way in a document that several programs share, because the others have the operations already.

A program must not remove a snapshot, an operation that it doesn't know, or anything before one of these. To undo what is before, it adds operations. Otherwise, versions that somebody wants to keep, or comments that the program doesn't know,
would be lost.

### Removing old history

A file can be written again without the history before some revision, which is called compaction. The result is an ordinary file, in which the first transactions make the document as it was at that revision, and all later operations follow
unchanged, except for checkpoints.

- **Ids stay the same.** If the highest node id that was ever used belongs to a node that is gone, the writer adds a node with this id and removes it again, so that no later node gets it. The same goes for the highest comment id.
- The comments, the names and the sources are part of the document, too. Comments that are removed, or whose node is gone, can be left out, unless the later operations need them.
- It is not possible if the document has any operation or field that the program doesn't know, also from 160 to 191, or if the file is damaged.
- Checkpoints of the old file are left out, since they don't match any more.
- The `binc.id` stays the same.

## 13. Attributes with a meaning

Information about the document as a whole is in attributes of the root. It should be set before the first node is added, so that programs find it near the start of the file.

**Names that start with `binc.` are reserved** for this specification and for conventions that belong to it. This is true for the names of attributes, types and tags. These two are defined here, and both are optional:

### binc.id

A string with a UUID, in the usual form with 36 characters, such as `818f28ae-f280-4315-9786-79a255ae4f2e`. It stays the same when a document is moved or gets another name.

- It is set when a document is created or first shared, and not changed after that.
- A copy that is going to be a document of its own gets a new one.
- A document without it can't be a source.

### binc.type

A string with a URI that says what kind of document it is, such as `https://example.com/notes`.

- The URI is only a name. Programs compare it byte by byte, and never load it. Whoever defines one uses a domain that they own, or a `urn:uuid:`.
- An application should not edit a document with a type that it doesn't know, unless the user asks for it. It may change nodes of types that it knows in every document.
- Generic tools show it, and must be able to open every document.

## 14. All operations

| Id | Operation | Since | | Id | Operation | Since |
|---|---|---|---|---|---|---|
| 1 | [Add Node](#add-node-1) | v1 | | 73 | Set Int 16 | v1.1 |
| 2 | [Remove Node](#remove-node-2) | v1 | | 74 | Set Int 24 | v1.1 |
| 3 | [Move Node](#move-node-3) | v1 | | 75 | Set Int 32 | v1.1 |
| 4 | [Set Type](#set-type-4) | v1 | | 76 | Set Int 64 | v1.1 |
| 5 | [Define Type Name](#define-type-name-5-define-attribute-name-7-define-tag-name-20) | v1 | | 78 | Set Float 32 | v1.1 |
| 6 | [Set Name](#set-name-6) | v1 | | 79 | Set Float 64 | v1.1 |
| 7 | [Define Attribute Name](#define-type-name-5-define-attribute-name-7-define-tag-name-20) | v1 | | 80 | Set Binary | v1.1 |
| 8 | [Set Bool](#setting-a-value) | v1 | | 81 | [Set Image](#set-image-81) | v1.1 |
| 9 | [Set String](#setting-a-value) | v1 | | 82 | [Set Array](#set-array-82) | v1.1 |
| 10 | [Remove Attribute](#remove-attribute-10) | v1.1 | | 83 | [Update Array](#update-array-83) | v1.1 |
| 20 | [Define Tag Name](#define-type-name-5-define-attribute-name-7-define-tag-name-20) | v1.1 | | 84 | [Splice Array](#splice-array-84) | v1.1 |
| 24 | [Set Tag](#set-tag-24-and-remove-tag-25) | v1.1 | | 85 | [Set Time](#set-time-85) | v1.1 |
| 25 | [Remove Tag](#set-tag-24-and-remove-tag-25) | v1.1 | | 86 | [Set Reference](#set-reference-86) | v1.1 |
| 33 | [Set Source](#set-source-33) | v1.1 | | 160 | [Transaction](#transaction-160) | v1.1 |
| 66 | [Set UUID](#setting-a-value) | v1.1 | | 161 | [Checkpoint](#checkpoint-161) | v1.1 |
| 67 | Set Uint 8 | v1.1 | | 162 | [Snapshot](#snapshot-162) | v1.1 |
| 68 | Set Uint 16 | v1.1 | | 163 | [Add Comment](#add-comment-163) | v1.1 |
| 70 | Set Uint 32 | v1.1 | | 164 | [Set Comment Text](#set-comment-text-164) | v1.1 |
| 71 | Set Uint 64 | v1.1 | | 165 | [Resolve Comment](#resolve-comment-165-and-remove-comment-166) | v1.1 |
| 72 | Set Int 8 | v1.1 | | 166 | [Remove Comment](#resolve-comment-165-and-remove-comment-166) | v1.1 |

All other ids are for later versions. Two of them are special: **69** was used by an early program for an integer with 24 bits, and is not used for anything else. **87 to 90** are planned for texts in v1.2.

## 15. The example

The file header `62 69 6e 63 00 00 00 01`, and then all examples of chapters 5 to 10, are one file with 574 bytes and 49 operations, of which 47 are transactions of their own or start one. This is the document, in the format of the
[conformance suite](../conformance/README.md#the-tree-format):

```text
type 1 "list"
type 2 "item"
attribute 0 "done"
attribute 1 "note"
attribute 2 "amount"
attribute 3 "picture"
attribute 4 "due"
attribute 5 "recipe"
tag 0 "urgent"
source 1 818f28ae-f280-4315-9786-79a255ae4f2e "Recipes" "recipes.binc"
node 0
 node 1 type 1 name "Shopping"
  set 3 image 1 4 89504e47
  node 2 type 2 name "Milk"
   set 1 string "Oat milk"
   set 2 u8 2
   set 4 time 2 1799690400000 "Europe/Berlin"
   set 5 reference 1 7 "Porridge"
  node 3 type 2 name "Bread"
   set 2 f64 3ff8000000000000
   set 3 array u8 1x4 4 040c090a
   set 4 time 3 20897
   set 5 reference 0 2
   tag 0
  node 5 type 2 name "Eggs"
comment 1 node 2 time 1767225600000 author "ann" text "Which one?" resolved
comment 2 node 2 parent 1 time 1767225600000 author "bob" text "Oat milk" edited 1767225660000 removed
```

Its hash is `d8cdbaf6cc7db62ac0023e8152228b7584f43a153e2a17542d17e46dfb3a4bfb`.

## 16. What is new since v1

**A v1 file is a v1.1 file,** and means the same, as far as v1 said what it means. This compares with the text at commit `82c3cae`, from 2026-06-03.

New are the operations with "v1.1" in [chapter 14](#14-all-operations), and all of this, which v1 did not say:

- The index of `Move Node` counts without the node itself.
- When an operation is invalid, and what a reader does then
- What the size of an operation means if there are more or fewer fields
- Numbers are big-endian, and which byte is true for `Set Bool`
- Two ids can't have the same name.
- Ids are below 2<sup>31</sup>, and which one is next
- What the version in the header is for, and what a program does with operations that it doesn't know

Two things are different. The table for decoding varints counted one byte too many for 253 to 255. And the ids 8192 to 8395 are not reserved any more, since that was only a placeholder.
