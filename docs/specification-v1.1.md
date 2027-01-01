# Specification binc v1.1 (draft)

## Data Types

### Varint (Variable length values)

Lengths are stored with a custom variable-length integer encoding scheme that efficiently stores integers using fewer bytes for smaller values.
It's loosely based on the SQLite4 varint format but allow larger values in the 2 and 3-byte representation and omits the 5-7 byte representations.

Variable length values are noted to take 1+ bytes of size in the specification and referred to as the type _varint_. They are always unsigned.

For Operation IDs, the encoded varint value is inverted with XOR 0xFF for each byte to make it easier to identify when a new Operation starts in a binary stream.

### Encoding

Depending on the value (a), the varint is encoded as follows:

| a                | Bytes | b₀                   | b₁            | b₂       | b₃ | b₄ | b₅ | b₆ | b₇ | b₈ | b₉ |
|------------------|-------|----------------------|---------------|----------|----|----|----|----|----|----|----|
| < 205            | 1     | a                    |               |          |    |    |    |    |    |    |    |
| < 8396           | 2     | 205 + (a-204) >> 8   | (a-204)       |          |    |    |    |    |    |    |    |
| < 1056972        | 3     | 237 + (a-8396) >> 16 | (a-8396) >> 8 | (a-8396) |    |    |    |    |    |    |    |
| < 2<sup>24</sup> | 4     | 253                  | a₀            | a₁       | a₂ |    |    |    |    |    |    |
| < 2<sup>32</sup> | 5     | 254                  | a₀            | a₁       | a₂ | a₃ |    |    |    |    |    |
| < 2<sup>64</sup> | 9     | 255                  | a₀            | a₁       | a₂ | a₃ | a₄ | a₅ | a₆ | a₇ | a₈ |

### Decoding

Depending on the first byte (a₀), the varint is decoded as follows:

| a₀    | Value                                  |
|-------|----------------------------------------|
| < 205 | a₀                                     |
| < 237 | (a₀-205) << 8 + a₁ + 204               |
| < 253 | (a₀-237) << 16 + (a₁ << 8) + a₂ + 8396 |
| 253   | a<sub>1-3</sub>                        |
| 254   | a<sub>1-4</sub>                        |
| 255   | a<sub>1-8</sub>                        |

A writer must use the shortest form. A reader must accept every form. Examples:

| Value      | Bytes                        |
|------------|------------------------------|
| 204        | `cc`                         |
| 205        | `cd 01`                      |
| 8395       | `ec ff`                      |
| 8396       | `ed 00 00`                   |
| 1056971    | `fc ff ff`                   |
| 1056972    | `fd 10 20 cc`                |
| 16777216   | `fe 01 00 00 00`             |
| 4294967296 | `ff 00 00 00 01 00 00 00 00` |

### Numbers

All numbers with more than one byte are big-endian, also those in a varint. Signed integers are two's complement, and
floats are IEEE 754.

### Strings

Strings are stored as UTF-8 encoded bytes prefixed with the string length in bytes as a varint. 
Strings are not null-terminated.

Bytes that are not valid UTF-8 make the operation invalid. Two strings are the same if their bytes are.

### Bytes

The type _bytes_ is a varint with the number of bytes, followed by the bytes themselves.

### Timestamp

A timestamp is a varint with the milliseconds since 1970-01-01 00:00 UTC, without leap seconds. 0 means unknown.

### Node ID

A Node ID is a varint value which is unique within the container. Node IDs within the file should generally be
contiguous and start from 1, but this is not a strict requirement. However as an implementation may opt for a flat
vector storage they shouldn't be sparse. 

### Other IDs

Types, attributes, tags, sources and comments have IDs as well. Each kind is counted on its own.

| Kind      | ID 0                        | First ID |
|-----------|-----------------------------|----------|
| Node      | the root node               | 1        |
| Type      | undefined                   | 1        |
| Attribute | an ordinary ID              | 0        |
| Tag       | an ordinary ID              | 0        |
| Source    | this document, not a source | 1        |
| Comment   | no comment                  | 1        |

All IDs are below 2<sup>31</sup>. Larger ones make the operation invalid. They are left for protocols, in which a client
needs IDs for new things before a server has assigned them.

## Concepts

### Nodes

A _Node_ is a generic data structure which can store other _Nodes_ and _Attributes_. Child Nodes are index-based
and must be contiguous. Nodes can have a _type_ and a _name_.

There is a pre-existing root node with ID 0.

An empty name is the same as no name. Several nodes can have the same name.

### Type ID

