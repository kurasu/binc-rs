# SP24: Exact numbers

Status: **proposal** of 2027-01-01, for the spec owner. Nothing is built. Format change: one new operation, which depends on nothing else in v1.2. So it [could also be in v1.1](#v11-or-v12).

A number with digits behind the point that is exactly what somebody typed: 12.50.

## Problem

Money is a `float 64` today. 12.50 becomes 12.5, and 0.1 + 0.2 isn't 0.3. A sum of many amounts can be off by a cent, and two programs that add in another order can disagree.

A whole number of cents is exact. But then every generic tool shows 1250 EUR, and each program has to know which attributes are in cents.

[Units](sp21-units.md#money) left this open, and [expenses](../conventions-ideas.md#12-expenses) wait for it.

## Proposal

### Set Decimal (91)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 8 | int 64 | the number without its point |
| 1 | uint 8 | how many of its digits are behind the point, 0 to 18 |

```
price = 12.50     a4 0b 00 00 00 00 00 00 00 00 04 e2 02
```

- **It is a number like all others.** Its unit is set with [`Set Unit`](sp21-units.md), by the same rules.
- **12.50 and 12.5 are two values,** so what was typed is kept. In comparisons and sorting, they are the same number.
- **More than 18 digits behind the point are invalid.**
- It can be the value of a format in a text. It can't be the element of an array, where 9 bytes for each would be slow to read. A column of money is an array of `int 64`, or a cell for each amount.
- **The largest amount** with two digits is 92,233,720,368,547,758.07.

**Calculating is up to programs.** The format doesn't say how 10.00 is divided by three. A convention for expenses has to, or the shares don't add up.

**If several people edit it,** the last one wins, as for every number. Undo and removing old history need nothing new.

### In programs

| Language | Type |
|---|---|
| Python | `decimal.Decimal` |
| Java | `BigDecimal` |
| Swift | `Decimal` |
| Rust, C++ | a small type in the library, because the language has none |

- Each can hold more than the format, so a library refuses to write what doesn't fit, and never rounds by itself.
- **Who asks for a float gets the nearest one,** so programs that only show or plot numbers need no change.
- The text is `12.50`, in dumps, in the command line and in the explorers. In JSON it is a string, because most readers of JSON make a float out of a number.

## In older programs

They open a document that has one **read-only,** as for every value that they don't know. That is the price of a new type: one amount in a plan, and somebody with an older program can't edit any of it.

[Units](sp21-units.md#in-older-programs) were made so that this doesn't happen. The same is possible here:

| | **Set Decimal** | **A float, and `Set Digits`** |
|---|---|---|
| What it is | A new type of value | The `float 64` stays. An operation that can be ignored says "2 digits behind the point". |
| Exact | Always | If every program rounds to these digits, and up to 15 digits in all |
| Older programs | Read-only | Can edit. They show 12.5, and can write 12.505. |
| What a mistake looks like | The document can't be edited, and the program says so | Nobody notices |

**Suggested: the type.** A missing unit is something that people see. A wrong cent isn't.

## v1.1 or v1.2

The cost is only for programs that are older than the type. So the earlier it comes, the less it costs:

- **In v1.2,** every program for v1.1 can't edit documents with money. They can ignore everything else about it, because units can be ignored.
- **In v1.1,** nobody ever has the problem. There are no such programs yet, and v1.1 isn't published.

Against it: v1.1 has been decided completely, and was supposed not to wait for anything. This is one row in the table of numbers and a few sentences, and it uses nothing from v1.2. Building it in five libraries, with files for the conformance suite, is small, and can be done before or after the text is published.

**Suggested: v1.1.**

## Alternatives

| | Why not |
|---|---|
| **16 bytes instead of 8** | Needed for 18 digits behind the point with large amounts, as some cryptocurrencies count. Everything else fits, and not every language has such numbers built in. |
| **Decimal numbers of IEEE 754** | They are made for this, but hardly any language or processor has them |
| **A text** | Exact, but no tool knows that it is a number |
| **A fraction,** such as 1/3 | Exact for shares as well, but nobody types money like that |

## Questions for the spec owner

| # | Question | Recommendation |
|---|---|---|
| 1 | A type, or a float with digits that older programs ignore? | **A type** |
| 2 | In v1.1, or v1.2? | **v1.1,** since it is the only one of the new ideas that gets more expensive by waiting |
| 3 | Are 8 bytes enough? | **Yes** |
| 4 | Not in arrays? | **Yes.** It can be added when somebody needs it. |
