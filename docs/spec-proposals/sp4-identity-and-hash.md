# SP4: Document identity and hash

Status: **accepted** 2026-12-21, not yet in the specification. **Only the identity is still valid.** The hash and the checksum were replaced by [SP12](sp12-checkpoints.md) on 2026-12-22, and are
only here for the reasons. Format change: one conventional attribute.

## Problem

- **Identity.** A path doesn't identify a document. If a file is deleted and a new one is created at the
  same path, a client that reconnects continues with the wrong history.
- **Integrity.** If two copies drift apart, through a bug or a damaged file, nothing notices. The
  difference in move semantics between Java and Rust (SP6) went unnoticed for this reason.

## Proposal

### Identity

A string attribute on the root node named `binc.id`, holding a UUID in its usual text form
(`xxxxxxxx-xxxx-…`). This follows the existing convention that metadata is stored in the root node, and
needs nothing beyond v1.

- It is set in the first transaction and never changed. It is optional; a file without it has no identity
  until it is shared.
- A copy meant to continue as a separate document gets a new id.

Names starting with `binc.` would be reserved for the spec.

### Hash (replaced)

Each revision has a hash that covers everything before it. With SHA-256 as `H`:

- `h(0) = H(file header)`, the 8 bytes `62696e63 00000001`
- `h(n) = H(h(n-1) || bytes of operation n)`, the complete operation including id and size

The bytes are used as they are in the file, so a tool that copies operations must not re-encode them.

Two copies are the same up to revision n if their `h(n)` are equal. To continue from any point, a program
only has to store 32 bytes.

### Checksum operation (replaced)

Informational. Its data is the 32 bytes of `h(n-1)`, where n is its own revision: the hash of everything
before it. A reader can check it to detect damage. How often to write one is up to the writer.

Operation ID: 161, which is now `Checkpoint`. It replaced the experimental `Checksum` in binc-rs.

## Alternative considered

BLAKE3, which binc-rs has as a dependency. It is faster, but SHA-256 is in the standard library of Java,
Python, Go and others, and built into browsers. That fits the goal that a single developer can implement
binc in a short time. Files are hashed once when loaded, so speed matters little.

## Compatibility

v1 readers see an ordinary attribute, and skip the checksum.

## Test vector (replaced)

For the file in SP1:

| n | h(n) |
|---|---|
| 0 | `827d3184ca154ef7ff253286b5835b56bc25ca21acdeb4e6a85a0778f000dc27` |
| 1 | `c658cb66066e0ebb51fadf178755d74f5eebce34a34d67e02753b869f81b40a0` |
| 2 | `5a6ba76250b59f5b0ec2aad52498bc68d353c6b54cec97dba434833853ffddf8` |
| 3 | `3a69267765627000d804779b0a07b721fce80832dc708622eb324cbd5c99fdb3` |
