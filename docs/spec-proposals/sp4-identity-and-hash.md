# SP4: Document identity

Status: **accepted** 2026-12-21, part of the [draft of v1.1](binc-v1.1.md). Since 2027-01-01, the id is a UUID of 16 bytes instead of a text. Format change: one conventional attribute.

## Problem

A path doesn't identify a document. If a file is deleted and a new one is created at the same path, a client
that reconnects continues with the wrong history.

## Proposal

An attribute on the root node named `binc.id`, holding a UUID, which `Set UUID` (66) sets. This follows the existing convention that metadata is stored in the root node.

- It is set in the first transaction and never changed. It is optional; a file without it has no identity
  until it is shared.
- A copy meant to continue as a separate document gets a new id.

Names starting with `binc.` would be reserved for the spec.

## Compatibility

`Set UUID` is new in v1.1. A reader that only knows v1 shows a document with an id, but can't edit it, because it doesn't know what the operation has changed ([SP8](sp8-operation-ids.md)).

**Documents from before 2027-01-01** have the id as a text, which doesn't count any more. `binc repair` writes a file in which it is a UUID, and the same one, so references to the document still find it.

## Why not a text

At first it was one, in the usual form `xxxxxxxx-xxxx-…`, because that needs nothing beyond v1. But a UUID has many spellings: capital letters, braces, `urn:uuid:`, or no hyphens, and the libraries didn't accept the same ones. So for one
program a document had an id, and for another it had none. As 16 bytes there is only one form, which is also what sources ([SP17](sp17-references.md)), transactions ([SP1](sp1-transactions.md)) and the protocol use, and it needs 21 bytes less.

## The hash

The hash of a document is **BLAKE3 with checkpoints,** which is [SP12](sp12-checkpoints.md).

This proposal had another one at first: a chain of SHA-256, where the hash after each operation was made from the one before it, and an operation `Checksum` to store it. SP12 replaced both on 2026-12-22,
because the work grew with the history and could only use one core. No program had written the operation. Where other pages compare something with "the hash of SP4", they mean this one.
