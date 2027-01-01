# A more comfortable Rust API

**Accepted and built.** [The comparison of the five libraries](five-languages.md) showed that Rust needed twice as many lines as the others. Four programs had written the same function by themselves, which finds an attribute by its name:
`binc-conventions`, the explorer, `binc-todo` and `binc-calendar`. This added what was missing. It changed nothing that existed, so no program had to change.

[The tour](../repo/examples/tour.rs) uses all of it. It has 147 lines now instead of 199, with the same output and the same document.

## What stays

- **A node is an id, and all edits go through `transact`.** The other libraries have nodes that you can keep and edit directly. That doesn't fit here: a document on a server changes at any time, and a node can be gone.
- **A view is a snapshot,** and an edit is faster if no view exists. The compiler checks that nothing outlives its view.

## Reading

`NodeRef` is a node together with the names of its document. It is as small as two pointers and can be copied.

```rust
let view = doc.view();
for item in view.node(shopping).unwrap().children() {
    println!("{} {}", item.name(), item.get("amount").unwrap_or(1));
}
```

| | |
|---|---|
| `view.node(id)` | `Option<NodeRef>`, also on a `NodeStore`, and so inside a transaction |
| `view.find("item")` | all nodes of a type, in the order of the tree |
| `name()`, `id()`, `has_type("item")`, `has_tag("urgent")` | the name is empty if there is none |
| `children()`, `parent()` | |
| `walk()` | the node and everything below it |
| `comments()` | those that aren't removed |
| `get::<T>("amount")` | `Option<T>` |
| `spans("text")` | the pieces of a text with their formats |
| `node()` | the `Node` with its ids, for everything else |

`T` can be a number, `bool`, `&str`, `String`, `Time`, `Uuid`, `Reference`, `&Array`, `&Text`, `&Image`, `&[u8]`, or `&AttributeValue` for whatever it is. **Integers convert to every type into which they fit,** so nobody has to know that the file has 16 bits. A float can be read from every number, and is rounded if needed, but an integer never from a float. Applications can implement
`FromValue` for types of their own. An exact number such as 19.99 is a `Decimal` or a float, and `None` as an integer (SP24). `None` means
that there is no such attribute, or that it has another type or a number that doesn't fit.

## Editing

```rust
let bread = tx.add(shopping, NewNode::new("item").name("Bread").tag("urgent"))?;
let note = tx.add(trip, "paragraph")?;
```

| | |
|---|---|
| `tx.add(parent, node)` | a type, or a `NewNode` with `name`, `at` (its index), `set` and `tag`. If it fails, there is no node |
| `tx.set_decimal(item, "price", "19.99".parse()?, "EUR")` | an exact number with its unit. `set_attribute` sets what is stored, so 20 would be 0.20 then |
| `tx.set_spans(note, "text", [...])` | a text from pieces: `Span::new("train").with("strong", true)` |
| `tx.cut_array(photo, "pixels", 0, 0..5)` | removes rows, or whatever is on that axis |
| `array.get::<u8>(&[5, 20, 1])` | one element |
| `TransactionInfo::new("Plan").by("Ann").at(time)` | |
| `timeline.view_of(&snapshot)` | the state after an entry of the log |

`ROOT` is short for `NodeId::ROOT_NODE`, and `use binc_repo::prelude::*` has all of these, so most programs need nothing from `binc` itself.

## Saving variables

`save!` adds variables to a file, to look at them later, instead of printing them. [Saving variables](saving-variables.md) says what is in it.

```rust
binc::save!("debug.binc", step, loss, weights)?;
binc::save!("debug.binc", "after the first step"; step, rate = 0.1, weights.len())?;
```

Rust can't look into a type, so those of an application need one line each. What only has `Debug` is saved as its text:

```rust
binc::impl_save!(Layer { name, weights });       // these fields
binc::impl_save!(State);                         // what Debug makes of it, such as for enums
binc::save!("debug.binc", range = AsDebug(0..5))?;
```

For a type with parameters, implement the trait `binc::save::Save`, which is a few lines. Web pages don't have any of this.

## Speed

`NameDictionary::get_index` compared one name after the other. Nobody noticed with 20 names, but with `get` in every loop, a document with 1000 names would. So it has a map from names to ids now: with 1000 names, reading an attribute takes 76 ns, where the search for the name alone took 7 µs. That also helps all programs that look up names themselves.

## Afterwards

- `binc-conventions` and the explorer use the new functions. The explorer still has short ones such as `conventions::time`, because many places call them.
- `binc-todo` and `binc-calendar` are separate repositories. Their copies can stay until somebody works there.

## Not part of it

- **Nodes that can be edited directly inside a transaction,** such as `milk.set("done", true)?`. That would be closest to the other languages. But it needs a second way for every edit, and saves few characters compared to `tx.set_attribute(milk, "done", true)?`.
- **Shorter versions of `format_text` and `add_comment`.** They have many parameters, and `rustfmt` puts each on its own line. That alone is 14 lines of the tour. Changing them would break programs.
- **Edits without a closure,** such as `doc.set_name(trip, "Porto")`. `doc.transact(|tx| tx.set_name(trip, "Porto"))` is one line as well, and shows that it is a step for undo.
