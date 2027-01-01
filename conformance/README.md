# Conformance suite

Test files that every implementation of binc should read in the same way, with the expected results as
text. Nothing here depends on Rust, except for an optional program that runs the tests.

Everything outside of `v1` follows the [draft of binc v1.1](../docs/spec-proposals/binc-v1.1.md), which is not published yet. Only `texts` is from the [draft of v1.2](../docs/spec-proposals/binc-v1.2.md), so an implementation of v1.1 doesn't need it.

## Test files

Each case in `vectors/` has up to four files:

| File | Contents |
|---|---|
| `.binc` | The file to read |
| `.tree` | The names and nodes after reading it |
| `.info` | What else was found |
| `.hex` | The source of the `.binc` file, with a comment for every operation. Missing for files that were written by a real program. |

| Group | Tests | Proposals |
|---|---|---|
| `v1` | Valid files with the operations of the current specification | SP6 (index of Move Node) |
| `invalid` | Operations that are not valid | SP5, SP6 |
| `transactions` | Transactions, also without operations, and incomplete files | SP1 |
| `extensions` | Fields and operations from later versions, checkpoints, snapshots, the document id, removing attributes, tags, numbers and UUIDs as attributes, comments, and a file after compaction | SP2, SP3, SP4, SP8, SP9, SP11, SP12, SP13, SP14 |
| `arrays` | Binary data, images and arrays, and what is invalid there | SP10 |
| `times` | Times as attributes, and what is invalid there | SP16 |
| `texts` | Texts with formats, edits of ranges in texts, strings and names, and what is invalid there | SP19, for v1.2 |
| `units` | Units of numbers and arrays, and digits behind the point | SP21, SP24 |
| `sources` | Other documents that a document uses, references to nodes, and what is invalid there | SP17 |

An implementation of the current specification should give the right `.tree` for all of `v1`. It also does
for the valid files in `transactions` and `extensions`, if it skips operations and fields it doesn't know,
except `remove-attribute`, where it shows the attributes that were removed, and `tags`, `values`, `value-limits`,
`value-types`, `comments` and `compacted`, where it shows no tags, numbers, UUIDs and comments.

## The .tree format

UTF-8 text, where every line ends with a line feed. First the names, ordered by id. Then the nodes, each
one followed by its attributes, ordered by id, its tags, ordered by id, and its children, in their order. Every level is indented
by one more space.

```
type 1 "list"
attribute 1 "done"
attribute 2 "note"
node 0
 set 2 string "about this document"
 node 1 type 1 name "Shopping"
  node 2
   set 1 bool true
```

- `type` and `name` are left out for the undefined type and an empty name.
- In quoted text, `"` and `\` have a `\` before them. The characters 0 to 31 and 127 are written as `\x` and
  two lowercase hexadecimal digits. Everything else is written as it is.

- Names of tags come after those of attributes: `tag 1 "urgent"`. A tag of a node is ` tag 1`.
- After those come the sources (SP17), ordered by id, with the id of the document, the name and the address: `source 1 818f28ae-f280-4315-9786-79a255ae4f2e "People" "people.binc"`.
- A text (SP19) has its characters in quotes, and then each range that has formats, as its start and length in bytes, with the id and the value of each format: `text "We go" 3+2 3=true`. Neighbours with the same formats are one range.
- The types of values are `string`, `text`, `bool`, `uuid`, `time`, `reference`, `binary`, `image`, `array`, `u8`, `u16`, `u24`, `u32`, `u64`, `i8`, `i16`, `i24`, `i32`, `i64`, `f32` and `f64`. A UUID is
  written in lowercase, as `01234567-89ab-cdef-0123-456789abcdef`. Integers are decimal. Floats are their bytes in lowercase
  hexadecimal, such as `f32 3fc00000` for 1.5, because languages print them differently.
- Data is the number of bytes, also for arrays, followed by the bytes in lowercase hexadecimal, if there are any: `binary 3 00ff10`. If there are more than 64,
  `sha256` and the hash follow instead: `binary 100 sha256 cd00e2…`.
- An image has the number of the format before that: `image 1 4 89504e47`. An array has the type of its elements, its size, and
  then all elements: `array u8 2x3 6 010203040506`. The types are those above, and `f16`.

- A time has the number of its kind, its value, and its zone in quotes, if it has one: `time 2 1799690400000 "Europe/Berlin"`.
- A reference has the id of the source, or 0, the id of the node, and its name in quotes, if it has one: `reference 1 2 "Walter Sobchak"`.

- The unit of an attribute (SP21) is on its own line after that attribute, also if the value is not a number: ` unit 1 "kg"`. If some digits are behind the point (SP24), how many follows: ` unit 1 "EUR" 2`. The value before it is as it is stored, such as `i16 1999`.

After the nodes, there is a line for each comment (SP14), ordered by id. Those that are removed, or whose node is gone, are in it as well:

```
comment 1 node 1 time 1767225600000 author "ann" text "Milk?" resolved
comment 2 node 1 parent 1 time 1767225600000 author "bob" text "Oat milk" edited 1767225600000 removed
```

What is 0 or not set is left out, except the node, the author and the text. `resolved` comes before `removed`.

The largest array in the test files has 2<sup>30</sup> bytes, almost all of them zero. A program may refuse larger ones, but not call them invalid (SP10).

## The .info format

```
problem none
complete yes
revision 3
transactions 1
length 58
hash 27dfa2be…
```

| Line | Meaning |
|---|---|
| `problem` | See below |
| `complete` | `no` if an unknown operation in the part of the file that was used may have changed the document (SP8) |
| `revision` | The number of operations that were used, including transaction operations |
| `transactions` | The number of transactions. An operation outside of a transaction counts as one. |
| `length` | The size in bytes of the part of the file that was used, including the header |
| `hash` | The hash at that revision (SP12) |

The problem is the first of these that applies:

| Problem | Meaning | What is used |
|---|---|---|
| `checkpoint N` | The checkpoint that is operation N doesn't match (SP12). N is the first one, if there are several. | The same as without a wrong checkpoint |
| `invalid N` | Operation N is the first invalid one, counting from 1. That includes operations in an incomplete transaction. | Everything before the transaction with that operation |
| `torn` | The file ends in the middle of an operation or a transaction | Everything before that operation or transaction |
| `none` | | Everything |

## The protocol

`vectors/protocol` has recorded messages of the [live sync protocol](../docs/spec-proposals/live-sync-protocol.md)
between clients and a server. Each `.exchange` file is text, where `#` starts a comment:

