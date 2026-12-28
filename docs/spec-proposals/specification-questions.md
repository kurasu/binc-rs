# Questions about the text of the specification

The [draft of the specification of v1.1](../specification-v1.1.md) was written on 2026-12-27 from the proposals. This page has what they leave open, for the spec owner.

It is the published text of v1 (commit `82c3cae`) with as few changes as possible: 7 of its 140 lines are different, and everything else is added. This shows the difference, if the `binc` repository is next to this one:

```bash
git -C ../binc show 82c3cae:SPECIFICATION.md | diff -u - docs/specification-v1.1.md
```

## To be decided

The draft says what binc-rs does today, except where noted.

| # | Question | Today | Suggested |
|---|---|---|---|
| 1 | **Is an id of an attribute, type or tag "used" if it only appears on a node, and has no name?** SP5 says that a new one gets the number after the highest one that was ever used. | binc-rs only looks at ids with a name. If attribute 0 is on a node without a name, the next new attribute also gets 0, and replaces that value. **The draft says otherwise.** | Yes, it is used. Correct binc-rs, where the server gives out ids in the same way. |
| 2 | **What if an operation is only invalid because an unknown one came before it?** For example, a later version has an operation that adds a node, and then the node gets a name. | An invalid operation, so programs report damage | The program stops there as well, but says that it needs a newer version. The conformance suite stays as it is. |
| 3 | **May a program write to a file with an invalid operation, or a checkpoint that doesn't match?** SP6 and SP12 only say that it reports that. | binc-rs never overwrites one by itself | "Should not, unless the user decides", as in the draft for invalid operations. The same for checkpoints, which the draft leaves open. |
| 4 | **What if `binc.id` is not a UUID?** SP4 doesn't say. | It counts as if there were none, and the file is valid | Keep that, and say it in the text |
| 5 | **What if the highest id, 2<sup>31</sup> − 1, is used?** One valid operation can do that, and there is no next id then. | Nothing can be added any more | Keep that, and say it in the text. A server could refuse ids with large gaps in documents that are uploaded. |

## What the draft adds

No proposal says these. All readers do it like this, so the text does as well. Whatever is wrong here can still be changed.

| Section | Addition |
|---|---|
| Other IDs | The first id for attributes is 0. SP9 only says it for tags. |
| File Header | A version lower than 1 is refused, too. SP20 only has higher ones. |
| Transaction, Incomplete Files | If something is inside of a transaction that is not allowed there, that operation is the invalid one, and not the transaction. An invalid operation is also reported if its transaction is incomplete. |
| Names | Two ids can't both have the empty name. |
| Set UUID and Numbers | A program keeps the bytes of a NaN. |
| Array Elements | Bools in arrays can have any byte, which is kept. Everything but 0 is true, as for `Set Bool`. |
| Array Compression | A frame can't have a dictionary id, also not 0, which RFC 8878 allows as "none". |
| Array Compression | With compression 2, the distance is there even if the array has no elements. |
| Invalid Arrays | A dimension stays below 2<sup>63</sup> also after a splice, if there are no elements. |
| Checkpoint | Only checkpoints in the part of the file that is used are checked. |
| Compaction | Compaction keeps the sources, and the highest comment id. SP11 is older than the first, and SP14 has the second. |

## How it was checked

- **The examples** are one file. The test `conformance/tests/specification.rs` reads them from the text, and compares the document, the hash, the list of operations and the links.
- **A third reader,** in Python, was written by an agent that had only the text of the draft and the format of the results. It had the right result for 351 of the 352 `.info` and `.tree` files without texts. The last one was
  not about the specification: the page about the test files didn't say that a comment on the root has `node 0`. It says that now.
- **Random files:** binc-rs and the reference reader had the same result for 90,000 of them, and the third reader and the reference reader for 64,000, after that difference was taken out.
- What the third reader had to guess is in the text now, or in the tables above. Four test files were added for it.

- **After that,** the text got its present form, which has the rules in other places and in fewer words. The examples were tested again, but nobody has written another reader from this form.

What a **writer** should do was only compared with the proposals and binc-rs by reading, and not tested like this.
