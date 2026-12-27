# SP17: Sources and references

Status: **accepted** by the spec owner on 2026-12-23, as proposed. Part of the [draft of v1.1](binc-v1.1.md). Format change: two new operations.
Implemented in binc-rs. What became clear while building it is [below](#details-from-building-it).

A document can name other documents as its **sources,** and refer to their nodes. The idea is from the first drafts of binc, which had names for operations such as `AddSource` and `AddNodeFromSource`, but
nothing that described them. This page explored it first.

## What it is for

The people of a team are in one document, and somebody looks after it with an address book. A planning tool has its own documents, and only needs to know those people, to choose who does what. It doesn't
change them.

```
team/people.binc                 team/plan.binc
  #1 Walter Sobchak  ◄───────┐     source 1: "People", people.binc
  #2 …                       │     #4 Book a room  assignee = node 1 of source 1
                             └───────────────────────┘
```

The same helps for tags that several projects share, a library of parts, or a calendar that shows the events of several documents.

## Four ways to do it

| | A document has | Good | Bad |
|---|---|---|---|
| **A. An address in each reference** | `binc://host/people.binc#1` | Simple, and nothing new in the format | If the document moves, all references are wrong. Nobody can tell which documents belong together, so a tool can't offer the people to choose from. |
| **B. Sources, and references to their nodes** | A short list of other documents, and references that use it | One place to change an address. A tool knows what to open, and can offer all people in it. | Two new operations |
| **C. Nodes of others in the tree** | Nodes that stand for others, with everything below them, such as `AddNodeFromSource` | A document can be put together from parts | What is in the tree, and what can be edited, then depends on something that may be missing |
| **D. One space of nodes** | Every operation can use nodes of the sources, also to change them or to add nodes to them | Most powerful | **Whether an operation is valid depends on other documents** |

**Suggested: B,** in a way that C can be added later.

**Why not D.** Everything in binc relies on this: a document can be read, checked and changed on its own. The hash, undo, compaction, and a server that accepts changes for one document all need it. If a node of a source could be a parent, the
document would be damaged when the source isn't there, or when somebody else removes that node.

**Most of C and D follows from B.** A node of our own can have a reference to a node elsewhere, and its own attributes and children. A participant of an event is one: it refers to a person, and has an answer to the invitation. So a document can
add something to the nodes of others without changing them. `AddNodeFromSource` is then an ordinary `Add Node` with a reference, and a tool may show what is in the source below it. When that is needed, it is a convention, and not a new operation.

**v1 doesn't have to change.** Only D would need that, since `Add Node` and the others have one number for a node. The problem of D is not the bytes, though, but what they would mean.

## Proposal

### Set Source (33)

Adds a source, or changes the name and address of one. It is the id that `AddSource` had in the first drafts.

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Source ID, from 1 |
| 16 | bytes | its `binc.id` (SP4) |
| 1+ | string | name for people, such as `People` |
| 1+ | string | address, or empty |

- **Sources are like the names of types:** the document has one list of them, their ids are counted on their own, and new ones get the next number (SP5). Two sources can't have the same `binc.id`. If two people add the same one at the same time, the server makes it one,
  as with names. An existing source can't get another `binc.id`.
- **A source is never removed,** since references can use it. One without an address isn't opened.
- **The address can be relative** to that of this document, such as `people.binc` or `../people/all.binc`, or a whole one, `binc://host/people.binc`. It is percent-encoded, as in a URL. A folder with documents that belong together can then be moved, or copied from a server to
  a disk, and everything is still found.

### Set Reference (86)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | Source ID, or 0 for this document |
| 1+ | varint | the node that is meant. 0 is the root, which stands for the whole document. |
| 1+ | string | name, or empty |

It is one more type of attribute value. Setting another value replaces it.

- **The name** is shown when the node can't be found or read, such as `Walter Sobchak`. It is what it was called when the reference was made. In the same document, it is usually empty.
- **Several references** are a node for each, as other lists. Two people can then add one at the same time, and each can have more attributes.
- **Why the format has to know them:** somebody who adds a person while offline has only an alias for it (SP5). The server replaces aliases in operations, but can't know that a number in an attribute is one. And when nodes are copied, tools can
  correct the references.

### What is valid

- The source has to be in this document, or be 0.
- **The node doesn't have to exist,** also in the same document. It can be removed later, and undo and compaction have to be able to write the reference again. In another document, nobody could check it.
- Ids are below 2<sup>31</sup> in the file. An alias for a node of another document can't be used, so an application waits until that server has confirmed it.

Node ids can be used for this, because a node keeps its id when it is moved, and it is never used again after it was removed, also after compaction (SP5, SP11).

## What programs do

- **They open sources like any other document,** next to this one, and get changes as they happen. The document on its own never needs them.
- **Read only.** A program doesn't change a source because of a reference. Editing a person means to open that document, with its own undo and its own rights. A change in both at once is not possible, because each document has its own history.
- **Sources of sources are not opened.** So circles are no problem.
- **They check the `binc.id`** of what they find at the address. If it is another one, the source counts as missing.
- **If a source is missing,** or somebody may not read it, the names in the references are shown, and new ones can't be chosen. Rights are only those of the server for each document. Whoever may read the plan doesn't get to see the people by that.
- **They ask before they open something elsewhere.** Whoever runs a server sees who reads a document there, so a document could be used to find that out. Without asking, a program opens sources on the same server, and for a local file, those in the same
  folder and below it. For others it asks once, and remembers the answer on that computer, not in the document. **A document from a server never makes a program open a local file.**
- **Copying nodes:** a reference to a node that is copied along points to the copy. If others go to another document, the old one becomes a source there.

## Details from building it

These follow from the proposal, but it did not say them:

- **If two people add the same source at the same time** with different names or addresses, the later one counts, as with any other change.
- **An alias in a reference** (SP5) has to be one that the server knows: of a node that was added in the same submission, also if it was removed again since. Otherwise the submission is invalid. A node that was
  removed before is meant by its id, as any other.
- **A relative address never starts with `/`,** because that would mean different things in files and on servers. It can't lead out of a server with `..`, and `?` and `#` have to be percent-encoded.
- **A link in the folder that leads elsewhere** counts as elsewhere.
- **A document without a `binc.id` can't be a source.** The program doesn't write one into it, since sources are only read.
- **A copy of a file at another place** has the same relative addresses, so it only finds sources that were copied along.

**In `binc-repo`,** `open_source` opens one. A file is read without locking it, and looked at twice a second for changes by others. While it is only half written, or gone, the state before stays.

## What was tried before

On 2026-12-23, with `binc-server` and `binc-repo` as they are. The address of the source was an ordinary attribute, since the operations don't exist yet:

| | |
|---|---|
| A plan finds and opens `people.binc` next to it, with 10,000 people (473 kB) | 26 ms |
| Somebody gives a person another name, until the plan sees it | 11 ms |
| No server, and the planning tool was started again: both documents from the stored copies | 8 ms |
| The folder of the server opened as local files | The people were found, with the same relative address |
| 30 small sources at once | 8 ms, with a connection for each |

Everything was on one computer, so a real network adds its delay. So nothing in the protocol has to change for this.

**One problem with local files:** a program locks each file that it opens. While a planning tool has `people.binc` open as a source, the address book could not save it. So `binc-repo` needed a way to open a file only for reading, and to read it again when it
has changed. It has that now.

## What it can't do

- **If a node moves to another document,** references still point to the old one.
- **If a file is copied and both are edited,** with the same `binc.id`, a node id can mean different things in them. The same is true if a new node is undone in a file, and another one gets its id. The name makes it possible to notice. SP4 says that a copy that goes its
  own way gets a new `binc.id`.
- **Finding everything that refers to a node** means to look through all documents that could.

## Alternatives in the details

- **Links as nodes with a `uid`,** as in the first draft of the [conventions](../conventions.md). They need no change to the format, but only programs that know the convention can follow them, and finding the target means looking through the document.
- **No `binc.id`,** only the address. Then a program can't notice that there is another document now, or find one that was moved.
- **A source that stays at one version,** such as a snapshot (SP13) of a library, so that nothing changes under a document. Useful, but the other document has to keep that version when it removes old history. It can be added later as a field at the end (SP3).

**Not part of this:** references to large media. They need a hash of the contents, and belong to a proposal of their own.

## Examples

| Bytes | Operation |
|---|---|
| `de 24 01 81 8f 28 ae f2 80 43 15 97 86 79 a2 55 ae 4f 2e 06 50 65 6f 70 6c 65 0b 70 65 6f 70 6c 65 2e 62 69 6e 63` | Source 1 is "People", at `people.binc` |
| `a9 13 01 00 01 02 0e 57 61 6c 74 65 72 20 53 6f 62 63 68 61 6b` | Attribute 0 of node 1 refers to node 2 of source 1, "Walter Sobchak" |
| `a9 05 01 00 00 02 00` | The same for node 2 in this document |

## Compatibility

v1 readers skip both. Programs from before open such documents read-only. No file has to be converted: nothing has ever written the id 33.

## Decided

| # | Question | Decision |
|---|---|---|
| 1 | A list of sources in the document, and references that use it? | Yes (B). Not an address in each reference. |
| 2 | May operations use nodes of a source directly, such as adding something to them? | No (D). A node of our own that refers to it does the same, and the document stays complete on its own. |
| 3 | Are sources only read? | Yes. Whoever wants to change a person opens that document. |
| 4 | Relative addresses? | Yes, so that a folder can be moved |
| 5 | Ask before opening sources elsewhere? | Yes, once for each |
| 6 | Show the contents of a source inside of the tree? | Later, as a convention |
