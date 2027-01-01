# SP4: Document identity

Status: **accepted** 2026-12-21, part of the [draft of v1.1](binc-v1.1.md). Format change: one conventional attribute.

## Problem

A path doesn't identify a document. If a file is deleted and a new one is created at the same path, a client
that reconnects continues with the wrong history.

## Proposal

A string attribute on the root node named `binc.id`, holding a UUID in its usual text form
(`xxxxxxxx-xxxx-…`). This follows the existing convention that metadata is stored in the root node, and
needs nothing beyond v1.

- It is set in the first transaction and never changed. It is optional; a file without it has no identity
  until it is shared.
- A copy meant to continue as a separate document gets a new id.

Names starting with `binc.` would be reserved for the spec.

## Compatibility

v1 readers see an ordinary attribute.

## The hash

The hash of a document is **BLAKE3 with checkpoints,** which is [SP12](sp12-checkpoints.md).

This proposal had another one at first: a chain of SHA-256, where the hash after each operation was made from the one before it, and an operation `Checksum` to store it. SP12 replaced both on 2026-12-22,
because the work grew with the history and could only use one core. No program had written the operation. Where other pages compare something with "the hash of SP4", they mean this one.
