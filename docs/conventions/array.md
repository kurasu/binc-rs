# `binc.array`

Numbers with their meaning: what was measured, in which unit, and against what. One program saves them, and another one can plot them years later without asking anybody. The [rules for all conventions](../conventions.md#rules-for-all-conventions) apply, and those for
[names, `text`, `uid`, `added`, tags and times](../conventions.md#7-fields-that-several-types-have).

**It needs v1.2 of the format,** because of the [units](../spec-proposals/binc-v1.2.md). Nothing else in the conventions does, and nothing else may depend on it. Programs for v1.1 can open such a document and show the numbers, but not their units.

| Field | Value |
|---|---|
| Name of the node | What it is, such as `Temperature` |
| `values` | [Array](../spec-proposals/sp10-binary-and-arrays.md), with 1 to 8 dimensions. Its [unit](../spec-proposals/sp21-units.md) is set on the attribute, such as `Cel`, `m/s` or `%`. Without one, it has none, or nobody knows it. |
| `missing` | A number. Elements with this value are gaps. For floats, NaN is always one. It is only for this array, and not for those in it. |
| `text` | How it was measured, with what |
| Nodes of type `binc.array.axis` directly in it | What its dimensions mean |
| Nodes of type `binc.array` directly in it | Others with the same axes, see [below](#several-with-the-same-axes) |

The format has the numbers already: their type, their size, compression, and edits of single ranges. With [Set Unit](../spec-proposals/sp21-units.md), it also has their unit. What is missing is what the dimensions mean, and which arrays belong together.

## `binc.array.axis`

| Field | Value |
|---|---|
| Name of the node | What it is, such as `Time` or `Distance` |
| `dimension` | Number: which one, where 0 is the first, as in the format. It has to be there. |
| `step` | A number with its unit, which can be negative, but not 0. Missing: 1, without a unit. |
| `values` | Array with one dimension and a unit: a number for each position, instead of `step`. With both, only this counts. |
| `start` | A moment, or a number with the same unit as `step` or `values`. Missing: 0. |
| Nodes of type `binc.array.label` directly in it | Names for the positions, in order, such as `red`, `green` and `blue` |

**Where position i is:** `start` + i × `step`, or `start` + the element i of `values`.

- **The same distance everywhere is the normal case:** a sensor every 10 seconds, sound with `step` = 1/48000 s, pixels. It takes two numbers, however long the array is, and nothing changes when more is added at the end.
- **With a moment as `start`,** the unit of the other one has to be one that is always as long: `s`, also with a prefix such as `ms`, and `min`, `h`, `d` and `wk`. So times can be finer than a millisecond, which is what a moment has.
- **`values` should only go up, or only down.** Scatter plots, where neither is the axis of the other, are two arrays next to each other.
- **If something about an axis is unknown,** only its name counts, and positions are shown: 0, 1, 2 and so on. That is so if the number of `values` or labels doesn't fit the array, if `start` has another unit than `step` or `values`, or if one of them has a value of another type.
- **If two axes have the same `dimension`,** the first counts. One without a `dimension`, or with one that doesn't exist, has no effect.
- **Without an axis,** there are only positions. A program never needs one.
- `dimension` is written and isn't the order of the nodes, so that somebody who moves a node doesn't exchange time and distance.

## Several with the same axes

A `binc.array` directly in another one uses the axes of the one around it, for each dimension for which it has none itself. If there are other nodes in between, such as a folder, it has nothing to do with it. So a table is an array without `values`, with an axis for its rows, and a `binc.array` for each column. Each has its own unit and its own type of number.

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
| Numbers that have to be multiplied before they mean something, as `scale_factor` in NetCDF | Floats with 16 or 32 bits are small too, and nobody can forget to do it. **It can't be added later,** since older programs would show wrong numbers. |
| Colors, the kind of plot, the range that is shown | They belong to the program that plots |
| An exact name for what was measured, from a list | NetCDF has one for the weather. A field of those who need it. |
| How exact each number is | Another array next to it |

## Large ones

A document is opened as a whole, so this is for what fits into memory, and not a database. The [format is fast](../throughput.md) with large arrays, since all cores work on them. For many measurements, one document for each is better, in a folder, than one with everything.

## What was tried

On 2026-12-27, with two small scripts and the Python library, which aren't part of the repository. **The units were still texts in an attribute `unit`,** because nothing had `Set Unit` then:

- **A file as `np.save` writes it,** with 600 × 2 floats of 32 bits, in Fortran order and little-endian, became a document with a time axis and two columns. It was made by hand from the description of the format, because NumPy wasn't there. **NumPy itself wasn't tried.**
- **The second script** knew only this page, and nothing about the first. It drew both curves with their names, units and the time of the first value, and left a gap where the numbers were NaN.
- `binc tree` showed the document, with `unit=Cel` in place of the brackets. It has 2.5 kB, and the `.npy` file 4.9 kB, because smooth numbers compress well.

## What it needs

[Set Unit](../spec-proposals/sp21-units.md), which binc-rs and the libraries for the other languages have since 2026-12-27. For it to be useful, the Python library needs one function each to save and load a NumPy array, and the explorer could plot arrays with one dimension. Nothing of that exists yet, and `binc-conventions` has
nothing for arrays until a program in Rust needs it.

## Examples

[`arrays.binc`](examples/arrays.binc) and [what is in it](examples/arrays.json). There, `first` has the first ten numbers, where a gap is `null`, and `axes` has one entry for each dimension, in their order, with the first ten positions. If `start` is a moment, they are counted from there. Some things are easy to get wrong:

- "Office" is a table. All columns use its axis, except for "Pressure", which has its own. "Door is open" is shorter, and its times are still right.
- "Humidity" and "Pressure" have a number for gaps, and "Temperature" has NaN.
- "Picture" has its width first, but that is the second dimension. It goes down from 10 mm.
- "Pulse" has positions at different distances. They don't fit the shorter array in it, which only has positions.
- "Unknown unit" counts meters from a moment, "Two units" starts at 1 km and counts meters, and "No distance" stays where it is. "One label" has two numbers. All four have only positions.
- "Without axes" is in a folder in another array.
- "No array" has an image in `values`.

```
Office  binc.array  text=With the sensor on the shelf  added=2026-12-27T10:00:00Z  #1
  Time  binc.array.axis  dimension=0  start=2026-12-27T10:00:00Z  step=10 s  #2
  Temperature  binc.array  values=f32 4 °C  #3
  Humidity  binc.array  values=u8 4 %  missing=255  #4
  Door is open  binc.array  values=bool 3  #5
  Pressure  binc.array  values=i16 2 hPa  missing=-999  #6
    Later  binc.array.axis  dimension=0  start=2026-12-27T10:05:00Z  step=0.5 min  #7
Picture  binc.array  values=u8 2×2×3  #8
  Width  binc.array.axis  dimension=1  start=10 mm  step=-0.5 mm  #9
  Height  binc.array.axis  dimension=0  step=0.25 mm  #10
  Color  binc.array.axis  dimension=2  #11
    red  binc.array.label  #12
    green  binc.array.label  #13
    blue  binc.array.label  #14
Pulse  binc.array  values=i32 3 /min  #15
  Distance  binc.array.axis  dimension=0  values=f64 3 km  #16
  Pulse, second time  binc.array  values=i32 2 /min  #17
Unknown unit  binc.array  values=i64 2  #18
  Way  binc.array.axis  dimension=0  start=2026-12-27T10:00:00Z  step=1 m  #19
  Way, again  binc.array.axis  dimension=0  step=2 m  #20
  Nothing  binc.array.axis  dimension=5  #21
Two units  binc.array  values=i64 2  #22
  Way  binc.array.axis  dimension=0  start=1 km  step=1 m  #23
  Others  binc.folder  #29
    Without axes  binc.array  values=i64 2 kg  #30
No distance  binc.array  values=i64 2  #24
  Way  binc.array.axis  dimension=0  step=0 m  #25
One label  binc.array  values=i64 2  #26
  Side  binc.array.axis  dimension=0  #27
    left  binc.array.label  #28
No array  binc.array  values=PNG, 69 bytes  #31
Not an array for others  array  #32
```

`binc` shows units as people write them, such as °C for `Cel`.

## Decisions

By the spec owner on 2027-01-01, all as proposed:

| # | Question | Decision | What else was possible |
|---|---|---|---|
| 1 | Does this become a convention together with `Set Unit`? | Yes, for v1.2. It gives arrays a use beyond images, and is the first use of units. | Without units, or with a second attribute for them |
| 2 | Are factors for packed numbers left out for good? | Yes | They have to be in the first version. |
| 3 | Columns as arrays that share axes, and no type of its own for a table? | Yes. It also works for several pictures of the same place. | A type for tables |

## Changes

- 2026-12-27: The first draft
- 2027-01-01: Accepted, with example files, and what happens if something about an axis is unknown