| Line | Meaning |
|---|---|
| `file <path> <bytes>` | A file on the server before |
| `<n> > <message>` | A client sends a message on connection n |
| `<n> < <message>` | The client on connection n gets a message |
| `<n> closed` | The server closes connection n |
| `stored <path> <bytes>` | A file on the server afterwards. There are no others. |

Bytes are in hexadecimal. A connection starts with its first line. Lines of the same connection are in order.
Between connections, only this order matters: a client sends a message after everything above it has arrived.

The server has the token `secret`, and its largest message has 1000 bytes. These may differ from the recording:
the name of the server, the list of operations it knows, the times of files, and the texts of errors and of rejected
transactions.
The documents are so small that the server isn't expected to add checkpoints (SP12).

To test a server, start it with an empty directory. Clients have to reach it by TCP:

```bash
cargo run -p binc-conformance -- check-server 127.0.0.1:2526 /path/of/the/directory
```

`cargo test` does that with `binc-server`. To test a client's decoder, `reference/protocol.py` shows what to check.

## Conventions

The [conventions for data](../docs/conventions.md), such as tasks and people, have example files of their own, because they are not a part of the format. `reference/conventions.py` finds what is in them, and `reference/repeating.py` when an event takes place.

## Running the tests

It is easy to write a test that reads the files and compares the text. There is also a program that
does it. It needs a command that takes these arguments at the end:

| Arguments | Result |
|---|---|
| `tree <file>` | Prints the `.tree` text |
| `info <file>` | Prints the `.info` text |
| `copy <file> <output>` | Reads the file and writes the document to another file. That has to be exactly the first `length` bytes of the original. |

The command succeeds even if the file has a problem. For example, with the reader in this folder:

```bash
cargo run -p binc-conformance -- check python3 conformance/reference/binc.py
```

`--only <group>` before the command limits the test to a group, and can be repeated. `--tree-only` leaves
out `info` and `copy`. Without a command, it tests binc-rs, which `cargo test` does as well.

## The reference reader

`reference/binc.py` is a complete reader in about 730 lines of Python, without dependencies. It needs Python 3.14, which has Zstandard. `reference/blake3.py` is a slow, but short BLAKE3. It was written
from the specification and the proposals, independently of binc-rs. As long as both give the same results,
the expected results don't just repeat a mistake in one of them.

`reference/protocol.py` does the same for the protocol: it decodes the recorded messages, follows the documents, and
compares the hashes and the stored files.

```bash
python3 conformance/reference/protocol.py conformance/vectors/protocol/*.exchange
```

## Adding a case

1. Write a `.hex` file.
2. Create the other files. This uses the results of binc-rs, so read them before you trust them.

   ```bash
   cargo run -p binc-conformance -- bless
   ```
3. Check that the reference reader agrees, with the command above.

For the protocol, write the `file` and `>` lines of an `.exchange` file. `bless` adds the others.

A change to an existing `.tree`, `.info` or `.exchange` file means that something works differently than before. That
needs a decision by the spec owner.
