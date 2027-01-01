# Live sync protocol, version 2

Status: **accepted.** The outline was accepted on 2026-12-21, and the rest until 2027-01-01, with the
additions listed [at the end](#decisions). A separately versioned appendix to the spec. Implemented in
[`protocol/`](../../protocol/src/lib.rs). Depends on SP1, SP4, SP5, SP6 and SP12.

Version 2 has the same messages as version 1, but the hash is that of [SP12](sp12-checkpoints.md), a client doesn't have to compute it, and
the server adds checkpoints. Version 1 was a draft, and nobody has to support it.

**Version 3** is going to add what several people need to edit the same text ([SP19](sp19-texts.md)). Those parts are marked with it here.

## Purpose

Any number of clients edit one document at the same time through a server that knows nothing about the
application. The server decides the order of changes. The server's document is an ordinary binc file.

## Transport and framing

| Address | Connect to | Default port |
|---|---|---|
| `binc://host:port/path` | WebSocket at `ws://host:port/binc` | 2525 |
| `bincs://host:port/path` | WebSocket with TLS at `wss://host:port/binc` | 443 |
| `binc+tcp://host:port/path` | TCP | None, it has to be given |

- WebSocket: the client asks for the subprotocol `binc`. There is one message per binary WebSocket message.
- TCP: each message is preceded by its size as a varint. It has no encryption, so it is meant for the same
  machine or a trusted network.
- Messages arrive in order, or the connection is lost.
- WebSocket: the server sends a ping at least every 30 seconds, so a client can tell that the connection is lost when
  nothing has arrived for 75 seconds. TCP connections should use keepalive.
- WebSocket: browsers send the origin of the page. A server without a token should refuse unknown origins, or any web
  page could use a server on the same computer.
- The path in an address is percent-encoded UTF-8, without a query or fragment. In messages, it is plain UTF-8
  without the first slash. The server compares paths byte by byte, so a client should bring what a user types into
  Unicode normalization form C.

A message is a type, a request id, and the fields of that type:

```
varint type | varint request id | fields
```

- The client picks request ids, starting at 1, and uses each once per connection. A reply repeats the id.
  Messages the server sends on its own use 0.
- As in SP3, a receiver ignores extra bytes at the end of a message, so later versions can add fields.
- The server answers a message of an unknown type with an `Error`, and a client ignores one.
- `Connected` has the size of the largest message the server accepts. Messages from the server can be larger.

Fields use the encodings of the file format:

| Field | Encoding |
|---|---|
| varint | As in the spec |
| string | varint size, then UTF-8 |
| bytes | varint size, then the bytes |
| uuid, hash | bytes, with a size of 16 or 32. A hash is that of the document at some revision (SP12). Size 0 means that there is none, where that is allowed. |
| bool | One byte, 0 or 1 |
| varints | varint count, then each varint |

## Messages

From the client:

| Type | Message | Fields | Reply |
|---|---|---|---|
| 1 | Connect | varint lowest and varint highest protocol version, string client name, string token, uuid session, varint connection number | Connected |
| 2 | List | string path of a directory, empty for the top, varint [details](sp15-document-lists.md) that are wanted | Listing |
| 3 | Create | string path, bytes operations | Done |
| 4 | Open | string path, uuid document id or none, varint revision, hash at that revision or none | Opened |
| 5 | Submit | varint channel, bytes transactions, varints places, varint [revision](#positions-in-arrays) | Accepted |
| 6 | Close | varint channel | Done |
| 7 | Present | varint channel, string name, varints ids of the selected nodes | Done |
| 8 | Move | string path, uuid document id or none, string [new path](#moving-and-deleting) | Done |
| 9 | Delete | string path, uuid document id or none | Done |
| 10 | Follow | string path of a [directory](#following-a-folder), empty for the top, bool whether also everything below it, varint [details](sp15-document-lists.md) that are wanted | Listing |
| 11 | Unfollow | varint request id of the `Follow` | Done |

From the server:

| Type | Message | Fields |
|---|---|---|
| 65 | Connected | varint protocol version to use, string server name, varint size of the largest message, varints ids of all operations that the server knows, and for people who have [logged in](#logging-in) the number of their names and string for each, the current one first |
| 66 | Listing | varint count, then for each entry: bool is a directory, string name. Then the [details](sp15-document-lists.md): varint which, and those of all entries for each. |
| 67 | Done | |
| 68 | Opened | varint channel, uuid document id or none, varint start revision, varint current revision |
| 69 | Appended | varint channel, varint revision after it, hash at that revision, bytes operations |
| 70 | Accepted | varint number of transactions, bool whether one was rejected, string reason or empty |
| 71 | Error | varint code, string text. For code 1 also varint lowest and varint highest version of the server. For code 2 also where to [log in](#logging-in), if that is possible. For code 6 also string path where it is now, or empty. |
| 72 | Person | varint channel, varint person, bool whether they are here, string name, varints ids of the selected nodes |
| 73 | Moved | varint channel, string new path, or empty if the document is gone |
| 74 | Changed | varint request id of the `Follow`, varint count, then for each entry: bool whether it is gone, bool is a directory, string path. Then the [details](sp15-document-lists.md), as in `Listing`, of all that are not gone. |
| 75 | May | varint channel, varint [right](#rights) of this person: 0 nothing, 1 read, 3 write, 4 manage |

Instead of its normal reply, any request can get an `Error`. A *channel* is a number for an open document on
this connection, which the server picks.

A path consists of names separated by `/`. No name is empty, `.` or `..`, and none contains `\` or control
characters.

| Code | Error | The server closes the connection |
|---|---|---|
| 1 | It has none of the client's protocol versions | Yes |
| 2 | Wrong token | Yes |
| 3 | A message is malformed, too large, or not allowed now | Yes |
| 4 | There is a newer connection with the same session | Yes |
| 5 | Unknown message type | No |
| 6 | Not found | No |
| 7 | Already exists | No |
| 8 | Invalid path | No |
| 9 | A file can't be read or written, or is not a valid document | Only if writing changes failed |
| 10 | The contents for a new document are invalid, or have no id | No |
| 11 | The token is valid, but this person may not use the server | Yes |
| 12 | The server can't let anybody in at the moment, and the client should try again later | Yes |
| 13 | This person may see what is there, but not [do that](#rights) | No |

An `Error` that is not a reply has request id 0.

Examples, in hexadecimal:

```
01 01 01 03 01 63 01 74 10 00…01 01     Connect: versions 1 to 3, client "c", token "t", session of 16 bytes,
                                        connection 1
05 03 01 02 aa bb 03 00 01 06 07        Submit, request 3: channel 1, 2 bytes of transactions, 3 places: last,
                                        first, and after node 5, based on revision 7
46 03 01 01 02 6e 6f                    Accepted, for request 3: 1 transaction, then one rejected: "no"
07 04 01 03 61 6e 6e 02 00 05           Present, request 4: channel 1, "ann", who has selected the root and node 5
48 00 01 02 01 03 61 6e 6e 02 00 05     Person: channel 1, person 2 is here: "ann", with the same nodes
47 01 02 02 6e 6f 01 01 69 01 63 01 73 01 61
                                        Error, for request 1: code 2, "no", and log in with issuer "i", client
                                        id "c", scopes "s" and audience "a"
```

## Connecting

`Connect` is the first message, and only the first. The server picks the highest version that both have. The two
version fields of `Connect`, and the `Error` with code 1, stay the same in every version of the protocol, so that
any client and server can find out why they don't understand each other.

The session is a random id that a client keeps for as long as it has changes to send, even if it is restarted. The
connection number increases with every connection of the session. The server only keeps the connection with the
highest number. It closes an older one and handles nothing more from it. If the number of a new one is not higher,
it closes the new one, whose `Connect` was late. Otherwise a
`Submit` that was stuck in the old connection could arrive after the client has opened the document again, and be
stored twice.

If a client gets code 4 on its newest connection, another client has the same session, for example because its files
were copied. It then picks a new session and connects again.

### Logging in

The token in `Connect` is either one that everybody shares, or an access token that somebody got by logging in at a
provider for OpenID Connect. The client doesn't have to know which kind a server wants. If the server accepts logins,
`Error` 2 has these fields after the text:

```
bool true | string issuer | string client id | string scopes | string audience
```

- The client logs in there, asks for a token with that audience, and connects again. It should ask the user before,
  since a server can name any provider.
- Clients only send access tokens over TLS, or to the same computer.
- The server checks tokens as [RFC 9068](https://www.rfc-editor.org/rfc/rfc9068) says, including the audience. While it
  does that, the client waits for `Connected`.
- When the token expires, the server closes the connection with `Error` 2. The client gets a new token and connects
  again, as after any lost connection.
- The server knows the name of somebody who has logged in, and uses it for [presence](#presence), and as the author of
  every transaction and every new comment (SP14) in a `Submit`. The contents of `Create` stay as they are.
- **A name belongs to the first person who came with it** ([SP27](sp27-rights.md#first-who-is-who)). Somebody else with the same one gets a number behind it. `Connected` tells the client all names of its user, so that it also recognizes what they wrote before
  they had another one.
- A session belongs to one person. While there is a connection of the same session for somebody else, the server
  refuses a new one with `Error` 12. Clients don't send the changes of one person with the token of another.

## Creating a document

`Create` has the operations of the new file, without the file header. They can be those of an existing file, with its
whole history. The document must be valid and have an id (SP4), which the client picks for a new one. That includes all
checkpoints (SP12), which the server compares before it stores anything.

If the path exists already, and that document starts with exactly these operations, the reply is `Done`. So a client
that didn't get the reply can send the same message again.

## Opening a document

1. The client sends the last revision it has and the hash there, or revision 0. It can compute the hash, or send the one that it got with
   that revision in the last `Appended`.
2. If the id and hash match, the server starts from that revision. Otherwise it answers with start
   revision 0, and the client discards its confirmed copy. Changes it hasn't sent yet are kept, and so
   is what the user sees until everything has been received. The id can still match, because the server may have
   [removed old history](#removing-old-history).
3. The server tells with `May` what this person may do with the document, see [rights](#rights).
4. It sends everything from the start revision as a series of `Appended`, each holding whole
   transactions, and larger than the size limit only if a single transaction is, and then new ones as they happen.

There is no difference between catching up and following along.

A transaction that makes a `Submit` too large can't be sent. The client treats it as rejected.

If the document has another id than the client's copy, it is a different document. The client then tells the
user that its unsent changes don't belong there, instead of sending them.

## Submitting changes

1. The client applies its own change at once, and queues it. New nodes, names and comments get id aliases (SP5).
   Each transaction has a transaction id (SP1). For each node that is added or moved, the client also remembers
   its [place](#places).
2. When no `Submit` is waiting for a reply, it sends everything in the queue as one, or as much as fits.
3. For each transaction in order, the server
   - replaces aliases with real ids,
   - sets the index of each node that is added or moved to match its place,
   - checks it against the current document (SP6), as far as it knows the operations,
   - and stores it.

   It stops at the first invalid one, and ignores the rest.
4. It writes the accepted ones to permanent storage. Only then does it send `Appended` to every client,
   **including the sender**, followed by `Accepted` to the sender.
5. The client drops a rejected transaction, tells the user, and sends the remaining ones again. If they use
   type, attribute or tag aliases that the rejected one defined, the first of them defines those instead.

If writing fails, the server closes the connections of all clients that have the document open, and reads the file
again when it is opened. It cuts off a last transaction that was not completely written.

A `Snapshot` ([SP13](sp13-snapshots.md)) can be submitted like a transaction. It needs an id as well, and counts as one in `Accepted`. In the text here, "transaction"
includes it.

A transaction without an id, `Checkpoint`, and an alias that is not defined in the same `Submit` are not allowed.

Only the server adds checkpoints (SP12): after a transaction, once there is about 1 MB since the last one. It sends them in `Appended` like
everything else, but not as part of a transaction, so they have no id.

The server keeps the number and order of the operations in a transaction, because the client compares them. It keeps
bytes after the known fields of an operation (SP3), also when it changes the operation.

### Places

An index is wrong when others have added or removed siblings in the meantime. So `Submit` has a place for every
`Add Node` and `Move Node` in its transactions, in order:

| Place | Meaning |
|---|---|
| 0 | Last |
| 1 | First |
| n | After the sibling with id n - 1, which can be an alias |

- The client uses 0 if the node is last where the user put it, also when it is the only one. Otherwise 1 if it is
  first.
- If the sibling is not a child of that parent any more, the index in the operation counts. If that is larger than
  the number of children, the node becomes the last one.
- A client can leave out places, from the end of the list. Then the index counts.
- A node that is moved is not counted as its own sibling.

When two clients add a node last, the later one ends up last. After the same sibling, the later one ends up closer
to it. The client uses the same rules for its queue, so the user sees what the server will do.

### Positions in arrays

`Update Array` and `Splice Array` ([SP10](sp10-binary-and-arrays.md)) have positions, which are wrong once somebody else has inserted or removed
elements before them. Elements have no ids, so nobody can tell where they went. Such a transaction is rejected:

- `Submit` ends with the last revision that the client has received. A revision that doesn't exist is an error, code 3. If the field is
  missing, all positions in arrays count as outdated, unless the same `Submit` sets the array first.
- The server rejects a transaction with an update or splice of an array that a `Set Array` or `Splice Array` **after that revision**
  has changed. Other updates don't matter, because they move nothing.
- Transactions in the same `Submit` know about each other. So a splice doesn't make the next one outdated, and after a `Set
  Array`, all positions in that array are known again.

The client does the same with its queue when it receives a change by somebody else, because only it knows what the user saw:

- It gives up a transaction with an outdated position. If that was not sent yet, it never is.
- If a transaction is rejected or given up, those after it that rely on its splices are given up as well.
- What was given up is not shown any more, and can't be undone. The user is told, as with every rejected change.
- If it receives the document from revision 0 because the server doesn't know its last revision, it looks for the point that it knew in the new
  history: the revision with its last hash, or else its last transaction. Only what comes after that is a change by others. If the
  point isn't there, positions of queued changes are unknown.

A transaction that was sent already can still be accepted after the client has given it up. Then it is a change like that of
somebody else.

### Positions in texts (version 3)

**For version 3 of the protocol.** Edits of ranges in texts, strings and names ([SP19](sp19-texts.md)) are not rejected if others have changed the same text. The server moves their positions past those changes, and also corrects the places of new nodes when a paragraph
was split. The [rules](sp19-texts.md#the-live-sync-protocol-version-3) are part of the protocol then, since clients have to do the same with their queue. Only after somebody has replaced the whole text, the transaction is rejected as for arrays.

### Operations that the server doesn't know

The server stores them as unknown bytes and passes them on, so an application can use newer operations than the
server. But it can't replace aliases in them. So the client compares them with the list in `Connected`, and only sends
one that has an alias once the real id is known. If that is not possible, because the same transaction adds the node,
it treats the transaction as rejected.

Only one `Submit` at a time per document. A second one could otherwise be accepted although it builds on
a rejected one.

## Receiving changes

For each `Appended`, the client applies the operations to its confirmed copy. It may also compute the hash and compare it, to find mistakes
of its own, but it doesn't have to. If the hash differs, or an operation is invalid, the client closes the document and opens it again from revision 0. If that fails as
well, the client and the server disagree about what is valid. The client then stops, tells the user, and keeps the
changes that it hasn't sent.

If the transaction id is that of the first one in its queue, it is the client's own change. It removes it
from the queue, and learns the real id of each alias by comparing the two versions operation by operation.
It replaces the aliases in the rest of the queue, and remembers them for the application.

What the user sees is the confirmed copy with the queue applied on top. A queued transaction that doesn't
fit right now is left out of the view, but stays queued: only the server decides.

## Presence

Who else has the document open, and what they have selected. It is optional for clients, and never stored.

A client sends `Present` for a channel, and again whenever something changes. From the first one on, it hears about
the others who have sent one for the same document: first a `Person` for each who is there, and then one for every
change. When somebody closes the document or the connection ends, the others get a `Person` that is not here. A client
that never sends `Present` gets no `Person`, and nobody hears about it.

- The person is a number that the server picks. It stays the same as long as the channel is open. After connecting
  again, a client is another person.
- The name is what the user wants others to see. It proves nothing, except for people who have
  [logged in](#logging-in): for them, the server uses the name that it knows.
- The ids are real ones. A client leaves out nodes that the server has not confirmed, and sends them once they are. The
  server doesn't check them: a node can be gone, or be unknown to the receiver for a moment, which ignores it then.
- **In version 3,** there can be a selection in texts after the ids, with the revision that it is for. The server and all clients shift it with every change, so nobody sends it again because of typing. See [SP19](sp19-texts.md#cursors).
- A name has at most 256 bytes, and there are at most 1000 ids. More is malformed.
- A client should wait for `Done` before it sends the next one, and then only send the latest state.
- When a client's connection is lost, it doesn't know who is there until it has opened the document again.

A server from before this addition answers with `Error` 5, and the client then doesn't try again on that connection.

## Moving and deleting

[SP18](sp18-move-and-delete.md) has the reasons, and examples.

- **`Move`** gives a document, another file or a directory with everything in it another path. Missing directories in the new path are made. Nothing is ever replaced: if there is something, the answer is `Error` 7. A directory can't be moved
  into itself, `Error` 8.
- **`Delete`** moves it to `.trash/<time>/<old path>`, such as `.trash/20261223T170102Z/team/plan.binc`, with the time in UTC. If that directory exists, it is `20261223T170102Z-2` and so on. **What is in the trash already is removed for
  good,** and the path `.trash` empties it.
- With an id, both only do something if the document at the path has it. The answer comes once it survives a crash.
- Everybody who has a document open that was moved gets `Moved`, also the one who asked. The channel stays open, and nothing else changes. If the document was removed for good, the path is empty, and the channel is closed.
- In the trash, `List`, `Open` and `Submit` work as elsewhere, and `Move` puts something back. The list of the top directory doesn't have `.trash`, and only `Delete` puts something into it.
- Other names with a dot at the start can be refused.

**The server remembers moves,** also when it is started again. If there is nothing at a path, or a document with another id than the client asked for, it looks where that went: it begins with the newest move from that path or from a directory
above it, and follows those that came later than the one before. If that doesn't lead to a document with the id, it tries the next older move. It answers with `Error` 6 and the new path. Moves can be forgotten once they lead to nothing.

- After `Open`, the client uses the new path by itself, and tells the application. After other requests, it is up to the user.
- If a document is gone, the client keeps its copy and all changes that were not sent, until the user puts the document back with `Create`, or discards it. That is also so if there is another document at the path.
- If the reply to `Move` or `Delete` is lost, the client can send it again, with the id if it knows it. A `Move` that is done already is answered with `Done`, or with `Error` 6 and the path that the client wanted. A `Delete` is done if the
  path in `Error` 6 is in the trash, or empty.
- A client can send `Submit`, `Present` or `Close` for a channel that the server has just closed. The answer to the first two is `Error` 6, and to `Close` it is `Done`.

## Following a folder

[SP26](sp26-following.md) has the reasons, and an example.

- **`Follow`** asks the server to tell what changes in a directory, or also in everything below it. The answer is what is there now, and nothing is missed between that and the first `Changed`. If there is no such directory, the answer is an empty `Listing`, and the
  client hears about it once there is one.
- **`Changed`** has what is new, what has other details now, and what is gone. The paths begin after that of the directory. An entry of a directory is there before those in it. What was in a directory that is gone is gone as well, and isn't listed. If the path is empty, that is
  the directory itself, which can come back.
- What is gone comes first, and a client uses the entries in their order. So if a directory was moved away and there is another one now, it comes as gone, and then with what is in it.
- The server sends at most one `Changed` for a `Follow` in a second, with the last state of each entry, and the first one at once. Nothing is sent before it would survive a crash.
- Names that start with a dot, such as `.trash`, are left out, unless they are in the path of the `Follow`.
- A `Follow` ends with `Unfollow` or the connection. A connection can have at most 100. More, or the request id of one that hasn't ended, is `Error` 3.
- After a lost connection, a client follows again, and uses the new `Listing` in place of what it knew.

## Rights

A document `.rights.binc` in a folder says who may do what there. [SP27](sp27-rights.md) has its contents and the reasons. A server can also do without.

- **`May`** comes after every `Opened`, before the first `Appended`, and again when the right changes. A server that has no rights for a document still sends it, so that a client can tell it from an older one, which shows everything to everybody. With 0, the
  channel is closed, and the client keeps its copy, as after `Moved` with an empty path.
- A client treats a number that it doesn't know like the next lower one. 2 is reserved.
- **What somebody may not read isn't there for them.** `Open`, `Move` and `Delete` answer with error 6 and without a path, and lists, `Changed` and `Moved` leave it out. `Create` is refused with error 13 in such a folder, because it must not put anything there.
- **What somebody may read but not change** is refused with error 13. A `Submit` is answered with `Accepted`, with nothing accepted and the reason why the first one was rejected.
- **A `.rights.binc` is changed like any other document.** The server rejects a transaction after which it couldn't be understood, or nobody could change it.

## Losing the connection

If the connection is lost before `Accepted`, the client doesn't know what was stored. It opens the document
from its last revision. Its own transactions, if stored, come back in `Appended` and leave the queue. Only
then does it submit the rest. Nothing is applied twice, and the server only has to remember the session of
each connection.

### Removing old history

The server may replace a document by one with the same id and contents, but without its old history ([SP11](sp11-compaction.md)). It
first closes the connections of all clients that have it open, with `Error` 12. They connect again, and since the hash doesn't match, they get
everything from revision 0.

If the client had sent changes that were never answered, and they don't come back, it looks for the point that it knew, as for
[positions in arrays](#positions-in-arrays). If that is in the history, they were not stored, and it submits them again. If not, they may have been
stored and then become part of the first state. **The client then submits nothing until the user has decided** to send them again,
with new transaction ids, or to discard them.

A server that removes history by age sets the time of submitted transactions and snapshots that have none.

## Not covered yet

- Only changing what is one's own: [SP28](sp28-own-nodes.md), which is not decided.
- Files that other programs change in the folder of a server. Nobody hears of them, neither those who have them open nor those who follow the folder.
- Sending a compact current state instead of the whole history of a large document.
- After an operation that the server doesn't know, it may reject a known one that depends on what that did, such as
  one on a node that it moved. If a later version gets an operation that creates ids, the server may also give the
  same id to something else. Clients that know the operation then can't open the document any more. A rule that
  only `Add Node` and `Define … Name` create ids would prevent that, but it is too early to decide on one.
- Uploading a file that is larger than the largest message.
- Telling the user when a server lost confirmed changes, for example because of a restored backup.
- Finding out in a browser that a connection is dead. Pages can't see or send WebSocket pings.

## Decisions

Everything here is accepted, points 3 to 12 on 2027-01-01.

The two questions from the outline:

1. **A token in `Connect` is enough** for the first version. **Accepted 2026-12-22,** with [logging in](#logging-in),
   which uses this field. There is [more about it](../login.md) for servers and applications.
2. **Paths are part of the protocol**, as in the `binc://` URLs. **Accepted 2026-12-22.**

Writing and testing it led to these additions:

3. **The session and connection number in `Connect`**, with the rule that a new connection replaces the old one. The
   simulator stores a transaction twice without it.
4. **`List` takes a directory** instead of a prefix.
5. **The error codes and message types** above.

And these came from the review of the first complete text:

6. **Places** next to the index, instead of the index alone.
7. **`Create` has contents**, and can be repeated.
8. **A range of versions** in `Connect`.
9. **The addresses**: the schemes, the WebSocket path and subprotocol, and the default ports. 2525 is only what
   binc-rs has been using in its examples; it is not registered.
10. **The list of known operations** in `Connected`.
11. **A client gives up** on a document after failing twice.

And this came from writing the server:

12. **Pings, and the check of the origin**, under Transport.

And this from phase 7, **accepted 2026-12-22**:

13. **[Presence](#presence)**, with `Present` and `Person`. It works with older clients and servers, so it needs no new
    protocol version.

And also **accepted 2026-12-22**:

14. **[Logging in](#logging-in)**, with the fields of error 2 and the errors 11 and 12. Older clients ignore the fields,
    and keep trying after the new errors, so it needs no new protocol version.

**Accepted 2026-12-23**:

15. **[Moving and deleting](#moving-and-deleting)** (SP18), with `Move`, `Delete` and `Moved`, and the path in error 6. Older clients ignore
    `Moved`, and older servers answer with error 5, so it needs no new protocol version.

**Accepted 2027-01-01**:

16. **Names that belong to one person** (SP27), with the names at the end of `Connected`. Older clients ignore them, so it needs no new protocol version.
17. **[Following a folder](#following-a-folder)** (SP26), with `Follow`, `Unfollow` and `Changed`, and the last change as detail 4. Older servers answer with error 5, so it needs no new protocol version.
18. **[Rights](#rights)** for each folder (SP27), with `May` and error 13. Older clients ignore `May`, and show the text of the error, so it needs no new protocol version.
