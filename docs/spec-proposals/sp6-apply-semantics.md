# SP6: Apply semantics

Status: **accepted** 2026-12-21, part of the [draft of v1.1](binc-v1.1.md). binc-rs implements
the `Move Node` rule; the rest follows in phase 2. Format change: none, but it settles what the current text leaves open.

## Problem

Two readers must build the same tree from the same file. When this was written, they didn't.

**`Move Node` within the same parent.** The spec says the node "is inserted at the specified index in
the new parent node and removed from the old parent node". It doesn't say whether the index counts
the node itself:

| | Result of moving A to index 2 in `A B C D` |
|---|---|
| Java (removes first, then inserts at 2) | `B C A D` |
| binc-rs until this decision (index refers to the list before removal) | `B A C D` |

Both were run on the same v1 file.

**Invalid operations** are not mentioned either. In practice both implementations stop with an
exception or a panic.

## Proposal

### Move Node

The index is the node's position in the new parent **after** the node has been removed from its old
parent. In other words: remove, then insert. After the operation, the node is at exactly that index.

Reasons to prefer this over binc-rs's earlier rule:
- It is what the Java implementation, described as the exact v1 implementation, already does.
- It is the same rule whether or not the parent changes.
- The operation states the result, so a later move of the same node fully replaces an earlier one.

Cost: **files where a node was moved to a later place in the same parent by dragging it in the binc-rs
GUI apps now show it one step further down.** If it was moved to the very end, the index is now out of
range, and therefore invalid: Java fails on such a file, and always has. binc-rs still accepts it and
puts the node at the end, until invalid operations are reported properly (phase 2). Files don't record who wrote them, so this can't be
detected. The web client is not affected: it only moves nodes to index 0, where both rules agree.

Suggested text for the specification, replacing the description of Move Node:

> Moves a node to a new parent node. The node is first removed from its old parent, and then inserted in
> the new parent at the specified index. When the parent stays the same, the index is therefore counted
> without the node itself, and is always the final position of the node.

### Rules for all operations

An operation is **invalid** if:
- it refers to a node that doesn't exist (removed nodes no longer exist);
- it adds a node with an id that is in use, or with id 0;
- it removes or moves the root;
- it moves a node into itself or one of its descendants;
- its index is larger than the number of children (for a move, counted after removal);
- it defines a name for type 0;
- it defines a name that another id in the same dictionary already has (see SP5);
- its data can't be decoded (see SP3).

Writers must not write invalid operations. A reader that meets one reports an error, and may offer the
state just before it. It must not guess a correction, because another reader would guess differently.

Also:
- Setting a name, type or attribute replaces the earlier value, including one of another data type.
- Setting an empty name is the same as having no name.
- Setting type 0 returns a node to the undefined type.
- Removing a node discards its name, attributes and descendants. Its id may be added again later,
  which is how an undo can restore it.
- Defining a name again for the same id renames it.
- Attributes on the root are valid (they hold the metadata).

## Compatibility

No change for files with valid operations, except for the move rule above.

Some files written by earlier versions of binc-rs are invalid under these rules:
- a name defined for type 0: every XML import, and documents where a type was first set by name;
- a move to the end of the same parent, with an index that is one too large (see above).

A reader reports these like any other invalid operation. binc-rs gets a separate repair step that
rewrites them, so that they aren't lost.

## Test vector

`62696e63 00000001`, then:

| Bytes | Operation |
|---|---|
| `fe 04 01 00 00 00` | add node 1 to the root at 0 |
| `fe 04 02 00 00 01` | add node 2 to the root at 1 |
| `fe 04 03 00 00 02` | add node 3 to the root at 2 |
| `fe 04 04 00 00 03` | add node 4 to the root at 3 |
| `fc 03 01 00 02` | move node 1 to the root at 2 |

Children of the root: `2 3 1 4`.