A type defines the kind of a node. As it is provided in the [Add Node](#add-node) operation an implementation can instanciate concrete classes based the type. The name of a Type can be defined globally (optional) using [Define Type Name](#define-type-name). ID 0 is reserved for an undefined type.

### Attributes

_Attributes_ are stored in _Nodes_ using an ID and can be of various types. The ID is a varint which acts as a key. The name of an Attribute ID can be defined globally (optional) using [Define Attribute Name](#define-attribute-name).

An attribute has one value. Setting another one replaces it, also one of another type.

A number or an array can have a _unit_, such as kg, and digits behind the point, so that the whole number 1999 is 19.99 EUR.
They belong to the attribute and not to one value. See [Set Unit](#set-unit).

### Names

Names of types, attributes and tags are optional, and an ID can be used before its name is defined. Two IDs of the same
kind can't have the same name, not even an empty one.

### Tags

A node has a set of _Tags_, which are IDs like types. A node has a tag or it doesn't, and the order has no meaning.

### Sources

A _Source_ is another document whose nodes this one refers to, such as an address book. A document has a list of its
sources, but it is complete without them: it can be read without opening any other document.

### Comments

_Comments_ are in a list next to the nodes, and refer to them by ID. They change nothing about the nodes. Nothing is ever
taken out of the list: a comment that is marked as removed, or whose node doesn't exist, stays in it, but should not be
shown. If the node is added again with the same ID, the comment counts again.

### Transactions

Operations that belong together are a _Transaction_. It starts with the operation [Transaction](#transaction), which has
the number of operations that belong to it. Any other operation outside of a transaction is one of its own. A transaction
is all or nothing: if one of its operations is invalid or missing, none of them counts.

### Revisions

Revision _n_ is the document after the first _n_ operations of the file. All operations count, also those that change
nothing. Revision 0 is the empty document, which only has the root node.

## File format

A binc file consists of a _File Header_ followed by any number of _Operations_.

The Operation Header includes the data size, making it possible skip or store unknown Operations as bytes.

### File Header

| Bytes | Payload        |
|-------|----------------|
| 4     | format: 'binc' |
| 4     | version: 1     |

The version is 1 for all v1.x files. It only changes when an older program could no longer tell where an operation ends.
A reader must refuse a file with another version. If it is higher, the reader should say that a newer program is needed.

### Operation Header + Data

| Bytes     | Type            | Payload      |
|-----------|-----------------|--------------|
| 1+        | inverted varint | Operation ID |
| 1+        | varint          | data size    |
| data-size |                 | data         |

Note: the Operation ID uses an inverted varint representation.

The data size decides where the next operation starts, whatever is in the data:

- If the data is longer than the known fields, the rest are fields of a later version. A reader ignores them, and a
  program that copies the operation keeps them. A later version only adds fields to an operation if a reader that ignores
  them still builds the same document.
- If the data is shorter than the known fields, or a length inside of it goes beyond its end, the operation is invalid.

### Incomplete Files

If a file ends in the middle of an operation, or before all operations of a transaction, then that operation or
transaction was not completely written. This is not an error. A reader ignores all of it, and a writer must remove it
before it adds something. An invalid operation in an incomplete transaction is still reported as invalid.

## Operations

Each Operation has an ID and a data payload. Each operation represents a modification of the in-memory data structure.

Reserved IDs

| Range | Hex                 | Usage           |
|-------|---------------------|-----------------|
| 87–90 | 0x57 – 0x5A | texts in v1.2 |
| 160–191 | 0xA0 – 0xBF | operations that don't change nodes |

Operation IDs that are not in this specification are for later versions, and are not used for anything else.

### Unknown Operations

A program that finds an operation that it doesn't know keeps it, with all of its bytes, when it writes the file again.

- IDs 160–191: The nodes are the same without the operation, and the program ignores it.
- All others: The document may be different. The program shows what it knows, tells the user, and opens the document
  read-only. A known operation after it can be invalid only because of that, such as one for a node that the unknown one
  has added. The reader stops there as well, but reports that a newer program is needed, and not that the file is damaged.

### Invalid Operations

An operation is invalid if:

- its data can't be decoded
- it uses a node that doesn't exist, unless noted otherwise. Removed nodes no longer exist.
- it adds a node with an ID that is in use, or with the ID 0
- it removes or moves the root node
- it moves a node into itself or one of its descendants
- its index is larger than the number of children. For Move Node, they are counted without the node itself.
- it defines a name for type 0, or one that another ID of the same kind already has
- it breaks a rule in its own description

Everything else is valid, also if it changes nothing, such as removing an attribute that the node doesn't have.

Writers must not write invalid operations. A reader that finds one reports an error, and can show the document before the
transaction with that operation. It must not guess a correction, because other readers would guess differently. A program
should not write to such a file, unless the user decides to.

### Add Node

Operation ID = 1

Adds a new node to the container.

The new node is added as a child of the specified parent node. As child nodes are index-based, the new node is inserted
at the specified index and existing nodes with the same or higher index are shifted one step.

| Bytes | Type     | Payload                         |
|-------|----------|---------------------------------|
| 1+    | node-id  | id for new node                 |
| 1+    | Type ID  | type of new node                |
| 1+    | node-id  | parent Node ID (root node is 0) |
| 1+    | length   | insertion index in parent node  |

### Remove Node

Operation ID = 2

Removes a node and all its children from the container.

As the node is removed, the indices of all nodes with a higher index are shifted one step.

| Bytes | Type    | Payload              |
|-------|---------|----------------------|
| 1+    | node-id | id of node to remove |

The names, attributes, tags and descendants of all removed nodes are gone as well. A node can be added again with the same
ID, which is how a program can undo the removal.

### Move Node

Operation ID = 3

Moves a node to a new parent node. The node is first removed from the old parent node, and then inserted at the specified
index in the new parent node. If the parent stays the same, the index is therefore the final position of the node.

| Bytes | Type    | Payload                            |
|-------|---------|------------------------------------|
| 1+    | Node ID | id of the node to move             |
| 1+    | Node ID | id of the new parent               |
| 1+    | length  | insertion index in new parent node |

### Set Type

Operation ID = 4

Sets the type of a node. A type is a user-defined integer value which can be used define different types (classes) of
nodes.

| Bytes | Type    | Payload               |
|-------|---------|-----------------------|
| 1+    | Node ID | node                  |
| 1+    | Type ID | new type for the node |

### Define Type Name

Operation ID = 5

Defines a global user-readable name for a type. Type ID must not be 0.

| Bytes | Type    | Payload                        |
|-------|---------|--------------------------------|
| 1+    | Type ID | node type which to define name |
| 1+    | string  | name                           |

### Set Name

Operation ID = 6

Sets the name of a node.

| Bytes | Type    | Payload      |
|-------|---------|--------------|
| 1+    | Node ID | node to name |
| 1+    | string  | name         |

### Define Attribute Name

Operation ID = 7

Defines a name for an attribute id.

| Bytes | Type    | Payload                  |
|-------|---------|--------------------------|
| 1+    | Attr ID | id for attribute to name |
| 1+    | string  | name                     |

### Set Bool

Operation ID = 8

Sets a boolean attribute.

| Bytes | Type    | Payload   |
|-------|---------|-----------|
| 1+    | Node ID | node      |
| 1+    | Attr ID | attribute |
| 1     | bool    | new value |

0 is false, and any other byte is true. Writers use 1 for true.

### Set String

Operation ID = 9

Sets a string attribute.

| Bytes | Type    | Payload   |
|-------|---------|-----------|
| 1+    | Node ID | node      |
| 1+    | Attr ID | attribute |
| 1+    | string  | new value |

### Remove Attribute

Operation ID = 10

Removes an attribute from a node, whatever type its value has.

| Bytes | Type    | Payload   |
|-------|---------|-----------|
| 1+    | Node ID | node      |
| 1+    | Attr ID | attribute |

### Define Tag Name

Operation ID = 20

Defines a name for a tag.

| Bytes | Type   | Payload     |
|-------|--------|-------------|
| 1+    | Tag ID | tag to name |
| 1+    | string | name        |

### Set Tag

Operation ID = 24

Adds a tag to a node.

| Bytes | Type    | Payload |
|-------|---------|---------|
| 1+    | Node ID | node    |
| 1+    | Tag ID  | tag     |

### Remove Tag

Operation ID = 25

Removes a tag from a node.

| Bytes | Type    | Payload |
|-------|---------|---------|
| 1+    | Node ID | node    |
| 1+    | Tag ID  | tag     |

### Set Source

Operation ID = 33

Adds a source, or changes the name and the address of one.

| Bytes | Type      | Payload                                      |
|-------|-----------|----------------------------------------------|
| 1+    | Source ID | source                                       |
| 16    | UUID      | the [binc.id](#bincid) of the other document |
| 1+    | string    | name for people, or empty                    |
| 1+    | string    | address, or empty                            |

The address is a URL, such as `binc://example.com/recipes.binc`, or relative to the address of this document, such as
`recipes.binc` or `../food/recipes.binc`. A relative one doesn't start with `/`. Characters that have a meaning in a URL
are percent-encoded. A source without an address isn't opened.

Sources can't be removed, since references can use them.

Invalid for the ID 0, if another source has the same document, or if this source exists with another document.

### Set UUID and Numbers

Set an attribute to a value with a fixed size.

| Operation ID | Operation    | Size of the value |
|--------------|--------------|-------------------|
| 66           | Set UUID     | 16                |
| 67           | Set Uint 8   | 1                 |
| 68           | Set Uint 16  | 2                 |
| 69           | Set Uint 24  | 3                 |
| 70           | Set Uint 32  | 4                 |
| 71           | Set Uint 64  | 8                 |
| 72           | Set Int 8    | 1                 |
| 73           | Set Int 16   | 2                 |
| 74           | Set Int 24   | 3                 |
| 75           | Set Int 32   | 4                 |
| 76           | Set Int 64   | 8                 |
| 78           | Set Float 32 | 4                 |
| 79           | Set Float 64 | 8                 |

| Bytes | Type    | Payload   |
|-------|---------|-----------|
| 1+    | Node ID | node      |
| 1+    | Attr ID | attribute |
| size  |         | new value |

A program keeps the bytes of a float, also those of a NaN.

### Set Binary

Operation ID = 80

Sets an attribute to binary data. What it is, is up to the application.

| Bytes | Type    | Payload   |
|-------|---------|-----------|
| 1+    | Node ID | node      |
| 1+    | Attr ID | attribute |
| 1+    | bytes   | new value |

### Set Image

Operation ID = 81

Sets an attribute to an image as a whole. An image that is being edited is better an array.

| Bytes | Type    | Payload                                |
|-------|---------|----------------------------------------|
| 1+    | Node ID | node                                   |
| 1+    | Attr ID | attribute                              |
| 1+    | varint  | format: 1 PNG, 2 JPEG, 3 GIF, 4 WebP   |
| 1+    | bytes   | the image, as in a file of that format |

An unknown format is valid, and a reader doesn't check whether the bytes are an image. A program that shows images should
support PNG and JPEG, and otherwise show that there is one.

### Set Array

Operation ID = 82

Sets an attribute to an array: elements of the same type in one to eight dimensions, such as a recording, a table of
measurements, or the pixels of an image.

| Bytes   | Type    | Payload                                |
|---------|---------|----------------------------------------|
| 1+      | Node ID | node                                   |
| 1+      | Attr ID | attribute                              |
| 1+      | varint  | [element type](#array-elements)        |
| 1+      | varint  | number of dimensions, 1 to 8           |
| 1+ each | varint  | size of each dimension, which can be 0 |
| 1+      | varint  | [compression](#array-elements)         |
| 1+      | bytes   | elements                               |

### Update Array

Operation ID = 83

Replaces the elements in a range of an array. The size of the array stays the same.

| Bytes   | Type           | Payload                                         |
|---------|----------------|-------------------------------------------------|
| 1+      | Node ID        | node                                            |
| 1+      | Attr ID        | attribute                                       |
| 1+      | varint         | element type, as in the array                   |
| 1+      | varint         | number of dimensions, as in the array           |
| 2+ each | varint, varint | start and size of the range, for each dimension |
| 1+      | varint         | compression                                     |
| 1+      | bytes          | new elements of the range                       |

### Splice Array

Operation ID = 84

Removes and inserts elements along one dimension of an array, the _axis_. In a table, axis 0 removes and inserts rows, and
axis 1 columns.

| Bytes | Type    | Payload                                   |
|-------|---------|-------------------------------------------|
| 1+    | Node ID | node                                      |
| 1+    | Attr ID | attribute                                 |
| 1+    | varint  | element type, as in the array             |
| 1+    | varint  | axis, where 0 is the first dimension      |
| 1+    | varint  | start                                     |
| 1+    | varint  | number of elements to remove              |
| 1+    | varint  | number of elements to insert at the start |
| 1+    | varint  | compression                               |
| 1+    | bytes   | new elements                              |

The new elements are those of an array that has the size of the old one, except for the axis, where it has the number to
insert.

### Set Time

Operation ID = 85

Sets an attribute to a time.

| Bytes | Type    | Payload             |
|-------|---------|---------------------|
| 1+    | Node ID | node                |
| 1+    | Attr ID | attribute           |
| 1+    | varint  | kind                |
| 8     | int 64  | value               |
| 1+    | string  | time zone, or empty |

| Kind | Meaning                               | Value                                             | Valid range                        |
|------|---------------------------------------|---------------------------------------------------|------------------------------------|
| 1    | Moment                                | milliseconds since 1970-01-01 00:00 UTC           | −62135596800000 to 253402300799999 |
| 2    | Time on the clock                     | milliseconds since 1970-01-01 00:00 on that clock | −62135596800000 to 253402300799999 |
| 3    | Day                                   | days since 1970-01-01                             | −719162 to 2932896                 |
| 4    | Day in every year, such as a birthday | the same day in the year 2000, as in kind 3       | 10957 to 11322                     |
| 5    | Length                                | milliseconds, which can be negative               |                                    |
| 6    | Length in days                        | days, which can be negative                       |                                    |

Kinds 1 to 3 are the years 1 to 9999 in the Gregorian calendar, also before it was introduced. Every day has 86,400,000
milliseconds, without leap seconds.

The time zone is a name from the [IANA database](https://www.iana.org/time-zones), such as `Europe/Berlin`. A name that a
program doesn't know is valid, and shown with the time. Only kind 2 can have one. Without it, the time is the same on every
clock, such as an alarm at 7:00.

An unknown kind is valid, with any value and time zone. A program keeps it, and can show it as numbers.

Invalid if the value is outside of the range of its kind, or if one of the kinds 1, 3, 4, 5 and 6 has a time zone.

An application that needs the moment of a time on the clock takes the first one if clocks change and the time happens
twice. A time that doesn't happen is counted as if the clock had not been changed yet: 02:30 in Berlin on 2027-03-28
becomes 03:30. A length in milliseconds is the time that really passes, and one in days ends at the same time on the clock.

### Set Reference

Operation ID = 86

Sets an attribute to a reference to a node, in this document or in a source.

| Bytes | Type      | Payload                                                          |
|-------|-----------|------------------------------------------------------------------|
| 1+    | Node ID   | node                                                             |
| 1+    | Attr ID   | attribute                                                        |
| 1+    | Source ID | source, or 0 for this document                                   |
| 1+    | Node ID   | node that is meant. The root node stands for the whole document. |
| 1+    | string    | name of that node when the reference was made, or empty          |

The node that is meant doesn't have to exist, also in this document. A program shows the name if it can't find or read it.

Invalid if the source is neither 0 nor in the list of this document.

### Transaction

Operation ID = 160

Starts a transaction. The operations that belong to it follow as usual.

| Bytes | Type      | Payload                                                        |
|-------|-----------|----------------------------------------------------------------|
| 1+    | varint    | number of operations that follow and belong to the transaction |
| 1+    | bytes     | id of the transaction: 16 random bytes, or empty               |
| 1+    | timestamp | time                                                           |
| 1+    | string    | author, or empty                                               |
| 1+    | string    | message, or empty                                              |

The number can be 0, and unknown operations count as well.

Invalid if the id has another size than 0 or 16 bytes. A Transaction, Checkpoint or Snapshot inside of a transaction is
invalid as well.

### Checkpoint

Operation ID = 161

Contains the [hash](#hash) of the document before it, so that damage can be found.

| Bytes | Type | Payload |
|-------|------|---------|
| 32    |      | hash    |

If the hash doesn't match, the file is damaged between the checkpoint before it and this one. The operation is still valid:
a reader reports the damage, and can show the document. A program should not write to such a file, unless the user decides to.
Only checkpoints in the part of the file that is used are checked.

Checkpoints can be anywhere between transactions, also at the start or the end of the file. Writers choose the distance, and 1 MB is a good one.

### Snapshot

Operation ID = 162

Marks a version of the document that somebody may want to come back to, such as when it is saved. The message is the name of
the version.

| Bytes | Type      | Payload                       |
|-------|-----------|-------------------------------|
| 1+    | bytes     | id: 16 random bytes, or empty |
| 1+    | timestamp | time                          |
| 1+    | string    | author, or empty              |
| 1+    | string    | message, or empty             |

Invalid if the id has another size than 0 or 16 bytes.

### Add Comment

Operation ID = 163

Adds a comment to a node. Comments on the document as a whole are on the root node.

| Bytes | Type       | Payload                              |
|-------|------------|--------------------------------------|
| 1+    | Comment ID | id for new comment                   |
| 1+    | Node ID    | node                                 |
| 1+    | Comment ID | parent, which this one answers, or 0 |
| 1+    | timestamp  | time                                 |
| 1+    | string     | author, or empty                     |
| 1+    | string     | text                                 |

The text has no formats, and can have several lines. Answers can have answers.

Invalid if the id is 0 or was used before, also by a removed comment. The parent has to be in the list, with a lower id, and
on the same node. It can be removed or resolved.

### Set Comment Text

Operation ID = 164

Changes the text of a comment.

| Bytes | Type       | Payload                                            |
|-------|------------|----------------------------------------------------|
| 1+    | Comment ID | comment                                            |
| 1+    | timestamp  | time of the change, which is kept with the comment |
| 1+    | string     | new text                                           |

For this operation and the next two, the comment has to be in the list. It can be removed, and its node may not exist.

### Resolve Comment

Operation ID = 165

Marks a comment as settled, together with the answers below it.

| Bytes | Type       | Payload                             |
|-------|------------|-------------------------------------|
| 1+    | Comment ID | comment                             |
| 1     |            | 1 to resolve it, 0 to open it again |

Any other byte than 0 or 1 is invalid.

### Remove Comment

Operation ID = 166

Marks a comment as removed. Its answers are not.

| Bytes | Type       | Payload                               |
|-------|------------|---------------------------------------|
| 1+    | Comment ID | comment                               |
| 1     |            | 1 to remove it, 0 to restore it again |

Any other byte than 0 or 1 is invalid.

### Set Unit

Operation ID = 167

Sets what the number or the array in an attribute is measured in, and how many of its digits are behind the point.

| Bytes | Type    | Payload                                                    |
|-------|---------|------------------------------------------------------------|
| 1+    | Node ID | node                                                       |
| 1+    | Attr ID | attribute                                                  |
| 1+    | string  | unit, or empty for none                                    |
| 1     | uint8   | number of digits behind the point. If it is missing, 0.    |

- The unit is a code of [UCUM](https://ucum.org/ucum), such as `kg`, `m/s` or `Cel`, or of ISO 4217 for money, such as `EUR`.
  Any text is valid. A program shows a unit that it doesn't know as it is.
- The digits count for whole numbers, and for arrays of them, also without a unit. With 2 digits, 1999 is 19.99. For other
  values they mean nothing. Every number of digits is valid. A program that shows the number has to show the point as well.
- Both stay when the attribute gets another value. They mean nothing if it is neither a number nor an array. An empty unit and 0
  digits, or Remove Attribute, remove them.
- If the node doesn't have the attribute, nothing happens.
- A writer that sets a number that has a unit or digits writes this operation after it, in the same transaction, also if they
  stay the same. Otherwise, the number of one person can get the unit of another one who changes it at the same time.

## Arrays

### Array Elements

The element type is the ID of the operation that sets a single value of that type:

| Number | Type     | Bytes |
|--------|----------|-------|
| 8      | bool     | 1     |
| 67     | uint 8   | 1     |
| 68     | uint 16  | 2     |
| 69     | uint 24  | 3     |
| 70     | uint 32  | 4     |
| 71     | uint 64  | 8     |
| 72     | int 8    | 1     |
| 73     | int 16   | 2     |
| 74     | int 24   | 3     |
| 75     | int 32   | 4     |
| 76     | int 64   | 8     |
| 77     | float 16 | 2     |
| 78     | float 32 | 4     |
| 79     | float 64 | 8     |

Float 16 only exists in arrays. A bool is 0 for false, and any other byte is true. A program keeps the byte as it is.

The last dimension changes fastest: the elements of a table are stored row by row. An image with colors has the dimensions
height, width and channels.

| Compression | Elements                                                      |
|-------------|---------------------------------------------------------------|
| 0           | As they are. No bytes at all mean that all elements are zero. |
| 1           | In [blocks](#array-compression) of Zstandard                  |
| 2           | In blocks of Zstandard, with differences                      |

### Invalid Arrays

These are invalid, in all three operations:

- for Update Array and Splice Array: an attribute that is not an array, or another element type or number of dimensions than
  the array has
- an unknown element type or compression, no dimensions, or more than 8
- a range, or elements to remove, that end after the end of the array, also if there are no elements in it
- an axis that the array doesn't have
- more or fewer elements than expected
- a dimension of 2<sup>63</sup> or more, also after a splice, and even if there are no elements because another one is 0
- 2<sup>63</sup> bytes of elements or more, counted without compression, also after a splice

A program may handle less than that, but should handle arrays with 2<sup>30</sup> bytes. If one is too large for it, it says
so, and doesn't open the document. It must not treat the operation as invalid, because it would leave out the rest of the
file. A few bytes can describe a huge array of zeros, so a reader should not reserve memory for them before they are needed.

### Array Compression

The elements are cut into blocks of 2<sup>18</sup> (262,144) elements, and the last block has the rest. An array without
elements has no blocks. Each block is of the type _bytes_, and contains one frame of
[Zstandard (RFC 8878)](https://www.rfc-editor.org/rfc/rfc8878). No block needs another one, so several cores can work on
them at the same time.

With compression 1, the frame contains the elements as they are.

With compression 2, there is a varint before the first block, the _distance_. A writer changes the elements of each block
like this, and a reader does the opposite:

1. Each element is replaced by its difference to the one that is _distance_ elements before it in the block. Both are taken
   as unsigned integers with the size of the element, also floats, and the result wraps around. The first _distance_
   elements of the block stay as they are.
2. The bytes are sorted: first the first byte of every element, then the second byte of every element, and so on.
3. The result is compressed.

For the int 16 elements 256, 258 and 255, with the distance 1:

|             | Elements      | Bytes               |
|-------------|---------------|---------------------|
| Before      | 256, 258, 255 | `01 00 01 02 00 ff` |
| Differences | 256, 2, −3    | `01 00 00 02 ff fd` |
| Sorted      |               | `01 00 ff 00 02 fd` |

A writer can choose any distance. The number of channels is a good one, such as 4 for pixels in RGBA, and 2 for stereo.

These are invalid:

- a block that is not exactly one complete frame, such as a damaged one, two of them, a frame to be skipped, or bytes after
  the frame
- a frame with a dictionary id, also if it is 0, or with a window of more than 8 MB (2<sup>23</sup> bytes)
- a frame that doesn't have exactly the expected number of bytes, or says so, or that has a wrong checksum
- a missing block, or one more than expected
- a missing distance, also for an array without elements, or the distance 0

A reader should stop decompressing a frame as soon as there is more than expected.

## Hash

Each checkpoint starts a new _piece_ of the file, and belongs to it. The first piece starts with the file header.

The hash at revision _n_ is [BLAKE3](https://github.com/BLAKE3-team/BLAKE3-specs), with 32 bytes, of the bytes from the start
of the piece that operation _n_ is in, to the end of operation _n_. At revision 0, it is the hash of the file header.

```text
| header, operations … | Checkpoint(a), operations … | Checkpoint(b), operations … |
 ─────── a ───────────   ──────────── b ────────────   ──── the hash now ────
```

So the hash of a piece covers the one of the piece before it, and only the last piece is needed for the hash of the whole
document.

## Reading and Writing

### Limits

Lengths, sizes and counts in a file can be anything. A reader should not reserve memory for them before the bytes are there.
The tree can be deeper than the stack of a program.

### Adding Operations

A writer adds whole transactions to the end of the file. Earlier bytes only change for [undo](#undo) and
[compaction](#compaction). It must not write operations or fields that this specification doesn't have. What belongs
together, such as adding a node and naming it, should be one transaction.

### New IDs

A new node, type, attribute, tag, source or comment gets the ID after the highest one of its kind that was ever used in the
file, also if that node is removed. So references and comments never mean another node by accident. The one exception is a
node that is added again to undo its removal, which gets the ID that it had.

An ID of a type, attribute or tag is used as soon as an operation has it, also without a name. After the highest possible ID,
nothing of that kind can be added any more.

### Undo

A program can remove the last transactions from the file, or add operations that reverse them. Only the second is possible in
a document that several programs share. A program must not remove a snapshot, an operation that it doesn't know, or anything
before one of these. Otherwise, versions that somebody wants to keep, or comments that the program doesn't know, would be
lost.

### Compaction

A file can be written again without the history before some revision. In the new file, the first transactions make the
document as it was at that revision, with its names, units, sources and comments. All later operations follow unchanged.

- IDs stay the same. If the highest node ID that was ever used belongs to a removed node, a node with this ID is added and
  removed again, so that no later node gets it. The highest comment ID is kept as well.
- Comments that are removed, or whose node doesn't exist, can be left out, unless later operations need them.
- Checkpoints of the old file are left out, because they don't match any more.
- The [binc.id](#bincid) stays the same.
- It is not possible if the document has any operation or field that the program doesn't know, or if the file is damaged.

### Opening Sources

- A program opens sources only for reading. To change something in one, the user opens that document.
- It checks the [binc.id](#bincid) of what it finds at the address. If it is another one, the source is missing. The names
  in the references are shown then.
- It asks the user before it opens a source that is on another server, or for a local file, outside of its folder, because
  whoever has that document can see who opens it. A document from a server must never make a program open a local file.
- It doesn't open the sources of sources.

## Conventions

### Metadata

Metadata is stored as attributes in the root node. The root node has the ID 0.

Ideally metadata should be stored before adding the first node so that the metadata can be scanned without parsing the whole file.

Names that start with `binc.` are reserved for this specification and for conventions that belong to it, for attributes, types
and tags. These two attributes of the root node are optional:

### binc.id

An attribute with a UUID that identifies the document, which `Set UUID` (66) sets. It is set when a
document is created or first shared, and not changed after that, also when the document is moved or renamed. A copy that is
going to be a document of its own gets a new one. A document without it can't be a source. A value that is not a UUID counts
as if there were none.

### binc.type

A string attribute with a URI that names the kind of document, such as `https://example.com/notes`. Programs compare it byte
by byte, and never load it. Whoever defines one uses a domain that they own, or a `urn:uuid:`.

An application should not edit a document with a type that it doesn't know, unless the user asks for it. It may change nodes
of types that it knows in every document. Generic tools must be able to open every type.

## Example

The file header `62 69 6e 63 00 00 00 01`, and then these operations:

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
fe 04 01 01 00 00  # add node 1 with type 1 to the root, at 0
fe 04 02 00 01 00  # add node 2 to node 1, at 0
fe 04 03 02 01 00  # add node 3 with type 2 to node 1, at 0, in front of node 2
fe 04 04 00 01 02  # add node 4 to node 1, at 2
f9 0a 01 08 53 68 6f 70 70 69 6e 67  # node 1 is called "Shopping"
f9 06 02 04 4d 69 6c 6b  # node 2 is called "Milk"
f9 07 03 05 42 72 65 61 64  # node 3 is called "Bread"
fd 01 04  # remove node 4
fc 03 03 01 01  # move node 3 to node 1, at 1, which is behind node 2
fb 02 02 02  # node 2 has type 2
f7 03 02 00 01  # attribute 0 of node 2 is true
f6 0b 02 01 08 4f 61 74 20 6d 69 6c 6b  # attribute 1 of node 2 is "Oat milk"
f5 02 02 00  # node 2 has no attribute 0 any more
e7 02 02 00  # node 2 has tag 0
e7 02 03 00  # node 3 has tag 0
e6 02 02 00  # node 2 does not have tag 0 any more
de 26 01 81 8f 28 ae f2 80 43 15 97 86 79 a2 55 ae 4f 2e 07 52 65 63 69 70 65 73 0c 72 65 63 69 70 65 73 2e 62 69 6e 63  # source 1 is "Recipes", at "recipes.binc"
bc 03 02 02 02  # attribute 2 of node 2 is the uint 8 number 2
b4 06 03 02 ff ff ff ff  # attribute 2 of node 3 is the int 32 number -1
b0 0a 03 02 3f f8 00 00 00 00 00 00  # and now the float 64 number 1.5
af 06 01 03 03 00 ff 10  # attribute 3 of node 1 has 3 bytes
ae 08 01 03 01 04 89 50 4e 47  # and now a PNG image, of which these are only the first 4 bytes
ad 0e 03 03 43 02 02 03 00 06 01 02 03 04 05 06  # attribute 3 of node 3 has 2 rows of 3 uint 8: 1 2 3, 4 5 6
ac 0e 03 03 43 02 00 02 01 02 00 04 07 08 09 0a  # rows 0 to 1, columns 1 to 2: now 1 7 8, 4 9 10
ab 0b 03 03 43 01 01 00 01 00 02 0b 0c  # insert column 1: now 1 11 7 8, 4 12 9 10
ab 09 03 03 43 00 00 01 00 00 00  # remove row 0: now 4 12 9 10
aa 19 02 04 02 00 00 01 a3 05 e8 31 00 0d 45 75 72 6f 70 65 2f 42 65 72 6c 69 6e  # attribute 4 of node 2 is 18:00 on 2027-01-11 in Berlin
aa 0c 03 04 03 00 00 00 00 00 00 51 a1 00  # attribute 4 of node 3 is the day 2027-03-20
a9 0d 02 05 01 07 08 50 6f 72 72 69 64 67 65  # attribute 5 of node 2 is node 7 of source 1, "Porridge"
a9 05 03 05 00 02 00  # attribute 5 of node 3 is node 2 of this document
5f 24 02 10 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 04 45 67 67 73  # 2 operations, at 2026-01-01T00:00:00Z, by "ann", with the message "Eggs"
fe 04 05 02 01 02  # add node 5 with type 2 to node 1, at 2
f9 06 05 04 45 67 67 73  # node 5 is called "Eggs"
5e 20 8e 8e 2e 5a 82 f9 bb a7 bd 3b e3 d3 d2 31 32 39 4a dc e7 7b 02 cb cb 11 31 37 68 e9 f9 9b 60 ed  # the hash of everything before it, with the file header
5d 11 00 ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 02 76 31  # "v1", by "ann"
5c 1b 01 02 00 ff 00 00 01 9b 76 da a8 00 03 61 6e 6e 0a 57 68 69 63 68 20 6f 6e 65 3f  # comment 1 on node 2, by "ann"
5c 14 02 02 01 ff 00 00 01 9b 76 da a8 00 03 62 6f 62 03 4f 61 74  # comment 2 answers comment 1
5b 13 02 ff 00 00 01 9b 76 db 92 60 08 4f 61 74 20 6d 69 6c 6b  # the text of comment 2 is another one, one minute later
5a 02 01 01  # comment 1 is resolved
59 02 02 01  # comment 2 is removed
58 06 02 02 02 6b 67 01  # attribute 2 of node 2 is in kg, with 1 digit behind the point: 0.2 kg
```

These are 582 bytes and 50 operations, and the result is:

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
   unit 2 "kg" 1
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

The hash at the end is `29642f7a70ae79462c404f7c909848d9933b47c5313b62358c806866a98c9cdc`.
