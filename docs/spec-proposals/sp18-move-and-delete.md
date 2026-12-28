# SP18: Moving and deleting documents

Status: **accepted** by the spec owner on 2026-12-23, and implemented. A few details were [changed while it was built](#changed-while-it-was-built). Format change: none. Two requests, one message from the server and one field in the
[live sync protocol](live-sync-protocol.md), without a new version of it.

## Problem

Clients can make documents on a server, but not rename, move or delete them. Whoever runs the server has to stop it and do that with the files. If a file is moved while the server runs, the
next change fails, everybody who has the document open is disconnected, and then hears that it doesn't exist.

The bytes on the disk are the easy part. What matters is what happens to

- people who have the document open,
- people who were offline, and have changes that were not sent,
- links to it, such as sources (SP17) and lists of recent documents,
- and somebody who deletes the wrong one.

## The idea

**Deleting is moving to a trash folder on the server.** Then there is only one thing to solve: a document gets another path while people use it. Everything else follows:

- Everybody who has it open keeps it open, at its new path. Nobody loses a change, also if it was on its way.
- Whoever comes later with the old path is told the new one.
- Restoring is moving it back.

## Proposal

### Messages

| Type | From | Message | Fields | Reply |
|---|---|---|---|---|
| 8 | Client | Move | string path, uuid document id or none, string new path | Done |
| 9 | Client | Delete | string path, uuid document id or none | Done |
| 73 | Server | Moved | varint channel, string new path, or empty if the document is gone | |

And `Error` 6, "not found", gets a string after its text: the path where it is now, or empty.

### Move

- The path is that of a document, another file, or a folder with everything in it. Missing folders in the new path are made, as for `Create`.
- **Nothing is ever replaced.** If there is something at the new path, the answer is `Error` 7. A folder can't be moved into itself, `Error` 8.
- **The id** protects from old lists: if there is another document at the path by now, the answer is `Error` 6. Without an id, it isn't checked, and folders have none.
- The server answers once the move survives a crash.
- Everybody who has a document open that was moved gets `Moved`, including the one who asked. The channel stays open, and nothing else changes: not the revision, not the hash, not who is there.

### Delete

- The server moves the document or folder to `.trash/<time>/<old path>`, for example from `team/plan.binc` to `.trash/20261223T170102Z/team/plan.binc`. The time is in UTC. If that folder exists already, it adds `-2` and so on.
- **In the trash, everything works as elsewhere:** `List` shows what is there, `Open` opens it, and `Submit` changes it. `Move` restores it, to the old path or to another one. `List` of the top folder doesn't show `.trash`, and
  nothing can be created in it, or moved to it except by `Delete`.
- **`Delete` of something in the trash removes it for good,** and `.trash` itself empties it. Everybody who has such a document open gets `Moved` with an empty path, and the channel is closed.
- A server can empty the trash by itself after some time, which it counts from the time in the path.

### Finding a document that was moved

The server remembers moves, also when it is started again. If somebody uses an old path, for `Open` or any other request, and there is nothing, or a document with another id than the client asked for, then the server
follows the moves. If it finds the document, or one with that id if the client has given one, it answers with `Error` 6 and the new path.

- After `Open`, the client uses the new path by itself, sends what it hasn't sent yet, and tells the application. After `Move` and `Delete`, it asks the user, because somebody else has moved the document in the meantime.
- **A new document can be made at the old path.** Whoever asks for the path without an id gets that one, and whoever knows the id of the old one is led to that.
- The server begins with the newest move from that path or from a folder above it, and only follows moves that came later than the one before. So it never goes in a circle, also if a document was moved back. If that doesn't lead to
  the right document, it tries the next older move.
- Moves can be forgotten once they lead to nothing.

This rule was tried in a small model, with 20,000 random series of new documents, moves of documents and folders, deleting, restoring and paths that are used again. All 330,000 lookups with an old path and an id found the right document.

### If a reply is lost

A client can send all of it again:

- `Move`: if there is nothing at the old path, and the server knows that it was moved to this new path, the answer is `Done`. If there is something else at the old path by now, the answer is `Error` 6 with
  the new path that the client wanted, which it takes as done.
- `Delete`: the answer is `Error` 6. If its path is in the trash or empty, the client takes that as done. With another path, somebody has moved the document, and it isn't deleted.
- A client should always give the id if it knows it. Without one, repeating a `Delete` could put a new document at the same path in the trash.
- `Create`: as before. If somebody else has moved the document before the reply arrived, there are two of them afterwards.

### Messages that cross

A client can send `Submit`, `Present` or `Close` for a channel that the server has just closed. That is not an error of the client any more, so the answer to the first two is `Error` 6, the connection stays, and `Close` is `Done`.
The client keeps the changes of that `Submit`.

## What people see

| Situation | What happens |
|---|---|
| Walter renames a document that Anna has open | Anna sees the new name, and continues |
| Walter deletes a document while Anna types | Anna's program says that it is in the trash, and offers to restore it. All that was typed is in it. |
| Anna was offline for a week, with changes, and Walter has deleted it | The program finds it in the trash, sends the changes, and says so |
| The same, but the trash was emptied | The program keeps its copy and the changes, and says that the document is gone. Anna can put it back on the server with its whole history, or discard it. **Nothing on Anna's computer is discarded without asking.** |
| A plan has `people.binc` as a source, which was moved | It is still found, unless there is another document at the old address now. The program can offer to correct the address. |

An application should not let anybody start editing a document in the trash, because it may be removed for good. That is up to the application, and the server accepts such changes, so that none is lost.

## What it doesn't solve

- **Relative addresses in a document that is moved.** If `team/plan.binc` has the source `people.binc` and is moved to `old/plan.binc`, then `old/people.binc` doesn't exist. The program that moves a single document should therefore
  correct them, as an ordinary change. When a folder is moved, those within it stay right, and only those that lead out of it are wrong. Until they are corrected, the names in the references are shown, as for any missing source (SP17).
- **Files that are moved on the disk,** while the server doesn't know about it. The server could also look for the id in all documents. SP15 measured 13 ms for 1,000 small ones, and `Open` has the id already, so that can be
  added later without a change to the protocol. It would solve relative addresses too. But copies of a document, such as backups in the same folder, have the same id, so it can't be the only way.
- **Moving to another server.** That is a copy, and then deleting the old one.
- **Rights.** Until there are any for each folder, everybody who may use the server can move and delete everything, as they can change everything now. That includes emptying the trash. The log of the server says who did it.
- **Making empty folders.**

## Alternatives considered

- **Deleting at once, without a trash.** Simpler for the server, but one wrong click removes the work of everybody. Then there are also changes that arrive for something that is gone, and every application has to ask what to do with them.
- **A trash with requests of its own,** such as `Restore` and `Empty`. With a folder, `List`, `Open` and `Move` do all that already.
- **Marking a document as deleted inside of it,** with an attribute. Then it stays in every list, or every program has to know the attribute. It doesn't help with folders or damaged files.
- **Closing all connections,** as when old history is removed. It works with older clients, but a rename would look like a lost connection.
- **Paths that are only names for the id,** so that all addresses have the id. Then nothing could break, but an address could not be read or typed any more, and a folder with files would need an index.

## Compatibility

- **An older client** ignores `Moved`, and continues until its connection ends. After that, it says that the document wasn't found. It keeps its copy and its changes.
- **An older server** answers `Error` 5 to `Move` and `Delete`. The program says that the server is too old for that.
- An operator who has used a folder `.trash` for something else has to rename it. `binc-server` doesn't show names with a dot at the start today.

## What it costs

A move is one change of a name on the disk, also for a large folder, and one line in a file with the moves. Both are synced before the server goes on, so each move costs as much as a change that is stored alone. `Open` only looks at the moves if it doesn't find the
document, so nothing gets slower. It hasn't been measured.

## In binc-rs

1. **Protocol and server:** the messages, the engine, and the files. The simulator also moves, deletes, restores and empties, with lost replies and crashes. It has to show that no accepted change is lost and none is stored twice. Test files for the conformance suite.
   `binc-server --keep-trash 30d` empties the trash by age.
2. **`binc-repo`:** `Repo` moves and deletes, `DocHandle` follows, and the copy on this computer moves along with the changes that were not sent. There is a status for a document that is in the trash, and one for a document that is gone.
3. **Command line:** commands for it, in the full-screen program as well. The names have to be decided there, since `mv` and `rm` are for nodes.
4. **Explorer:** rename, move and delete in the browser, and a view of the trash.

All four are built. The todo application and the web client follow a document that was moved, but still need the messages that it is in the trash, or gone.

## Changed while it was built

- **`Create` has no rule for moved documents.** The proposal said that the answer is `Done` if the path was moved, and the document at the new path starts with exactly these operations. But then nobody could delete a document and upload the
  same file again: the answer would be `Done`, and nothing would be there.
- **A move is on the disk before the server goes on,** instead of together with everything else that has arrived. If a crash kept only the new name or only the line about the move, nobody would find the document by its old path.
- **There is another document at the old path, and the client has changes that were not sent.** If the server can't find the old one by its id, it is gone, and the client keeps its copy with the changes, as after the trash was emptied. Before,
  the changes were given up with a message.
- **What the trash shows.** Its paths don't tell whether a folder was deleted or the only document in it. Programs show the document in that case. Putting it back does the same for both.

The simulator ran 20,000 random series with moves, deleting, restoring and crashes. No accepted change was lost, and none was stored twice.

## Examples

```
08 06 06 61 2e 62 69 6e 63 10 01…01 08 62 2f 61 2e 62 69 6e 63
                                        Move, request 6: "a.binc" with an id of 16 bytes, to "b/a.binc"
43 06                                   Done, for request 6
49 00 01 08 62 2f 61 2e 62 69 6e 63     Moved: channel 1 is now "b/a.binc"
09 07 08 62 2f 61 2e 62 69 6e 63 00     Delete, request 7: "b/a.binc", whatever its id is
49 00 01 20 2e 74 72 61 73 68 2f…       Moved: channel 1 is now ".trash/20261223T170102Z/b/a.binc"
47 08 06 02 6e 6f 20 2e 74 72 61 73 68 2f…
                                        Error, for request 8: code 6, "no", and it is in the trash now
49 00 01 00                             Moved: channel 1 is gone, and closed
```

## Decided

All six were accepted as suggested, on 2026-12-23.

| # | Question | Answer |
|---|---|---|
| 1 | `Move` and `Delete`, for documents and whole folders? | Yes |
| 2 | Is deleting a move to the folder `.trash`, and only deleting something there is for good? | Yes |
| 3 | Does the server accept changes to documents in the trash? | Yes, so that nobody loses any |
| 4 | Does the server remember moves, and tell the new path? | Yes. Looking for the id can be added later. |
| 5 | When is the trash emptied? | Only by hand, unless the operator sets a time, as with old history. Then nothing disappears on a server where nobody has thought about it. |
| 6 | May everybody empty the trash? | Yes, until there are rights. Otherwise only the operator could, on the server. |
