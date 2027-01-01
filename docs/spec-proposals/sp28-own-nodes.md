# SP28: Only one's own nodes

Status: **proposal** of 2027-01-01, for the spec owner. Needs [SP27](sp27-rights.md), which has the right `add` for this. Nothing is built. Format change: **none,** or one operation: [a comparison](sp28-comparison.md) of where it can be stored whose node it is, with an idea of the spec owner, recommends that.

People can add to a document, but only change what they have added themselves.

## Problem

In a chat, everybody can change and remove the messages of others. binc-chat shows who did it, but can't prevent it. It is the same for comments (question 7 of [SP14](sp14-comments.md) left it open), for forms, sign-up lists and guest books.

The server has to refuse this, because everybody can use another program. And it isn't supposed to know what a message is.

## Proposal

**A node belongs to whoever has added it.** The history says who that was, and for people who have logged in, the server has written the name itself. So no application has to mark anything, and the server needs no rules for messages, tasks or comments.

With the right `add`, a transaction is accepted if all of its operations are:

| Operation | Allowed |
|---|---|
| Add Node | Everywhere, also below the nodes of others. So reactions and answers are possible. |
| Everything that changes a node, its attributes, texts, units or tags | On one's own nodes |
| Remove Node | On one's own, **with everything below,** also if others have added that |
| Move Node | One's own node, to any place |
| Move Text | Between one's own nodes |
| Define a name | If the id has none. Renaming a type would change the nodes of everybody. |
| Add Comment, Resolve Comment | Everywhere |
| Change or remove a comment | One's own |
| Set Source | A new one |
| Snapshot | No. It says something about the whole document. |
| Anything that the server doesn't know | No, since it can't tell what that changes |

- **The root belongs to nobody.** Only people who may `write` can change its name and attributes.
- If one operation isn't allowed, the whole transaction is rejected, with a reason, as for every other mistake.
- Undo works, because it only reverses what one has done oneself.

### New documents

`Create` can have a whole history, with any authors. So somebody could bring a document in which others say things that they never said. **With the right `add`, the server only accepts a new document if no transaction in it has another author than the person who creates it.** With `write`, everything stays allowed, because moving documents between servers needs it.

### When old history is removed

Then it isn't known any more who has added what, since [SP11](sp11-compaction.md) writes the state at the beginning as if one program had made it. There are two ways:

- **(a) Nodes from before belong to nobody.** Only people with `write` can change them. That is simple, and for a chat even useful: nobody changes what they have said a year ago.
- **(b) The state at the beginning keeps the authors.** Then it needs one transaction for each time that the author changes from one node to the next, which is about 30 bytes for most messages of a chat.

I suggested (a). With `Set Owner` from the [comparison](sp28-comparison.md), nothing has to be forgotten, which is better.

## What the chat would do with it

- The folder `channels` gets `everybody, may=add`, and whoever runs the chat may `manage`, and can remove what shouldn't be there.
- **The attribute `next`** of a month is on the root, so it can't be set any more by whoever starts the next month. With [`Follow`](sp26-following.md), nobody needs it.
- The warning "Changed by …" stays for chats without rights.

## What it costs

- **The server remembers the author of each node,** as a number of 4 bytes, for documents in such folders. It finds them while it reads the document, which goes through all operations anyway.
- For each operation of a `Submit`, one look at that number.
- Nothing for documents where everybody may `write`.

None of this was measured.

## Alternatives

| | Why not |
|---|---|
| **An attribute in the document that says "only the author may change this"** | Everybody could remove it, unless that has a rule as well. And applications would forget it. |
| **Each person writes to a document of their own** | Needs no rule, only rights for each document. But a chat would have to merge a document for each person in each channel, with an order that depends on clocks. See choice D in the chat's comparison. |
| **Rules for each type,** such as "`message` only by `from`" | More exact, and a language for rules that everybody has to learn. The server would depend on applications. |
| **Signatures** of the authors | They prove more, also without trusting the server. But they prevent nothing, and need keys for people. |

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | A node belongs to whoever added it, and the history says who that was? | **Yes** |
| 2 | As a right for a folder, and not as a mark in the document? | **Yes** |
| 3 | Can somebody remove their own node if others have added something below it? | **Yes.** Otherwise a reaction would keep a message for ever. |
| 4 | When the history is removed, do nodes belong to nobody? | **Yes,** (a), unless there is a [`Set Owner`](sp28-comparison.md) |
| 5 | Comments in the same way, which answers question 7 of SP14? | **Yes,** with this right. With `write`, everything stays as it is. |
