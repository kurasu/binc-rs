# SP2: Operations that can be reversed

Status: **draft** 2026-12-22, for the spec owner to decide. Format change: new operations. Nothing here is written to
files yet.

## Problem

In a shared document, undo adds operations that reverse earlier ones. Most operations of v1 have one that reverses
them: add and remove, move and move back, a name and the name before. These don't:

| Edit | Why it can't be reversed |
|---|---|
| Set an attribute that wasn't there | There is no operation to remove one |
| Set a tag twice | Tags are a list in binc-rs, so removing the tag once removes both |
| Add a comment | There is no operation to remove one, and nothing to name it by |

Clearing a type or a name is possible already: `Set Type` with type 0, and `Set Name` with an empty name.

binc-rs works around the first one. It removes the node and adds it again with the same id and everything in it, but
without the attribute. That has three costs:

- **It can lose what somebody else did at the same moment.** If their change to the node, such as a new name, gets to
  the server just before the undo, the node is still replaced by the state from before their change. This was tried:
  the name is gone for everyone. The same can happen to a node that they put into it. No other undo in binc-rs does
  this, and it can't be avoided without a new operation.
- It writes an operation for everything the node has, and two for each child.
- It can't be done for the root, which can't be removed.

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

This changes the expected result of files that set a tag twice, if there are any in the conformance suite.

### Comments have ids

Comments are an extension as well (id 49). For the format:

- Each comment has an id, counted like node ids: from 1, over the whole document, and never used for another
  comment (SP5). 0 means none.
- `Add Comment`: node id, comment id, id of the comment that it responds to or 0, author, text.
- `Remove Comment`: comment id. Responses stay, and show that they responded to something that is gone.
- Reversing `Remove Comment` adds it again with the same id.
- In the live sync protocol, new comments have aliases like nodes do.

The new `Add Comment` has another layout than today's, so it needs an id of its own. Suggested: 50 for `Add Comment`
and 51 for `Remove Comment`. binc-rs would keep reading 49, and stop writing it.

## Compatibility

- A v1 reader skips these operations, and shows an attribute that was removed. All of them change the document, so
  their ids are in the range where a reader that knows SP8 tells the user, and opens the document read-only.
- That is the price of the first undo of a new attribute in a file: an older program can't edit it any more. A
  program that only wants to write v1 can still replace the node.
- For the live sync protocol this is a new operation, not a new version. A server that doesn't know it stores it, and
  says so in `Connected`, so a client can keep using the workaround there.

## To decide

1. **`Remove Attribute` with id 10.** Recommended: yes. It is useful without undo too, and by far the most needed.
2. **Tags as a set.** Recommended: yes, before tags are proposed for the format.
3. **Comments with ids.** Recommended: yes, but not before comments themselves are proposed. Whether they belong to
   the format is an open question in the [roadmap](../roadmap.md).

## Alternative considered

An empty value for attributes, such as a string with zero bytes. That is a valid value today, and for a bool or a
number there is no such value.
