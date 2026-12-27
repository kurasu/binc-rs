# SP21: Amounts

Status: **draft** of 2026-12-27, to be decided by the spec owner. Suggested for [v1.2](binc-v1.2.md), so that v1.1 doesn't wait for it. Format change: one new operation. Not implemented.

An exact number with its unit, as one value: 12.50 EUR, 300 g, 21.5 °C.

## Problem

- **A floating-point number isn't exact.** 0.1 has no exact form in it, and sums of prices are off by a cent sooner or later.
- **A number has no unit.** With the unit in a second attribute, two people who edit at the same time can turn 100 JPY into 100 EUR. That breaks [rule 5](../conventions.md#5-one-attribute-for-what-belongs-together) of the conventions, and was the reason for the time zone being
  [part of a time](sp16-times.md#why-like-this).
- **As text,** `12.50 EUR` is exact and one value. But no generic tool can sort, add or format it, and each program reads it in its own way: `12,50 €`, `EUR 12.5`.

## Proposal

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

Older programs skip the operation and open the document read-only. No file has to be converted. The id 91 is the next one after those of [SP19](sp19-texts.md), and nothing uses it.

The whole operation for 12.50 EUR takes 18 bytes, next to 14 as text. Nothing about it is serial, and it isn't larger than a time.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Do amounts get a type of attribute? | **Yes,** as times did. Sorting, sums and formatting then work in every tool. |
| 2 | In v1.2? | **Yes.** Nothing that is planned for v1.1 needs it. |
| 3 | Money and measurements in one operation, with a kind? | **Yes.** They have the same layout, and new kinds don't make documents read-only. |
| 4 | UCUM for units? | **Yes,** by referring to it. Its [license](https://ucum.org/license) allows using it, but not changed copies of its tables. CLDR has names that are easier to read, such as `kilogram`, but longer. |
| 5 | Are the digits kept? | **Yes** |
