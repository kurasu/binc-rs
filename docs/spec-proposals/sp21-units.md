# SP21: Units

Status: **accepted** by the spec owner on 2026-12-27: a unit is set by an operation of its own. Part of [v1.1](binc-v1.1.md) since 2027-01-02, with one more field for [digits behind the point](sp24-decimal.md). Format change: one new operation. Implemented in binc-rs and the libraries for Python, Java, C++ and Swift, with [two rules changed](#changed-while-it-was-built).

An attribute with a number can say what it is measured in: 82.5 kg, 21.5 °C, 12.50 EUR, or an array of temperatures.

## Problem

A number has no unit. Another program can show 82.5, but not what it means, and can't plot an array with a name on its axis. With the unit in a second attribute, each convention gives it another name, and no generic tool knows that the two belong together.

## Proposal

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

- **The unit belongs to the attribute, and not to one value.** Setting another value keeps it. `Remove Attribute` removes it, and so does an empty unit.
- **It counts for numbers and arrays,** of every type. If the attribute has another value, such as a text, the unit stays, but means nothing.
- **If the node doesn't have the attribute, nothing happens,** as for `Remove Attribute`. So the value comes first. It is invalid if the node doesn't exist, or if the unit isn't UTF-8.
- **Any text is a valid unit.** Lists of units grow, and nobody should have to check them to open a file. One that a program doesn't know is shown as it is.

### Which units

- **A code of [UCUM](https://ucum.org/ucum),** upper and lower case as there: `g`, `kg`, `m/s`, `Cel`, `%`, `kW.h`. It is made for programs, and says how units are put together. Remarks in braces count as 1, so counted things are possible: `{cloves}`. Its codes aren't for people: a program shows `Cel` as °C.
- **For money, the code of the currency** in ISO 4217: `EUR`, `JPY`.
- **Three capital letters are a currency,** except for `RAD` and `REM`, which are old units for radiation. Those are the only two such codes in UCUM: checked on 2026-12-27 with its list, for all units alone and with each prefix.

### Changing it

- **Whoever writes a number that has a unit also writes the unit,** after it and in the same transaction, even if only one of them is different. Two people can edit at once, and then the later one wins with both. Otherwise, somebody's 100 JPY and somebody else's EUR become 100 EUR.
- **Changes of single elements of an array don't need that.** The unit is set once, with the array.
- **Nothing is converted by the format.** Setting `g` in place of `kg` changes what the number means, and not the number.

### In older programs

The id is one that a program may ignore if it doesn't know it ([SP8](sp8-operation-ids.md)), like those of comments: nodes and values are the same without it. An older program shows 82.5 without "kg", which lacks something but isn't wrong, and can still edit the document.

- **Tried on 2026-12-27,** with a file made by a script: `binc` of today opened it, changed the weight to 83.5, and kept the unit in the file. It refused to remove old history, as it does with everything unknown.
- **If it copies a node** to another document, the unit is lost.
- **A server has to know it before clients use it.** It replaces the ids of new nodes only in operations that it knows ([SP5](sp5-id-allocation.md)).

### What an implementation has to do

- Keep a unit next to a value, only where there is one, so that others need no memory for it.
- **Undo:** `Set Unit` is reversed by the old unit, or an empty one. Undoing `Remove Attribute` brings the unit back as well.
- **Undo in a shared document** only changes a number or a unit while both are still as the edit left them. If somebody has changed the number since, they meant it in the unit that it has now.
- **Removing old history** writes it after the value. Comparing two states and copying nodes include it.
- Aliases are replaced for both ids, as in every operation with a node and an attribute.

It is 8 bytes for `EUR`, once for each attribute that has a unit. Nothing about it is serial.

## Money

A unit doesn't make a number exact. A `float 64` shows 12.50 as 12.5, and 0.1 + 0.2 isn't 0.3. For measurements that doesn't matter. For money, there could be one more type of number, exact and with its digits: a whole number, and how many of them are behind the point. It isn't part of this proposal, and can come
[with the first program for expenses](../conventions-ideas.md#12-expenses). Its unit would be set as for any other number.

[SP24](sp24-decimal.md) has it now, by an idea of the spec owner: the number stays a whole number, and the unit says how many of its digits are behind the point.

## Alternatives

- **One value with a number and a unit,** `Set Amount`. This was the first draft. Number and unit can't come apart, and it was exact. But numbers from before had to be converted, arrays needed something else, and older programs could only read such documents.
- **An attribute for the unit, by convention.** See above.
- **A unit for an attribute name in the whole document,** such as "`weight` is always kg here". It is shorter, but two currencies need two names, and copying a node loses the unit.
- **Units with ids, defined once,** as for tags. Saves a few bytes for each, and needs another operation.
- **The unit in the operation that sets the number,** as a field at the end ([SP3](sp3-operation-size.md)). That touches every operation for numbers, also those of v1, and has to be written each time.
- **CLDR for the names,** such as `kilogram`. Easier to read, but longer, and it is made for showing units and not for storing them.

## Changed while it was built

| Detail | Before | Now | Why |
|---|---|---|---|
| Who writes both | Only who changes the unit | Everybody who writes a number with a unit | If one changes both, and another one only the number, that number got the wrong unit |
| No such attribute | Invalid | Nothing happens | If somebody else removes the attribute at the same time, the whole transaction would be lost. And a program for v1.1, which ignores the operation, would accept a file that others don't. |

The simulation in `protocol/tests` checks that no number ever has the unit of another one, with eight people who change, remove and undo both at the same time. One case is left out: somebody removes a number **without** a unit and undoes that, while somebody else adds one with a unit. Then the old number gets that unit.
To prevent it, undo would have to write that there is no unit, also in documents that have none.

## Questions

**Accepted by the spec owner on 2027-01-01,** as they were recommended and built:

| # | Question | Decision |
|---|---|---|
| 1 | Units of UCUM, and currencies of ISO 4217? | **Yes,** by referring to them. The [license](https://ucum.org/license) of UCUM allows using it, but not changed copies of its tables. |
| 2 | The id 167? | **Yes.** It is the next one after comments, in the range that may be ignored. |

## Changes

- 2027-01-02: The spec owner moved units from v1.2 to v1.1, and accepted [SP24](sp24-decimal.md), which adds a field to `Set Unit`.
- 2027-01-01: The spec owner accepted both questions as recommended. Nothing had to change.
- 2026-12-27: The first draft had `Set Amount`. The spec owner asked for the unit as an operation, chose it on the same day, and put it into v1.2.
