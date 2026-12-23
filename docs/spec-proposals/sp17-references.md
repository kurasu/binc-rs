# SP17: References

Status: **proposed** 2026-12-23, after the spec owner asked if links could be an attribute type instead of nodes. To be decided.
For the [draft of v2](binc-v2.md). Format change: one new operation. Not implemented.

## Problem

A task names the person who does it, and an event the people who take part. Nothing in the format says that one node refers to another. The first draft of the
[conventions](../conventions.md) built that from nodes of type `binc.link` and a text in each person, `uid`. Only programs that know the convention could follow such a link, and finding the person meant
looking through the document.

The node id would be simpler, and is already safe in one document: a node keeps it when it is moved, and it is never used again after the node was removed, also after compaction (SP5, SP11). But a program can't
just store it as a number:

- **Somebody who adds a person while offline** has only an alias for it (SP5). The server replaces aliases in operations, but can't know that a number in an attribute is one.
- **Copying nodes to another document** gives them new ids, and the number would then be that of some other node.

Both work if the format knows that it is a reference.

## Proposal

### Set Reference (86)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1 or 17 | bytes (varint length + data) | document: its `binc.id` (SP4) with 16 bytes, or empty for this document |
| 1+ | varint | the node that is meant. 0 is the root, which stands for the whole document. |
| 1+ | string | name, or empty |
| 1+ | string | address, or empty |

As with all others, an attribute has one value, and setting another replaces it.

- **The name** is what is shown if the node can't be found, such as `Walter Sobchak`. It is what it was called when the reference was made. In the same document, it is usually empty, because the
  name can be read there, and a second one could only be wrong.
- **The address** is a hint where the other document was, such as `binc://host/people.binc`. The `binc.id` of what is found there has to match. **A program never opens an address on another server by itself,** only when the
  user asks. Otherwise a document could find out who reads it.
- **A list of references** is a node for each, as other lists. Two people can then add one at the same time, and each can have more attributes, such as the answer to an invitation.

### What is valid

- The document is empty or has 16 bytes.
- The node id is below 2<sup>31</sup> in the file. In the same document, an alias is replaced by the server, like all others. For another document, it has to be the final one.
- **The node doesn't have to exist.** It can be removed later without changing the reference, and undo and compaction have to be able to write the reference again. Programs show the name then, or that it is gone.

### What programs do

- **Copying nodes within or between documents:** a reference to a node that is copied along points to the copy. One to another node of the old document gets the `binc.id` and the name of that, if it goes to another
  document.
- **Generic tools** can show the current name of what is meant, and go there. They need no convention for it.
- **Finding everything that refers to a node** means to look through the document. An application that needs it often can keep an index.

## What it can't do

- **If a node moves to another document,** references to it still point to the old one. A `uid` would have the same problem, unless a program searches everywhere.
- **If a file is copied and both are edited,** with the same `binc.id`, a node id can mean different things in them. SP4 says that a copy that goes its own way gets a new one, but nothing can enforce that. The same is true if
  a new node is undone in a file, and another one gets its id. The name makes it possible to notice.

## Alternatives

- **Nodes of type `binc.link` with a `uid`,** as in the first draft. They need no change to the format, and survive an import by programs that don't know them. But a link is then a node with several attributes, tools can't follow it, and
  finding the target is slow.
- **A `uid` in this operation instead of the node id.** It would solve the second point above. But every target needs one first, two nodes can have the same, and finding it needs an index.
- **A text like `binc://host/people.binc#12`.** The address changes when a document is moved, and aliases stay a problem.
- **A set of references for each attribute,** with operations to add and remove one, like tags. Several people would need no nodes. But there would be no place for an answer to an invitation, and it is the first attribute with several values.

`uid` stays in the conventions for one purpose: recognising the same event or person when exchanging data with calendars and address books, which have such an id themselves.

**Not part of this:** references to large media. They need a hash of the contents, and belong to a proposal of their own.

## Examples

All set attribute 0 of node 1.

| Bytes | Value |
|---|---|
| `a9 06 01 00 00 02 00 00` | Node 2 in this document |
| `a9 24 01 00 10 81 8f 28 ae f2 80 43 15 97 86 79 a2 55 ae 4f 2e 02 0e 57 61 6c 74 65 72 20 53 6f 62 63 68 61 6b 00` | Node 2 in another document, "Walter Sobchak" |

## Compatibility

As with times (SP16): v1 readers skip it, programs from before open such documents read-only, and no file has to be converted.

## To decide

| # | Question | Suggested |
|---|---|---|
| 1 | References as a type of attribute? | Yes. Aliases and copying can only work if the format knows them. |
| 2 | Do they use the node id, and not a `uid`? | Yes. It is short, unique in the document, and found at once. |
| 3 | Other documents as well? | Yes, with the `binc.id`, a name and an address as a hint |
| 4 | May the node be missing? | Yes, or undo and compaction could fail |
| 5 | Several people: a node for each? | Yes, as for all lists |
