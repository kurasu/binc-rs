# SP3: Operation size

Status: **accepted** 2026-12-21, part of the [draft of v1.1](binc-v1.1.md). Format change: none. **binc-rs already does this,** except for keeping extra bytes.

## Problem

For an operation that a reader **doesn't know**, the size already does its job: the reader skips that many
bytes, and a server or a copying program keeps them as they are. That stays as it is.

This proposal is only about operations that a reader **does know**, when the size doesn't match the fields.
The spec doesn't say what to do then. For example:

- `Remove Node` with a size of 4, but a node id that takes 1 byte. Are the 3 bytes after it fields from a
  later version, or an error? A reader that ignores the size, as the Java implementation does for known
  operations, takes them for the next operation and misreads the rest of the file.
- `Set Name` with a size of 4, but a name that claims to be 5 bytes long. The name would reach into the
  next operation.

## Proposal

- The size is authoritative, for known and unknown operations alike. The next operation starts right after the data, whatever the data contains.
- **Data longer than the known fields:** the rest are fields from a later version. A reader ignores
  them. A program that copies the operation keeps them.
- **Data shorter than the known fields,** or a length inside it that goes past the end: the operation is
  invalid (SP6).
- New fields may be added to the end of an existing operation only if a reader that ignores them still
  builds the same document. Anything else is a new operation.
- If a file ends in the middle of an operation, that operation was not completely written and is ignored.
- Writers use the shortest varint encoding. Readers accept longer ones.

## Compatibility

No existing file changes meaning. The Java implementation ignores the size for operations it knows, and
needs a small change.

## Test vector

`fd 04 07 01 02 03` followed by `fd 01 08`: remove node 7 (three unknown bytes skipped), then remove
node 8.
