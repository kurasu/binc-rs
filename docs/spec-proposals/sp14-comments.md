# SP14: Comments

Status: **draft**, 2026-12-22. The spec owner has [decided](#to-be-decided) everything except question 2. Part of the [draft of v2](binc-v2.md). Format change: four new operations. No new message in the live
sync protocol. Nothing is implemented.

Decided before: comments belong to the format, have ids, and are operations of their own ([SP2](sp2-reversible-operations.md)). The old operation 49 doesn't
matter, because no files with it are in use.

## Problem

People who work on a document together want to talk about parts of it, without changing them. If every application invents its own way, a generic
tool can't show the comments, and the server can't make sure who wrote them.

## Proposal

### Where comments are

A document has a list of comments **next to its nodes, not inside them.** A comment refers to its node by id. This is about the data: what a reader keeps in
memory, and what each operation changes. How comments look is up to the application. It has three effects:

- Nodes are the same for a program that doesn't know comments. They don't show up among the children, and change no index.
- `Remove Node` doesn't change the list. A comment on a node that doesn't exist stays in it, but doesn't count. If undo adds the node again, with the
  same id, the comment counts again, and no operation has to add it.
- The author of a comment is only written once, when it is added. So the server can always check it, see [below](#shared-documents).

A comment has:

| | |
|---|---|
| Id | Counted like node ids: from 1, over the whole document, and never used twice (SP5) |
| Node | It never changes. Comments on the document as a whole belong to the root. |
| Parent | The comment that this one answers, if any. It never changes. |
| Time, author, text | Of the comment itself, because compaction removes the transactions. The text is plain, and can have several lines. |
| Edited | When the text was last changed, or 0 |
| Resolved | Whether it is settled, together with the answers below it |
| Removed | Whether somebody has removed it. It stays in the list, but doesn't count. |

**Answers can have answers,** with any depth. An application that wants a simple list can show everything below a comment without a parent as one discussion, in the order of the
ids.

### The operations

`Add Comment`, id 163:

| Bytes | Type | Description |
|---|---|---|
| 1+ | varint | comment id |
| 1+ | Node ID | |
| 1+ | varint | id of the parent, or 0 |
| 1+ | varint | time in milliseconds since 1970-01-01 UTC, or 0 if unknown |
| 1+ | string | author, may be empty |
| 1+ | string | text |

`Set Comment Text`, id 164:

| Bytes | Type | Description |
|---|---|---|
| 1+ | varint | comment id |
| 1+ | varint | time of the change, which becomes "edited" |
| 1+ | string | text |

`Resolve Comment`, id 165, and `Remove Comment`, id 166:

| Bytes | Type | Description |
|---|---|---|
| 1+ | varint | comment id |
| 1 | byte | 1 to resolve or remove it, 0 to open or restore it again |

### What is valid

| Operation | Valid if |
|---|---|
| All except `Add Comment` | The comment has been added. It may be removed, and its node may be gone. |
| `Add Comment` | The id is not in use, and below 2<sup>31</sup>. The node exists. |
| `Add Comment` with a parent | Also: the parent has been added, is on the same node, and has a lower id. It may be removed or resolved. |
| `Resolve Comment`, `Remove Comment` | The byte is 0 or 1. Setting what is set already changes nothing. |

So two people can remove or resolve the same comment, and an answer isn't lost because somebody removes its parent at the same moment.
Since a parent has a lower id, there are no circles, and a list in the order of the ids has every parent before its answers.

### How to show them

Suggestions for applications:

- A comment that is removed, or whose node is gone, isn't shown.
- If a comment is removed but has answers that are not, those are still shown, with a note that the one above was removed.
- Removing a whole discussion means removing each of its comments, in one transaction.
- Answering a resolved comment doesn't open it again. An application can do that in the same transaction.

### Programs that don't know comments

By the definition in SP8, the four operations are **informational:** the nodes are the same with and without them. That is why they have ids from 163 on. A program that
doesn't know them can go on editing. With an id like 49, one comment would make the document read-only for every older program.

This needs one rule, because comments must not get lost:

> A program that removes operations from the end of a file, such as for undo, never removes one that it doesn't know. It adds edits that reverse the earlier
> ones instead, as after a snapshot (SP13).

binc-rs doesn't do that yet: undo in a local file also removes operations that it doesn't know, if they come after the edit.

A program that compacts a file has to know every operation in the part that it removes, see [below](#compaction).

This only fixes 163 to 166 as single ids that can be skipped, like 160 to 162. SP8 stays on hold.

### Undo

| Edit | Reversed by |
|---|---|
| `Add Comment` | `Remove Comment` with 1, and redo with 0 |
| `Set Comment Text` | `Set Comment Text` with the text and the time before |
| `Resolve Comment`, `Remove Comment` | The same with the other value |

As for everything else, undo in a shared document leaves it alone if somebody else has changed the same thing since. In a local file, undo can still remove the
operations.

### Shared documents

- A new comment gets an alias (SP5), and the server assigns the id. The order of ids is therefore the order in which comments reached the server.
- For somebody who has logged in, the server sets the author in `Add Comment`, as it does in the transaction. Nothing else has an author, so
  nobody can write under another name. Undo never has to add a comment of somebody else again.
- The time is that of the client, as for transactions.
- `Create` stays as it is: a document that is uploaded keeps the authors that it has.
- If a node is removed before a comment on it reaches the server, the comment is rejected, and the user is told.
- **The server lets everybody change and remove every comment,** as it does with all other content. This is for now, and is to be looked at again with the rights. An application should only offer to change
  the text of one's own. The history shows who did it. Rules for that belong to the rights for each path in [login.md](../login.md#later).
- A client can't send new comments to a server that doesn't have 163 in its list of operations, because of the alias.

### Compaction

[SP11](sp11-compaction.md) is a draft as well, and would change like this:

- After the nodes, the state has the comments, by id: `Add Comment`, and then `Resolve Comment` if it is set. If the text was edited, `Add Comment` has an empty
  one, and `Set Comment Text` has the text with its time.
- Left out are comments that are removed, or whose node is gone. They are really deleted then.
- If a removed one still has answers somewhere below it that are kept, or has the highest id, it is written without its author, time and text, followed by `Remove Comment`. If its node
  is gone, it is written on the root.
- Compaction is not possible if the part to remove has **any** operation that the program doesn't know, not only those that may have changed the nodes.

## Example

Node 1 exists. All times are 2026-01-01T00:00:00Z.

| Bytes | Operation |
|---|---|
| `5c 16 01 01 00 ff0000019b76daa800 03 616e6e 05 4d696c6b3f` | comment 1 on node 1, by "ann": "Milk?" |
| `5c 14 02 01 01 ff0000019b76daa800 03 626f62 03 4f6174` | comment 2 answers it, by "bob": "Oat" |
| `5b 13 02 ff0000019b76daa800 08 4f6174206d696c6b` | the text of comment 2 is now "Oat milk" |
| `5a 02 01 01` | comment 1 is resolved, with its answer |
| `59 02 02 01` | comment 2 is removed |

## Test files

The `.tree` format of the [conformance suite](../../conformance/README.md) gets a line for each comment after the nodes, by id. Removed ones and those without a node are in it as well,
because they are part of the state:

```text
comment 1 node 1 time 1767225600000 author "ann" text "Milk?" resolved
comment 2 node 1 parent 1 time 1767225600000 author "bob" text "Oat milk" edited 1767225600000 removed
```

What is 0 or not set is left out, except the author and the text.

## Compatibility

- v1 readers skip the operations. Files without comments stay the same.
- binc-rs stops reading 49, without converting anything. Its id is free.
- The live sync protocol keeps its version. A server that is older stores the operations as they are.

## Not part of this

- **Comments on an attribute, or on a range of a text or an array.** It depends on how applications will be designed. A range also has to move when others edit. Both can be added
  at the end of `Add Comment` later (SP3), and older programs then show the comment on the node.
- **Formatted text, pictures and reactions.** An application could use nodes for its own chat.
- **Mentioning and notifying people.** That is for applications.

## Alternatives considered

- **Ids from 49 to 52,** where a program that doesn't know them opens the document read-only. No rule for undo is needed. But then the first comment locks out every older
  program, although nothing that it shows is wrong.
- **Comments inside nodes,** as today. Removing a node then removes them, and undo has to add them again, with the original authors. The server
  couldn't tell that from somebody who invents a comment by another person.
- **`Remove Comment` that really removes it.** The same problem with undo. And an answer would be invalid if the first comment was removed at the same moment.
- **Discussions with one level,** a first comment and its answers, as in many office programs. The format doesn't have to decide that. An application can still show it that way.
- **One operation that sets everything at once.** If one person changed the text while another one resolved the comment, one of them would be lost.

## To be decided

| # | Question | Suggested |
|---|---|---|
| 1 | Ids 163 to 166, which older programs can skip, with the rule for undo? Or 49 to 52, which make the document read-only for them? | 163 to 166. **Decided on 2026-12-22:** yes |
| 2 | Data model: is there one list of comments for the document, from which nothing is ever taken out? A comment is marked as removed, and one whose node is gone just doesn't count. | Yes |
| 3 | Can a comment be about one attribute? | **Decided on 2026-12-22:** not now. It depends on how applications will be designed. |
| 4 | Can answers have answers? | **Decided on 2026-12-22:** yes, a comment can have a parent |
| 5 | Can a text be changed, with the time of the last change? | **Decided on 2026-12-22:** yes |
| 6 | Can a comment be resolved? | **Decided on 2026-12-22:** yes |
| 7 | Does the server let everybody change every comment, until there are rights? | **Decided on 2026-12-22:** for now. To be looked at again later. |
