# SP25: Conditions on a change

Status: **proposal** of 2027-01-01, for the spec owner. For version 3 of the [live sync protocol](live-sync-protocol.md). Nothing is built. Format change: **none.** Files stay as they are.

A program can say: make this change only if nobody else has changed that in the meantime.

## Problem

If two people change the same thing, the later one wins. Usually that is right. Sometimes it isn't:

- **A claim.** Ann and Ben both take the same task. Ben was later, so it is his, and Ann isn't told.
- **A task that repeats.** Completing it moves `due` by a week. Done on the phone and on the laptop, both without a connection, it moves by two weeks, or the history has it completed twice.
- **A removal.** Ann removes a section while Ben adds a paragraph to it. His paragraph is gone. The demo editor [leaves empty sections](sp19-texts.md#limits) in the document for this reason.
- **An old change.** A phone was offline for a week. What was changed on it last Monday overwrites what somebody set yesterday.

A program can't check this itself: between its look and the moment when the server gets the change, somebody else can be faster.

## Proposal

### In `Submit`

One more field at the end, after the revision: a varint with the number of conditions, and then for each:

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | which transaction in this `Submit` it is for, from 0 |
| 1+ | varint | kind |
| 1+ | varint | Node ID |
| 1+ | varint | only for kind 1: the field, as in [SP19](sp19-texts.md). 0 is the name, and n + 1 the attribute n. |

| Kind | It holds if nobody else has changed | For example |
|---|---|---|
| 0 | the node itself: its type, name, attributes, units or tags | An old change |
| 1 | its name, or one attribute with its unit | A claim, or `due` |
| 2 | the list of its children: none added, removed or moved | Adding the only header |
| 3 | the node or anything that is below it now, including new comments there | A removal |

```
01 00 01 0c 04    one condition: transaction 0, attribute 3 of node 12
```

- **"Changed" means by others, after the revision in `Submit`,** which is the last one that the client has received. Setting the same value again counts as well.
- The client's own transactions don't count, in the same `Submit` or before.
- **If a condition doesn't hold, the transaction is rejected as a whole,** like one with an outdated position in an array.
- If the node is gone, no condition about it holds.
- **Kind 3 is about what would be lost.** If others have moved something out of the node, or removed it, nothing is lost, and it holds.
- A node can be an alias, of a node that the same `Submit` adds. Then the condition always holds.
- An unknown kind, or a transaction that isn't there, is an error, code 3. There are at most 1000 conditions.

### In the client

It does the same with its queue, as it already does for [positions in arrays](live-sync-protocol.md#positions-in-arrays):

- When it receives a change by somebody else, it gives up all queued transactions whose condition doesn't hold any more. So **it knows which condition it was,** and can tell the user "Ben has already taken this".
- If the history was removed in the meantime, and the point that it knew can't be found, conditions don't hold.
- Conditions are stored with the changes that were not sent, so they survive when the program is closed.

### In an application

```rust
doc.transact(|tx| {
    tx.only_if_unchanged(task, "assignee")?;
    tx.set(task, "assignee", me)
})?;
```

- **Often, "since when" is earlier than the edit.** A dialog was open for ten minutes, and the value has changed behind it. Then the program gives the revision that the user has seen, and the library checks at once whether anything has happened since.
- **The change is shown immediately,** as all changes are, and disappears if it is rejected. A claim is only certain once the server has confirmed it, so a program can show it as "taking …" until then.
- **Files** need nothing. They are locked while they are open, so a condition always holds there.

### When not to use it

What is rejected is lost, unless the program keeps it and asks. So never for typing, and not for changes where the last one may win. It is for the few where being second means doing something else.

- **For an old change,** the program should show both values and ask, not just drop it.
- **If others edit a section all the time,** it can't be removed until they stop. That is the intention.

## What it costs

- **The server already goes through all operations after the client's revision,** to find moved positions. Conditions are one more look at each of them, and only if there are any.
- Kind 3 also goes up from each changed node to see whether it is below the one in question. Only for nodes that were changed, and each once.
- After a week without a connection, that can be many operations. **It has to be measured** before this is accepted for good.
- It has to be written in Rust and Swift, in the server engine, the queue and what is stored of it. The libraries for Java, Python and C++ have no protocol.

**With an older server,** version 2, the field isn't sent. The client still checks its queue, which finds most cases, but not two changes that cross on their way. A program that has to be certain can ask which version is used.

**Undo could use it as well.** In a shared document it only reverses what nobody has changed since, but only checks that in the client. If a change is on its way at that moment, undo overwrites it. With a condition, the server would refuse.

## How it would be tested

In the simulation with eight clients, late messages and crashes:

- Everybody claims tasks, and nobody's confirmed claim is ever replaced by somebody who hadn't seen it.
- Sections are removed while others add to them, and no confirmed paragraph is ever removed by somebody who hadn't seen it.
- A client and the server always agree about which transactions are given up.

## Alternatives

| | Why not |
|---|---|
| **An operation in the file** | The file has what happened. A condition that held says nothing any more, and every reader would have to skip it. |
| **A condition on the value,** such as "only if `assignee` is empty" | It would still work after old history was removed. But it can't say "nothing below this", and sends the old value along. It can be added as another kind. |
| **Locks** | One that stays when a program crashes or goes offline blocks everybody. A claim is an attribute, and a condition makes it safe. |
| **A rule in the server for each type** | The server would have to know applications, and is meant not to |
| **Always, for every change** | Two people who edit the same note would be rejected all the time |

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | Conditions in `Submit`, for version 3? | **Yes** |
| 2 | "Nobody has changed it", instead of "it has this value"? | **Yes.** It covers all four problems. |
| 3 | The four kinds? | **Yes.** Kind 0 is the one that could be left out. |
| 4 | Are conditions given up if the history was removed meanwhile? | **Yes,** as for arrays. With `--keep-history 1y`, that takes a year without a connection. |
| 5 | Should undo use them too? | **Yes,** after it was tried in the simulation |
