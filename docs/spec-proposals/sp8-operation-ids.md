# SP8: Operation ids and unknown operations

Status: **accepted** 2026-12-21, not yet in the specification. Format change: none. New in this round; it was not in the roadmap.

## Problem

A reader can skip an operation it doesn't know, because the size is given. But it can't tell what it
missed. Skipping a checksum is harmless. Skipping "remove attribute" leaves a wrong value on screen, and
an app that then edits and saves builds on a wrong state.

Experiments also need ids that will never clash with an accepted operation.

## Proposal

| Ids | Use | A reader that doesn't know the id |
|---|---|---|
| 1–9 | v1 operations | – |
| 10–159 | Future operations that change the document | must treat its view as incomplete |
| 160–191 | Future **informational** operations | may ignore it |
| 192–204 | Experimental. Never in a released format | must treat its view as incomplete |
| 205 and up | Unassigned | must treat its view as incomplete |

**Informational** means that the resulting nodes, names, attributes and types are the same whether or
not the operation is processed.

A reader whose view is incomplete should say so and open the document read-only. It must still keep the
unknown operations if it copies the file.

A server doesn't edit, so this doesn't apply to it. It stores operations it doesn't know as they are, and
passes them on.

All ids up to 204 take one byte.

Assigned so far: 160 is a transaction (SP1), 161 a checksum (SP4).

## New operations

*Added after the review of the live sync protocol, for the spec owner to confirm.*

**Only `Add Node` and the `Define … Name` operations create ids.** No later operation creates a node, and one that
defines another kind of name gives those ids a dictionary of their own. A new field of an existing operation doesn't create ids either.

Otherwise a server that doesn't know the operation would give the same id to the next new node. A program that does
know it would then find that node invalid, and could never open the document again.

## Effect on binc-rs

binc-rs has been using ids from 0x10 to 0x6F for its experiments (tags, comments, snapshot, checksum,
more attribute types). Most of them change the document, and fall in the right range already. `Snapshot`
(0x10) and `Checksum` (0x11) are informational. They are replaced by 160 and 161, see SP1 and SP4.

## Ids 8192–8395

The spec reserves these for "server/internal" use. That was a placeholder without a purpose, so the
reservation can be removed from the spec.
