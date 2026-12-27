# SP21: Amounts and units

Status: **draft** of 2026-12-27, to be decided by the spec owner. Suggested for [v1.2](binc-v1.2.md), so that v1.1 doesn't wait for it. Format change: one new operation. Not implemented.

An exact number with its unit: 12.50 EUR, 300 g, 21.5 °C. There are two ways: **a value that has both,** which comes first here, or [**a unit for any attribute**](#another-way-a-unit-for-any-attribute), which the spec owner asked about on the same day and which is now suggested.

## Problem

- **A floating-point number isn't exact.** 0.1 has no exact form in it, and sums of prices are off by a cent sooner or later.
- **A number has no unit.** With the unit in a second attribute, two people who edit at the same time can turn 100 JPY into 100 EUR. That breaks [rule 5](../conventions.md#5-one-attribute-for-what-belongs-together) of the conventions, and was the reason for the time zone being
  [part of a time](sp16-times.md#why-like-this).
- **As text,** `12.50 EUR` is exact and one value. But no generic tool can sort, add or format it, and each program reads it in its own way: `12,50 €`, `EUR 12.5`.

## One value with both

### Set Amount (91)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | varint | kind |
| 1+ | varint | digits: how many of them are behind the point, 0 to 18 |
| 8 | int 64 | the number without its point |
| 1+ | string | unit, or empty |

It is one more type of attribute value, and setting another one replaces it. 12.50 EUR is the number 1250 with 2 digits.

| Kind | Meaning | Unit |
|---|---|---|
| 1 | Money | The code of the currency in ISO 4217, such as `EUR` |
| 2 | Anything else that is measured or counted | A code of [UCUM](https://ucum.org/ucum), upper and lower case as there: `g`, `kg`, `m/s`, `Cel`, `%`, `kW.h`. Empty for a plain number. |

- **The digits are kept as they were written.** 12.50 and 12.5 are the same amount, but the first one is shown with two digits. For measurements, they also tell how exact somebody was.
- **UCUM** is made for programs, and says how units are put together: `m/s`, `kW.h`, `m2`. It allows remarks in braces, which count as 1: `3 {cloves}`. So counted things need no kind of their own. Its codes aren't for people: a program shows `Cel` as °C.
- **Two kinds,** because the two lists are made by different people, and a tool has to know which one it is. Money is also shown in another way in each country.

### What is valid

- 0 to 18 digits, any number, and any unit. An unknown unit is shown as it is written. Lists of units grow, and nobody should have to check them to open a file.
- **An unknown kind is valid,** with everything as it is, as for [times](sp16-times.md#what-is-valid).

### Calculating

- Amounts of the same kind and unit can be compared and added, exactly.
- **Nothing is converted by itself.** 1 kg and 500 g can be added by a program that knows UCUM. EUR and JPY can't: the rate changes every day, and isn't in the document.
- What is divided has to be rounded. The program decides how, and says so. Three people who split 10.00 EUR pay 3.34, 3.33 and 3.33.

## Text

As in [SP16](sp16-times.md#text), for people, the command line and JSON. It is never in the file.

`12.50 EUR`, `-3 JPY`, `300 g`, `21.5 Cel`, `3 {cloves}`, `0.25`

When it is read, exactly three capital letters are a currency, and everything else is kind 2. The point is always a point. In JSON, the kind can be given. **To check before this is accepted:** whether a code in UCUM also has exactly three capital letters.

## Examples

All set attribute 0 of the root.

| Bytes | Value |
|---|---|
| `a4 10 00 00 01 02 00 00 00 00 00 00 04 e2 03 45 55 52` | 12.50 EUR |
| `a4 10 00 00 01 00 ff ff ff ff ff ff ff 9c 03 4a 50 59` | −100 JPY |
| `a4 0e 00 00 02 00 00 00 00 00 00 00 01 2c 01 67` | 300 g |
| `a4 10 00 00 02 01 00 00 00 00 00 00 00 d7 03 43 65 6c` | 21.5 °C |
| `a4 15 00 00 02 00 00 00 00 00 00 00 00 03 08 7b 63 6c 6f 76 65 73 7d` | 3 cloves |

A small script made them. `binc` of today opened a file with the first one, said that there is an operation that it doesn't know, and refused to edit it, as [SP8](sp8-operation-ids.md) says.

## Another way: a unit for any attribute

The number stays an ordinary attribute, and an operation of its own says what its unit is.

### Set Unit (167)

| Bytes | Type | Payload |
|---|---|---|
| 1+ | varint | Node ID |
| 1+ | varint | Attribute ID |
| 1+ | string | unit, or empty for none |

```
weight = 82.5         Set Float 64   b0 0a 00 00 40 54 a0 00 00 00 00 00
weight is in kg       Set Unit       58 05 00 00 02 6b 67
```

- **The unit belongs to the attribute, and not to one value.** Another number keeps it. It is gone when the attribute is removed, or with an empty unit.
- **It counts for all numbers, and for arrays.** So `values` in kelvin needs nothing else.
- Invalid only if the node or the attribute doesn't exist. Units are codes as above, and three capital letters are a currency.
- **The id is one that older programs may ignore** ([SP8](sp8-operation-ids.md)), like those of comments: the nodes and their values are the same without it. They show 82.5 without "kg", which lacks something but isn't wrong, **and can still edit the document.** With `Set Amount`, it is read-only for them.
- **A program that changes the unit also writes the number,** in the same transaction. Then the later of two edits wins with both, and 100 JPY can't become 100 EUR by accident. Only a program that doesn't know units could still change the number alone.

Tried on 2026-12-27, with a file made by a script: `binc` of today opened it, changed the weight to 83.5, and kept the unit in the file. It refused to remove old history, as it does with everything unknown.

### Compared

| | Set Amount | Set Unit |
|---|---|---|
| Numbers from before, such as an `int` or `float 64` | Have to be converted | Get a unit, and stay what they are |
| Arrays | Need a field by convention | The same operation |
| Older programs | Read-only, and see nothing | Can edit, and see the number |
| Exact decimals, 12.50 | Yes | Not by itself, see below |
| Number and unit always together | Yes, by design | By the rule above |
| 12.50 EUR | 18 bytes | 20 bytes |
| Changing the number later | 18 bytes | 12 bytes |
| In programs | One more kind of value | A second thing next to each value, in undo, comparing, copying, and removing old history |

- **What it doesn't solve is money.** A `float 64` shows 12.50 as 12.5, and 0.1 + 0.2 isn't 0.3. For measurements that doesn't matter. For money, there could be one more type of number, exact and with its digits, but without a unit: `Set Decimal`. It would be useful for other things too, and can come when a program for
  expenses needs it. Then an amount is two general parts instead of one special one.
- **A server has to know it before clients use it.** It replaces the ids of new nodes only in operations that it knows ([SP5](sp5-id-allocation.md)).
- **For a whole attribute name,** such as "`weight` is always kg here", one operation for the document would be enough. But then two currencies in one document need two names, and copying a node loses its unit. Not suggested.

## Alternatives

- **Text by convention,** `12.50 EUR`. Works today in every version, but tools can't calculate with it. It stays right for what people write in a [recipe](../conventions/recipe.md#amounts): "a pinch".
- **A whole number of the smallest unit,** such as cents, and the currency. Every program needs a list of how many digits each currency has, and prices for fuel or electricity have more.
- **A decimal number without a unit.** Solves the first problem only.
- **Decimal floating point of IEEE 754.** Few languages have it.
- **A varint for the number.** Shorter for small ones, but varints have no sign here. 8 bytes are the same as in a time.
- **A list of units in the document,** with ids. Saves 2 bytes for each amount, and needs another operation, as for time zones.

## Limits

- **18 digits together.** Enough for all the money there is, but not for cryptocurrencies that are counted with 18 digits behind the point: only 9 of them fit.
- **Very large and very small numbers** need a unit with a prefix, or an ordinary float 64.
- **Many numbers with one unit** are not many amounts, but an [array with a unit](../conventions/array.md).

## Compatibility

This is about `Set Amount`. Older programs skip the operation and open the document read-only. No file has to be converted. The id 91 is the next one after those of [SP19](sp19-texts.md), and nothing uses it.

The whole operation for 12.50 EUR takes 18 bytes, next to 14 as text. Nothing about it is serial, and it isn't larger than a time.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | One value with both, or a unit for any attribute? | **A unit for any attribute.** It also covers arrays and all numbers that exist, and doesn't lock out older programs. |
| 2 | Does money get an exact decimal number, as its own type? | **Yes, but later,** with the first program for expenses |
| 3 | In v1.2? | **Yes.** Older programs may ignore it, so v1.1 doesn't have to wait for it. |
| 4 | UCUM for units? | **Yes,** by referring to it. Its [license](https://ucum.org/license) allows using it, but not changed copies of its tables. CLDR has names that are easier to read, such as `kilogram`, but longer. |
| 5 | Are the digits of a decimal number kept, 12.50 and not 12.5? | **Yes** |
