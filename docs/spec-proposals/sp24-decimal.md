# SP24: Exact numbers, as a part of units

Status: **accepted** by the spec owner on 2027-01-02, as a part of [v1.1](binc-v1.1.md), together with units. It is [their idea](#changes): the unit says how many digits are behind the point. Implemented in binc-rs, its command line and its explorer. Format change: one more field in [`Set Unit`](sp21-units.md), which existing files don't need.

A number with digits behind the point that is exactly what somebody typed: 19.99 EUR.

## Problem

Money is a `float 64` today. 12.50 becomes 12.5, and 0.1 + 0.2 isn't 0.3. A sum of many amounts can be off by a cent, and two programs that add in another order can disagree.

A whole number of cents is exact. But then every generic tool shows 1999 EUR, and each program has to know which attributes are in cents.

## Proposal

### One more field in Set Unit (167)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | string | unit, or empty for none |
| **1** | **uint 8** | **how many digits are behind the point. If it is missing, 0.** |

```
price = 1999               Set Int 16   b6 04 00 00 07 cf
price is in EUR, with 2    Set Unit     58 07 00 00 03 45 55 52 02
```

Everybody sees 19.99 EUR.

- **The value stays an ordinary whole number.** There is no new type, and adding amounts is adding whole numbers.
- **It counts for whole numbers, and for arrays of them.** So a column with a million prices is an array of `int 64` with one unit. For floats it means nothing, since they have their own point.
- **Without a unit, the unit is empty:** a version such as 1.10, or a grade. `Set Unit` with an empty unit and 0 digits removes both, as an empty unit does today.
- **12.50 stays 12.50,** because the digits belong to the attribute and not to the single number.
- **Every number of digits is valid,** or older programs, which ignore this, would accept files that others don't. More than 18 make no sense with 64 bits.
- **The largest amount** with two digits is 92,233,720,368,547,758.07.

### The rules stay the same

Those of SP21 cover it already, if "the unit" means both:

- **Whoever writes a number that has a unit also writes the unit,** in the same transaction. So two people who edit at once never mix 1999 with the digits of somebody else.
- **Changing only the digits changes what the number means:** 1999 becomes 1.999. A program that wants more digits writes the new number as well.
- Undo, removing old history, copying and comparing treat them as one thing.

**Calculating is up to programs.** The format doesn't say how 10.00 is divided by three. A convention for expenses has to, or the shares don't add up.

### In programs

This is where mistakes can happen, so the libraries have to make the right thing the easy one:

| A program asks for | It gets |
|---|---|
| an exact number | 19.99: `Decimal` in Python and Swift, `BigDecimal` in Java, and a small type in Rust and C++ |
| a float | 19.99, the nearest one |
| **a whole number** | **nothing, as for a text.** Never 1999, because whoever asks for it has probably not thought of the digits. The digits are 0 everywhere else, so nothing changes there. |
| the value as it is stored | 1999, and the unit with its digits |

- The text is `19.99` in dumps, in the command line and in the explorers. In JSON it is a string, because most readers of JSON make a float out of a number.
- When somebody types `20` in a field with two digits, it is stored as 2000. With `19.999`, the program asks.

## What goes wrong in older programs

They ignore the unit, and can still edit the document. That was the point of making it an operation that [may be ignored](sp21-units.md#in-older-programs). With digits, the price is higher:

| | Without the unit, somebody sees | If they type 20 |
|---|---|---|
| `weight` = 82.5 kg | 82.5 | 20 kg, which is what they meant |
| `price` = 19.99 EUR | **1999** | **0.20 EUR** |

Something that is a hundred times wrong is worse than something that is missing, and nobody is told.

**This only happens if there are programs that don't know units.** So:

| | |
|---|---|
| **Units in v1.1** | Then every program for v1.1 has to show the digits, and the problem never exists. The text needs one more operation and about half a page. Units are decided, built and tested in all five libraries, and nothing in them needs the texts of v1.2. |
| **Another id for a unit with digits,** which may not be ignored | Older programs open such documents read-only. Safe, but there are two operations for one thing. |
| **As it is, in v1.2** | The table above, for every program that was made for v1.1 |

**Suggested: units in v1.1, with the digits.** That changes the decision of 2026-12-27 that units are for v1.2. The reason for v1.2 was that texts take longer to decide, and that isn't true for units.

Programs for v1 don't know most of what v1.1 adds, so they are no reason for or against it.

## Compared with a type of its own

The first draft had `Set Decimal`, a new type of value with its digits.

| | **Digits in the unit** | **A type of its own** |
|---|---|---|
| New in the format | One field | One operation |
| Arrays of exact numbers | **Yes** | No, or 9 bytes for each element |
| Two currencies with other digits, such as EUR and JPY | The digits come with the unit, where they belong | Each value has its own |
| The value and its digits | In two operations, which a program has to write together | In one, and can't come apart |
| A program that ignores it | Is wrong by a factor of 100 | Opens the document read-only |

**With units in v1.1, the digits in the unit are the better one.** Without that, the type is.

## Other alternatives

| | Why not |
|---|---|
| **The digits follow from the currency:** EUR has 2, JPY has 0 | Nothing new in the format. But every program needs the list, which changes, prices of fuel have 3, and it only works for money. |
| **A unit that means cents** | UCUM has nothing for it, and it would only be a name for the same thing |
| **Digits for floats as well,** as a hint for showing them | Then the same field would mean two things. A program can already round what it shows. |
| **Negative digits,** for thousands | Nobody has asked for it. `kEUR` can be a unit. |
| **A text,** such as `"19.99"` | Exact, but no tool knows that it is a number |

## Questions

**Accepted by the spec owner on 2027-01-02,** all as recommended:

| # | Question | Decision |
|---|---|---|
| 1 | Are the digits a field of `Set Unit`, and the value an ordinary whole number? | **Yes** |
| 2 | Do units move to v1.1? | **Yes.** Otherwise, older programs are wrong by a factor of 100. |
| 3 | Only for whole numbers, and arrays of them? | **Yes** |
| 4 | Is an empty unit with digits allowed, for numbers without a unit? | **Yes** |
| 5 | Do the libraries refuse to give such a number as a whole number? | **Yes** |

## Details decided while it was built

- **The digits are only written if there are any.** So `Set Unit` without them has the same bytes as before.
- **Typing a type with digits:** `price:decimal=12.50` in the command line stores an `int 64` with as many digits as were typed. The explorer has the type "decimal" as well, which starts with two.
- **The same attribute of another node** gets the same number of digits when somebody types a number, as it gets the same type. It doesn't get the unit, because it can be other money.
- **When a program sets a whole number** and the attribute has two digits, 20 is stored as 2000 in Python, Java, C++ and Swift, as if it had been typed. A float has a point of its own, so the digits are 0 then. Every library also has a way to set what is stored. In Rust, `set_attribute` is that one, and `set_decimal` is for exact numbers.
- **In JSON,** the number is text, with its digits next to it: `{"type": "i64", "value": "19.99", "unit": "EUR", "digits": 2}`.

## Changes

- 2027-01-02: The spec owner accepted it, with units in v1.1.

- 2027-01-01: The first draft was a type of its own, `Set Decimal`. The spec owner had the idea that the unit defines an optional size of the part behind the point.
