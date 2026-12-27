# `binc.array`

Status: **draft** of 2026-12-27, to be decided. No program has it yet, but it was [tried](#what-was-tried).

Numbers with their meaning: what was measured, in which unit, and against what. One program saves them, and another one can plot them years later without asking anybody. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for
[names, `text`, `uid`, tags and times](../conventions.md#7-fields-that-several-types-have).

| Field | Value |
|---|---|
| Name of the node | What it is, such as `Temperature` |
| `values` | [Array](../spec-proposals/sp10-binary-and-arrays.md), with 1 to 8 dimensions. Its [unit](../spec-proposals/sp21-units.md) is set on the attribute, such as `Cel`, `m/s` or `%`. Without one, it has none, or nobody knows it. |
| `missing` | A number. Elements with this value are gaps. For floats, NaN is always one. |
| `text` | How it was measured, with what |
| Nodes of type `binc.array.axis` directly in it | What its dimensions mean |
| Nodes of type `binc.array` directly in it | Others with the same axes, see [below](#several-with-the-same-axes) |

The format has the numbers already: their type, their size, compression, and edits of single ranges. With [Set Unit](../spec-proposals/sp21-units.md), it also has their unit. What is missing is what the dimensions mean, and which arrays belong together.

Units are written in brackets here:

```
Office  binc.array
  Time  binc.array.axis  dimension=0  start=2026-12-27T10:00:00Z  step=10 [s]
  Temperature  binc.array  values=f32 600 [Cel]
  Humidity  binc.array  values=f32 600 [%]
```

## `binc.array.axis`

| Field | Value |
|---|---|
| Name of the node | What it is, such as `Time` or `Distance` |
| `dimension` | Number: which one, where 0 is the first, as in the format |
| `step` | A number with its unit, which can be negative. Missing: 1, without a unit. |
| `values` | Array with one dimension and a unit: a number for each position, instead of `step` |
| `start` | A moment, or a number with the same unit as `step` or `values`. Missing: 0. |
| Nodes of type `binc.array.label` directly in it | Names for the positions, in order, such as `red`, `green` and `blue` |

**Where position i is:** `start` + i × `step`, or `start` + the element i of `values`.

- **The same distance everywhere is the normal case:** a sensor every 10 seconds, sound with `step` = 1/48000 s, pixels. It takes two numbers, however long the array is, and nothing changes when more is added at the end.
- **With a moment as `start`,** the unit of the other one has to be one of time. So times can be finer than a millisecond, which is what a moment has.
- **`values` should only go up, or only down.** Scatter plots, where neither is the axis of the other, are two arrays next to each other.
- **If the number of `values` or labels doesn't fit the array,** the axis is unknown, and positions are shown instead. The same goes for a `dimension` that doesn't exist. If two nodes have the same one, the first counts.
- **Without an axis,** there are only positions. A program never needs one.
- `dimension` is written and isn't the order of the nodes, so that somebody who moves a node doesn't exchange time and distance.

## Several with the same axes

A `binc.array` in another one uses the axes of the one around it, for each dimension for which it has none itself. So a table is an array without `values`, with an axis for its rows, and a `binc.array` for each column. Each has its own unit and its own type of number.

A program that adds rows adds them to all columns in one transaction. If one is shorter anyway, `start` and `step` are still right for what is there, but `values` of the axis don't fit it any more.

## From NumPy and others

`np.save` stores the type, the shape and the numbers. It has [no field for units or axes](https://numpy.org/doc/stable/reference/generated/numpy.lib.format.html). xarray, HDF5 and NetCDF do, and this is close to them:

| | Here |
|---|---|
| Bool, integers with 8 to 64 bits, floats with 16 to 64 bits | The same. The bytes are turned around, because numbers in binc are big-endian. |
| `fortran_order` | The elements are sorted into the usual order, where the last dimension changes fastest |
| More than 8 dimensions, or none | Not possible. A single number is an array with one element, or an ordinary attribute. |
| Complex numbers | One more dimension at the end, with the labels `re` and `im` |
| `datetime64` | An axis with a moment as `start`, and whole numbers as `values` |
| Structured types, and tables of pandas | An array for each column |
| Texts and Python objects | Not in an array. Objects are [pickled](https://docs.python.org/3/library/pickle.html) by NumPy, and reading that can run a program. |
| `coords` of xarray, dimension scales of HDF5, coordinate variables of [NetCDF](https://cfconventions.org/Data/cf-conventions/cf-conventions-1.11/cf-conventions.html) | `binc.array.axis` |
| `units = "seconds since 2026-12-27"` in NetCDF | A moment as `start`, and the unit `s` |

xarray keeps units without looking at them. NetCDF has a convention for them, with units of another list, UDUNITS. Most simple ones are the same or nearly so, but an import has to translate them.

## Not in it

| | Why |
|---|---|
| Numbers that have to be multiplied before they mean something, as `scale_factor` in NetCDF | Floats with 16 or 32 bits are small too, and nobody can forget to do it. **It can't be added later,** since older programs would show wrong numbers. See the questions. |
| Colors, the kind of plot, the range that is shown | They belong to the program that plots |
| An exact name for what was measured, from a list | NetCDF has one for the weather. A field of those who need it. |
| How exact each number is | Another array next to it |

## Large ones

A document is opened as a whole, so this is for what fits into memory, and not a database. The [format is fast](../throughput.md) with large arrays, since all cores work on them. For many measurements, one document for each is better, in a folder, than one with everything.

## What was tried

On 2026-12-27, with two small scripts and the Python library, which aren't part of the repository. **The units were still texts in an attribute `unit`,** because nothing has `Set Unit` yet:

- **A file as `np.save` writes it,** with 600 × 2 floats of 32 bits, in Fortran order and little-endian, became the document at the top. It was made by hand from the description of the format, because NumPy wasn't there. **NumPy itself wasn't tried.**
- **The second script** knew only this page, and nothing about the first. It drew both curves with their names, units and the time of the first value, and left a gap where the numbers were NaN.
- `binc tree` showed the document, with `unit=Cel` in place of the brackets. It has 2.5 kB, and the `.npy` file 4.9 kB, because smooth numbers compress well.

## What it needs

[Set Unit](../spec-proposals/sp21-units.md), which is accepted, but not implemented. Programs that don't know it still show the numbers and their names. For it to be useful, the Python library needs one function each to save and load a NumPy array. The explorer could plot arrays with one dimension.

## Questions

| # | Question | Recommendation |
|---|---|---|
| 1 | Does this become a convention together with `Set Unit`? | **Yes.** It gives arrays a use beyond images, and is the first use of units. |
| 2 | Are factors for packed numbers left out for good? | **Yes.** Otherwise they have to be in the first version. |
| 3 | Columns as arrays that share axes, and no type of its own for a table? | **Yes.** It also works for several pictures of the same place. |

## Changes

- 2026-12-27: The first draft
