# Saving variables

Status: **draft** of 2027-01-01. The spec owner asked for it. Each library has a call that saves variables of a program to a file, to look at them later. It replaces lines that print data, which somebody then has to read out of a text again.

```python
binc.save("debug.binc", step=step, loss=loss, weights=weights)
```

This page says what is in the file, so that it is the same from all languages. It needs nothing new in the format.

## What is in the file

```
binc.type=urn:uuid:5b0e7c52-7d1c-4b53-9d5e-3f7a1f0c8a46
  train  saved  saved.time=2027-01-01T20:03:20.691Z  saved.place=train.py:19  step=0  loss=1  weights=f32 3×4
  train  saved  saved.time=2027-01-01T20:03:20.702Z  saved.place=train.py:19  step=1  loss=0.5  weights=f32 3×4
    options  dict  rate=0.1
      layers  list
        item  value=dense
```

- **The document has the `binc.type`** above. Variables are only added to such files, so a wrong path never damages another one.
- **Each call is a node** of type `saved` below the root, and one transaction. Its name is the label, or else the function or the file where the call is. `saved.time` is a moment, and `saved.place` the file and the line. The order is that of the calls.
- **A simple value is an attribute** of that node, with the name of the variable and the type that it has in the program: numbers, bools, strings, binary data, UUIDs, times and arrays. An enum is a string.
- **Numbers in a list,** or in lists of the same length, are an array.
- **Everything with parts is a node below it,** with the name of the variable. Its type is the name of the type in the program, such as `dict` or `Point`. Its parts are attributes and nodes by the same rules.
- **Lists of other things** have a node for each. A simple value is a node of type `item` with the attribute `value`.
- **A dictionary** has an attribute or node for each key. If it has more than 100 keys, or keys that are not texts, each is a node, and simple ones are an `item` with the key as its name. Names of attributes stay in a document for ever, so they shouldn't be data.
- **Nothing** (`None`, `null`, `nil`) is an empty node with that type.
- **The same object again** in one call is a node with the attribute `same`, a reference to the first one. So cycles are possible.
- **What nothing else fits** is a node with its type, and the attribute `value` with the text that the language makes of it.

## How it behaves

- **It adds to the file,** also when the program is started again. To start again, delete the file.
- **The file is complete after each call,** and can be read while the program runs. It isn't forced to the disk, so it survives a crash of the program, and maybe not one of the computer.
- **The file is only open and locked during the call,** and its contents aren't kept in memory. The program remembers the names and the last ids. If the file has changed since, it is read again.
- **Several threads and processes** can add to the same file. Each waits for the others.
- **If another program keeps the file open,** such as an explorer, it waits 2 seconds, then takes `debug 2.binc`, and says so once. Nothing is lost because somebody looks at it.
- **A value never makes the call fail.** If something in an object can't be read, its text is saved. Errors are for the file: a full disk, or a document of another kind.
- **One call makes at most 10,000 nodes,** up to 20 deep. What is left out is a node of type `more`.
- A piece of a transaction at the end, from a program that was stopped while it wrote, is removed by the next call.

## Libraries

| | Call | Names and place |
|---|---|---|
| Python | `binc.save("debug.binc", a=a, b=b)` | From the call. `**locals()` saves everything. |
| Java | `Binc.save("debug.binc", "a", a, "b", b)` | Java can't know the names. The place comes from the stack. `Binc.saveWithLabel("debug.binc", "label", "a", a)` has a label. |
| Rust | `binc::save!("debug.binc", a, b.len(), c = 1)?` | A macro, which takes them from the code. A label is followed by a semicolon: `"debug.binc", "label"; a, b`. `impl_save!` lists the fields of a struct. |
| C++ | `BINC_SAVE("debug.binc", a, b.size())` | A macro, which takes them from the code. `BINC_SAVE_WITH_LABEL("debug.binc", "label", a)` has a label, and `binc::save("debug.binc", {{"a", a}})` other names. `BINC_FIELDS(x, y)` lists the fields of a struct. |
| Swift | `try Binc.save("debug.binc", ["a": a, "b": b])` | A literal, whose order is kept |
