# SP20: The version number in the file

Status: **accepted** by the spec owner on 2026-12-27. Part of the [draft of v1.1](binc-v1.1.md). Format change: none. binc-rs already does this.

## Problem

The header of a file has a version number, which is 1. The specification doesn't say when it changes, nor what a program does with another number. Should files with operations of v1.1 have another number there?

## Decision

**It stays 1.** The number says how a file is built, and not which operations are in it.

- It only changes when an older program could no longer tell where one operation ends and the next one starts, for example because the header of operations is another one.
- A program refuses a file with a higher number than it knows, and says that it needs a newer version.

What a program can do with a file depends on the operations in it. That is the rule in [SP8](sp8-operation-ids.md): unknown operations with the ids 160 to 191 can be ignored. With any other unknown one, the program shows what it knows, and opens
the document read-only.

## Why not 2

- A document that only uses basic operations can be opened by every program, however old. With a 2, it would be refused for no reason.
- The number would have to be changed in the file as soon as somebody uses a newer operation. Everything else in a file is only added at the end.
- The same question would come back with every version. With [v1.2](binc-v1.2.md), only documents that contain a text are affected.

The price is that a program only finds out while it reads the file that it doesn't know everything. It reads the file anyway.
