# SP2: Operations that can be reversed

Status: **accepted** 2026-12-22, part of the [draft of v1.1](binc-v1.1.md). Format change: new operations. `Remove Attribute` and
tags as a set are in binc-rs. Comments with ids are in [SP14](sp14-comments.md), which replaces the outline below.

## Problem

In a shared document, undo adds operations that reverse earlier ones. Most operations of v1 have one that reverses
them: add and remove, move and move back, a name and the name before. These don't:

| Edit | Why it can't be reversed |
|---|---|
| Set an attribute that wasn't there | There is no operation to remove one |
| Set a tag twice | Tags are a list in binc-rs, so removing the tag once removes both |
| Add a comment | There is no operation to remove one, and nothing to name it by |

Clearing a type or a name is possible already: `Set Type` with type 0, and `Set Name` with an empty name.

binc-rs used to work around the first one. It removed the node and added it again with the same id and everything in
it, but without the attribute. That had three costs:

- **It could lose what somebody else did at the same moment.** If their change to the node, such as a new name, got to
  the server just before the undo, the node was still replaced by the state from before their change.
- It wrote an operation for everything the node has, and two for each child.
- It couldn't be done for the root, which can't be removed.

Comments can't be undone at all.

## Proposal

### Remove Attribute

| Bytes | Type | Payload |
|---|---|---|
| 1+ | Node ID | |
| 1+ | Attribute ID | |

Operation ID: 10. The node no longer has a value for the attribute, whatever its type was. It is valid if the
attribute isn't set, like `Remove Tag`, so that two people can remove the same one. The node has to exist, and the
attribute id follows the same rules as in the operations that set one.

### Tags are a set

Tags are an extension of binc-rs so far (ids 20, 24 and 25). When they are proposed for the format, a node either has
a tag or it doesn't: setting one that it has changes nothing. The order has no meaning.

### Comments have ids

This was the outline. [SP14](sp14-comments.md) has what was decided: other ids, and an operation that marks a comment as removed.

Comments are an extension as well (id 49). For the format:

- Each comment has an id, counted like node ids: from 1, over the whole document, and never used for another
  comment (SP5). 0 means none.
- `Add Comment`: node id, comment id, id of the comment that it responds to or 0, author, text.
- `Remove Comment`: comment id. Responses stay, and show that they responded to something that is gone.
- Reversing `Remove Comment` adds it again with the same id.
- In the live sync protocol, new comments have aliases like nodes do.

The new `Add Comment` has another layout than today's, so it needs an id of its own. Suggested: 50 for `Add Comment`
and 51 for `Remove Comment`. binc-rs has stopped reading 49, because no files with it are in use (decided on 2026-12-22).

## Compatibility

- A v1 reader skips these operations, and shows an attribute that was removed. All of them change the document, so
  their ids are in the range where a reader that knows SP8 tells the user, and opens the document read-only.
- That is the price of the first undo of a new attribute in a file: an older program can't edit it any more. A
  program that only wants to write v1 can still replace the node.
- For the live sync protocol this is a new operation, not a new version. A server that doesn't know it stores it and
  passes it on. Only ids that are still aliases can't be used in it there.

## Decisions

1. **`Remove Attribute` with id 10.** Accepted.
2. **Tags as a set.** Accepted.
3. **Comments with ids.** Accepted, for when comments themselves are proposed. The spec owner decided on 2026-12-22 that they
   belong to the format, as operations of their own. The [roadmap](../roadmap.md#comments) has the plan, and
   [SP14](sp14-comments.md) the result.

## Alternative considered

An empty value for attributes, such as a string with zero bytes. That is a valid value today, and for a bool or a
number there is no such value.
