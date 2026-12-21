# Conformance suite

Test files that every implementation of binc should read in the same way, with the expected results as
text. Nothing here depends on Rust, except for an optional program that runs the tests.

Everything outside of `v1` follows the accepted [spec proposals](../docs/spec-proposals/README.md), which
are not in the published specification yet.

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
| `transactions` | Transactions, labels and incomplete files | SP1 |
| `extensions` | Fields and operations from later versions, checksums, and the document id | SP3, SP4, SP8 |

An implementation of the current specification should give the right `.tree` for all of `v1`. It also does
for the valid files in `transactions` and `extensions`, if it skips operations and fields it doesn't know.

## The .tree format

UTF-8 text, where every line ends with a line feed. First the names, ordered by id. Then the nodes, each
one followed by its attributes, ordered by id, and its children, in their order. Every level is indented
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

Other types of attributes, tags and comments are not part of the format yet. They will be added when they
are accepted into the specification.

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
| `complete` | `no` if an unknown operation may have changed the document (SP8) |
| `revision` | The number of operations that were used, including transaction operations |
| `transactions` | The number of transactions. An operation outside of a transaction counts as one. |
| `length` | The size in bytes of the part of the file that was used, including the header |
| `hash` | The hash at that revision (SP4) |

The problem is the first of these that applies:

| Problem | Meaning | What is used |
|---|---|---|
| `checksum N` | The checksum that is operation N doesn't match. N is the first one, if there are several. | The same as without a wrong checksum |
| `invalid N` | Operation N is the first invalid one, counting from 1. That includes operations in an incomplete transaction. | Everything before the transaction with that operation |
| `torn` | The file ends in the middle of an operation or a transaction | Everything before that operation or transaction |
| `none` | | Everything |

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

`reference/binc.py` is a complete reader in about 300 lines of Python, without dependencies. It was written
from the specification and the proposals, independently of binc-rs. As long as both give the same results,
the expected results don't just repeat a mistake in one of them.

## Adding a case

1. Write a `.hex` file.
2. Create the other files. This uses the results of binc-rs, so read them before you trust them.

   ```bash
   cargo run -p binc-conformance -- bless
   ```
3. Check that the reference reader agrees, with the command above.

A change to an existing `.tree` or `.info` file means that files are read differently than before. That
needs a decision by the spec owner.
