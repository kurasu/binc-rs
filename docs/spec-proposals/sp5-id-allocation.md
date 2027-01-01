# SP5: Id allocation

Status: **accepted** 2026-12-21, part of the [draft of v1.1](binc-v1.1.md). Format change: none. It adds rules for writers, and reserves a range of ids for protocols.

## Problem

Two clients that edit the same document at the same time both add "the next node", with the same id. The
same happens with ids for types and attributes.

The spec says that ids should be contiguous, start from 1, and not be sparse, because an implementation may
store nodes in a flat vector. binc-rs does exactly that. Any solution should keep it true.

## Proposal

### In files

- A new node gets the id after the highest node id **ever used** in the file, including removed nodes.
  The same goes for new type and attribute ids, and those of comments (SP14), each counted on their own.
- Names are unique within a dictionary. To use a type or attribute by name, a writer first looks for an
  existing id with that name.
- Ids from 2<sup>31</sup> up are never used in a file.

### Id aliases (for protocols)

Ids from 2<sup>31</sup> to 2<sup>32</sup> - 2 are **aliases**. A client picks one for each thing it
creates, and uses it right away, without waiting for the server. The server assigns the real id when it
accepts the change:

- `Add Node` with an alias gets the next free node id, and `Add Comment` the next free comment id.
- `Define … Name` with an alias gets the existing id if the name is already defined, otherwise
  the next free id.
- `Set Source` ([SP17](sp17-references.md)) does the same, where the `binc.id` of the other document takes the place of the name.
- Every later use of the alias in the same submission is replaced to match. An unknown alias is invalid.

So when two clients define "color" at the same time, both end up using one id.

## Consequences

- Files stay contiguous, apart from ids of nodes that were removed again.
- A client can create any amount while offline.
- The server rewrites ids in the operations it receives. This takes a decoder it needs anyway to
  validate them.
- **An alias keeps working in the client that made it.** The client library remembers which real id it
  stands for, for as long as the document is open. An application can hold on to it, for example for the
  selection, and doesn't have to know that a real id was assigned.
- Aliases mean nothing outside that client. The library translates them before it sends anything, and an
  application that stores an id or shows it to others has to ask for the real one.
- Two ids can stand for the same node, so an application must compare them through the library.

## Alternative considered

Leases: the server gives each client a block of ids, so no aliases are needed. But the files
become sparse, which the spec advises against, the leases have to be stored so that they survive a
restart, and an offline client can run out.

## Compatibility

No change for readers. Existing writers already follow the rules or come close:
- The Java implementation starts again from id 1 when it adds a node to a document it has loaded, which
  collides with existing nodes. That is a bug under the current spec as well.
- Files that define the same name for two ids become invalid (SP6).
