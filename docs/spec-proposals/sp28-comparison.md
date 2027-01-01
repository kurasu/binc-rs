# SP28: Where it is stored whose node it is

A comparison of 2027-01-01 for [SP28](sp28-own-nodes.md), for the spec owner. They weren't sure whether the server should have a store of its own for it, and had the idea of an operation that takes ownership of a node, so that the file has it, also after a download and an upload. Nothing is built or measured.

**Recommendation: the file says it, in two ways.** A node belongs to whoever added it, which the history has already. The new operation, `Set Owner`, is only needed where that isn't enough: to hand a node over, to take one that belongs to nobody, and when old history is removed. The server stores nothing of its own.

## Two different things

- **The author** is who has said or changed something. That is the past, and nobody can change it.
- **The owner** is who may change a node from now on. That can be handed over.

They are usually the same person, but not always: somebody leaves a team and another one takes over their tasks. They are still the ones who wrote them.

## The three ways

| | **A. Only the history** | **B. A store in the server** | **C. An operation, `Set Owner`** |
|---|---|---|---|
| New in the format | Nothing | Nothing | One operation |
| Bytes for a message | None | 4 to 8, in the store | About 15, with a name of 8 letters |
| After old history is removed | **Lost** | Stays | Stays |
| After a download and an upload | Stays | **Lost** | Stays |
| Handing a node over | **Not possible** | Possible | Possible |
| Programs can show who may change something | Yes, they have the history | Only with new messages in the protocol | Yes |
| Can be wrong | Like the history | If the store and the document don't fit together, such as after a crash, a backup, or a file that was replaced by hand | Like the history |
| Moving, the trash, other servers | Nothing to do | The store has to go along | Nothing to do |

**Against B speaks most:** a folder of a server is made of files that can be copied, backed up and opened on their own. With a second store, the document would say one thing and the server another, and nobody would see why an edit was refused. It is safer against one thing only, which is an upload with false claims, and that turns out to matter less than it seems.

## The recommendation: A, and C where it isn't enough

1. Without `Set Owner`, a node belongs to whoever added it. So a chat needs no byte more than today.
2. With it, the last `Set Owner` counts.
3. When old history is removed, the new beginning has a `Set Owner` for each node whose author would be forgotten. That answers question 4 of SP28 in another way: nothing becomes nobody's.

The server keeps a table in memory for open documents, which it makes from the file. It may store that to open large documents faster, but can always throw it away.

### Set Owner (169)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | string | the name of a person as the server has given it ([SP27](sp27-rights.md)), or empty for nobody |

- **It counts for this node only,** and not for what others have added below it.
- **A program may ignore it if it doesn't know it** ([SP8](sp8-operation-ids.md)): nodes and values are the same without it. So it can come in any version.
- **Without a server, it prevents nothing.** In a file here, it only says who the owner is, as comments say who wrote them.

### Who may set it

Only the server can enforce this, for every transaction that arrives:

| Somebody with the right | may set the owner of |
|---|---|
| `add` | their own nodes, to somebody else or to nobody |
| `write` | the same, and nodes that belong to nobody, to themselves. That is taking ownership. |
| `manage` | everything |

## Can the file be trusted?

Anybody can download a document, give all nodes to themselves, and upload it again. What do they gain?

| They upload it | |
|---|---|
| **with the right `manage`** | Nothing. They could have done the same without the detour. |
| **with `write`** | Nothing for themselves: with `write`, they may change every node anyway. |
| **with `add`** | The server refuses it, unless everything in it belongs to themselves. So does SP28. |
| **over the old document** | They can't. An upload never replaces a document, and deleting one needs `write`. |

**So ownership can only be claimed by those who could do everything already.** What can still be false is the author: a document can say that somebody wrote what they never wrote. That is so today, with and without owners. If it ever matters, the server could mark what it has checked itself, which is a question of its own.

**Two things remain:**

- **Names belong to a server.** "Ann Lee" on another server can be somebody else, who would own those nodes after an upload there. For a few people who know each other, that is a small risk. A number that is the same everywhere would prevent it, but would also make people recognisable across servers.
- **A name that nobody has logged in with yet** could be taken by whoever comes first. For rights, SP27 rejects such names. Here, the document would have to be rejected as well, and then nothing could be moved to a new server. So they are allowed, and the program that uploads can say which names the server doesn't know.

## What it costs

- One operation in all five libraries, with undo. It is as small as `Set Unit`.
- Checking it in `binc-server`, as SP28 has to do anyway, and a few more rules for the table above.
- Removing old history has to write the owners: about 15 bytes for each node with an author. Most documents have none, since only people who log in have one that counts.

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Is it in the file, and not in a store of the server? | **Yes** |
| 2 | Does a node belong to whoever added it, as long as no `Set Owner` says something else? | **Yes.** Otherwise every message needs 15 bytes more. |
| 3 | Is the owner a name, as for rights? | **Yes,** with the risk above for other servers |
| 4 | May somebody with `write` take a node that belongs to nobody? | **Yes** |
| 5 | Is SP28 built with this? | **Yes,** when the chat or another program needs it. `add` is useless without it, and everything else works already. |
