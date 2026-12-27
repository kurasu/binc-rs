# One format, five languages

A binc file is a tree of nodes together with its whole history. There are now libraries for it in Python, Swift, Java, C++ and Rust. They
read and write the same files, and all of them have undo, earlier versions, formatted texts, arrays and comments. But they don't look the
same, because good Swift doesn't look like good Python.

So here is one small program, a shopping list and a trip to Lisbon, in all five. Every example is taken from a tour that each library has.
All five tours make the same document and print the same lines, and a test in each repository compares those.

## Make a list

A document has a root, nodes have a type, a name, attributes and tags, and nodes contain other nodes.

**Python**

```python
document = binc.Document()
shopping = document.root.add("list", name="Shopping")
milk = shopping.add("item", name="Milk", attributes={"amount": 2, "done": False})
bread = shopping.add("item", name="Bread", tags=["urgent"])
milk["done"] = True
bread.move(shopping, index=0)
```

**Swift**

```swift
let document = BincDocument()
let shopping = try document.root.add("list", name: "Shopping")
let milk = try shopping.add("item", name: "Milk", attributes: ["amount": 2, "done": false])
let bread = try shopping.add("item", name: "Bread", tags: ["urgent"])
milk["done"] = true
try bread.move(to: shopping, at: 0)
```

**Java**

```java
Document document = new Document();
Node shopping = document.root().add("list", "Shopping");
Node milk = shopping.add("item", "Milk", item -> item.set("amount", 2).set("done", false));
Node bread = shopping.add("item", "Bread", item -> item.addTag("urgent"));
milk.set("done", true);
bread.moveTo(shopping, 0);
```

**C++**

```cpp
binc::Document document;
auto shopping = document.root().add("list", {.name = "Shopping"});
auto milk = shopping.add("item", {.name = "Milk", .attributes = {{"amount", 2}, {"done", false}}});
auto bread = shopping.add("item", {.name = "Bread", .tags = {"urgent"}});
milk["done"] = true;
bread.move_to(shopping, 0);
```

**Rust**

```rust
let doc = repo.create();
let shopping = doc.transact(|tx| {
    let shopping = tx.add_node("list", NodeId::ROOT_NODE)?;
    tx.set_name(shopping, "Shopping")?;
    let milk = tx.add_node("item", shopping)?;
    tx.set_name(milk, "Milk")?;
    tx.set_attribute(milk, "amount", 2i64)?;
    tx.set_attribute(milk, "done", false)?;
    let bread = tx.add_node("item", shopping)?;
    tx.set_name(bread, "Bread")?;
    tx.set_tag(bread, "urgent")?;
    tx.set_attribute(milk, "done", true)?;
    tx.move_node(bread, shopping, 0)?;
    Ok(shopping)
})?;
```

In four of them, a node is something that you hold: a small handle that knows its document. In Rust, a node is only an id, and all edits
go through a transaction. That is no accident. The Rust library came first, and is the only one that also works with documents on a server,
where other people edit at the same time.

## Read it again

Attributes can be missing, or have a type that you didn't expect. This is where the languages differ most.

**Python** has a dictionary, with `get` for the default.

```python
for item in shopping.children:
    print(item.name, item.get("amount", 1), "done" if item.get("done") else "open")
```

**Swift** has the subscript of its own dictionaries. The type of the default is the type of the result.

```swift
for item in shopping.children {
    print(item.name, item["amount", default: 1], item["done", default: false] ? "done" : "open")
}
```

**Java** says the type in the name of the method.

```java
for (Node item : shopping.children()) {
    String state = item.getBoolean("done", false) ? "done" : "open";
    System.out.println(item.name() + " " + item.getInt("amount", 1) + " " + state);
}
```

**C++** borrows `value_or` from `std::optional`.

```cpp
for (auto item : shopping.children()) {
    std::cout << item.name() << " " << item["amount"].value_or(1) << (item["done"].value_or(false) ? " done\n" : " open\n");
}
```

**Rust** has an enum, so you match. The function `value`, which finds an attribute by its name, is part of the example and not of the
library.

```rust
let view = doc.view();
for &item in &view.get(shopping).unwrap().children {
    let amount = match value(view.nodes(), item, "amount") {
        Some(AttributeValue::I64(amount)) => *amount,
        _ => 1,
    };
```

## Do several things at once

Edits that belong together are a transaction. It can say who made it and why, and undo takes it back as a whole.

**Python** uses `with`.

```python
with document.transaction("Plan the trip", author="Ann", time=noon):
    trip = document.root.add("trip", name="Lisbon")
    trip["start"] = date(2027, 3, 20)
    trip["budget"] = binc.U16(800)
```

**Swift** has a closure that can return something.

```swift
let trip = try document.transaction("Plan the trip", author: "Ann", time: noon) {
    let trip = try document.root.add("trip", name: "Lisbon")
    trip["start"] = Time.day(2027, 3, 20)
    trip["budget"] = UInt16(800)
    return trip
}
```

**Java** has a lambda. `set` returns the node, so all of it is one expression.

```java
Node trip = document.transact("Plan the trip", ann, () -> document.root().add("trip", "Lisbon")
        .set("start", LocalDate.of(2027, 3, 20))
        .set("budget", Value.u16(800)));
```

**C++** has an object, and everything until `commit` belongs to it. The slashes are a date of `std::chrono`.

```cpp
binc::Transaction plan(document, {.message = "Plan the trip", .author = "Ann", .time = noon});
auto trip = document.root().add("trip", {.name = "Lisbon"});
trip["start"] = 2027y / 3 / 20;
trip["budget"] = binc::U16(800);
plan.commit();
```

**Rust** has a closure as well. `info` is a small function in the example that fills in a struct.

```rust
let trip = doc.transact_with(info("Plan the trip", "Ann"), |tx| {
    let trip = tx.add_node("trip", NodeId::ROOT_NODE)?;
    tx.set_name(trip, "Lisbon")?;
    tx.set_attribute(trip, "start", Time::day(2027, 3, 20).unwrap())?;
    tx.set_attribute(trip, "budget", 800u16)?;
    Ok(trip)
})?;
```

Undo is one call in each of them: `document.undo()`, or `doc.undo()` in Rust. So is a look at an earlier version, except in Rust, where you
first ask for a timeline.

## Let something go wrong

There is no node 99, so the trip doesn't go to Madrid either. After each of these, its name is still Lisbon.

**Python**

```python
try:
    with document.transaction():
        trip.name = "Madrid"
        document.node(99).name = "Nobody"
except binc.InvalidOperation as error:
    print(error)
```

**Swift**

```swift
do {
    try document.transaction {
        trip.name = "Madrid"
        try document.node(99).name = "Nobody"
    }
} catch {
    print(error)
}
```

**Java**

```java
try {
    document.transact(() -> {
        trip.setName("Madrid");
        document.node(99).setName("Nobody");
    });
} catch (InvalidOperationException e) {
    System.out.println(e.getMessage());
}
```

**C++**

```cpp
try {
    binc::Transaction transaction(document);
    trip.set_name("Madrid");
    document.node(99).set_name("Nobody");
    transaction.commit();
} catch (const binc::InvalidOperation& error) {
    std::cout << error.what() << "\n";
}
```

**Rust**

```rust
let result = doc.transact(|tx| {
    tx.set_name(trip, "Madrid")?;
    tx.set_name(NodeId::new(99), "Nobody")
});
if let Err(Error::Document(binc::error::Error::Invalid(reason))) = result {
    println!("{reason}");
}
```

All of them print `node 99 doesn't exist`. Swift has a gap to work around here: a setter such as `trip.name = "Madrid"` can't throw an
error. So the transaction remembers the first one that failed, and throws it at the end.

## Write a text

A text has formats, which are names with values. An edit only stores what was typed, not the whole text again. This makes "Take the **train**
there" into "[Take](https://example.com) the **night train** there".

**Python**

```python
note.set_spans("text", [("Take the ", {}), ("train", {"strong": True}), (" there", {})])
note.splice_text("text", 9, 0, "night ", formats="after")
note.format_text("text", 0, 4, "link", "https://example.com")
```

**Swift**

```swift
note["text"] = "Take the " + FormattedText("train", ["strong": true]) + " there"
let text = note.text("text")
try text.insert("night ", at: 9, formats: .following)
try text.setFormat("link", to: "https://example.com", in: 0..<4)
```

**Java**

```java
TextEditor text = trip.add("paragraph").editText("text");
text.set(Span.of("Take the "), Span.of("train", "strong"), Span.of(" there"));
text.insert(9, "night ", Inherit.AFTER);
text.format(0, 4, "link", "https://example.com");
```

**C++**

```cpp
auto text = trip.add("paragraph")["text"];
text.set_spans({{"Take the "}, {"train", {{"strong", true}}}, {" there"}});
text.splice_text(9, 0, "night ", binc::FormatsFrom::after);
text.format_text(0, 4, "link", "https://example.com");
```

**Rust**

```rust
let mut strong = Formats::default();
strong.set(tx.attribute_id("strong")?, Some(true.into()));
let mut text = Text::from("Take the ");
text.push("train", strong);
text.push(" there", Formats::default());
tx.set_attribute(note, "text", text)?;
tx.splice_text(note, "text", 9, 0, "night ", Inherit::After)?;
```

Be careful with the 9. The file counts bytes, and so do C++ and Rust. Python counts characters, and Java counts as its `String` does. Swift
takes bytes, or an index of a string. For "Take the" that is all the same, but not for "Köln".

## Paint a pixel

An array can have any number of dimensions, and only what changes is stored. This one is a picture of 1920 × 1080. One pixel becomes orange,
and then the first five rows are cut off.

**Python**

```python
photo["pixels"] = binc.Array("u8", (1080, 1920, 3))
photo.update_array("pixels", (10, 20, 0), [[[255, 128, 0]]])
photo.splice_array("pixels", 0, remove=5)
print(*photo["pixels"].shape, photo["pixels"][5, 20, 1])
```

**Swift**

```swift
photo["pixels"] = NDArray(.uint8, shape: [1080, 1920, 3])
let pixels = photo.array("pixels")
try pixels.update(at: [10, 20, 0], with: [[[255, 128, 0]]])
try pixels.remove(0..<5)
```

**Java**

```java
Node photo = trip.add("photo").set("pixels", Array.zeros(ElementType.U8, 1080, 1920, 3));
ArrayEditor pixels = photo.editArray("pixels");
pixels.update(Array.of(ElementType.U8, 255, 128, 0), 10, 20, 0);
pixels.removeRows(0, 5);
```

**C++**

```cpp
auto pixels = trip.add("photo")["pixels"];
pixels = binc::Array::zeros<std::uint8_t>({1080, 1920, 3});
pixels.update_array({10, 20, 0}, binc::Array::of<std::uint8_t>({1, 1, 3}, {255, 128, 0}));
pixels.splice_array(0, 5);
```

**Rust**

```rust
let pixels = Array::zeros(ElementType::U8, &[1080, 1920, 3])?;
tx.set_attribute(photo, "pixels", pixels)?;
let orange = Array::new(&[1, 1, 3], &[255u8, 128, 0])?;
tx.update_array(photo, "pixels", &[10, 20, 0], &orange)?;
let nothing = Array::zeros(ElementType::U8, &[0, 1920, 3])?;
tx.splice_array(photo, "pixels", 0, 0, 5, &nothing)?;
```

## Open it again

A file that is open is locked, so two programs can't overwrite each other's work, whichever libraries they use. (On Linux, Java has another
kind of lock than the others. There it only notices when it saves that somebody else has changed the file.)

**Python**

```python
with binc.open(path) as document:
    print(*[node.name for node in document.find(type="item")])
```

**Swift**

```swift
let saved = try BincDocument.open(url)
print(saved.nodes(type: "item").map(\.name).joined(separator: " "))
```

**Java**

```java
try (Document again = Document.open(path)) {
    List<String> names = again.findByType("item").stream().map(Node::name).toList();
    System.out.println(String.join(" ", names));
}
```

**C++**

```cpp
const auto saved = binc::Document::open(path);
for (const char* separator = ""; auto item : saved.find({.type = "item"})) {
    std::cout << std::exchange(separator, " ") << item.name();
}
```

**Rust**

```rust
let doc = repo.open(&path)?;
let view = doc.view();
let items = view.get(shopping).unwrap().children.iter();
let names: Vec<_> = items.map(|&item| name(view.nodes(), item)).collect();
```

If the file is open elsewhere, Python, Java and C++ throw an exception for exactly that, and Swift an error. Rust opens it for reading only,
and says so in a notice.

## How they feel

| | A node is | A missing attribute | Several edits | The whole tour |
|---|---|---|---|---|
| **Python** | like a dictionary | `KeyError`, or `get` | `with` | 76 lines |
| **Swift** | an object with subscripts | `nil`, or `default:` | a closure | 86 lines |
| **C++** | a handle with `[]` | an exception, or `value_or` | an object with `commit` | 95 lines |
| **Java** | an object with typed getters | an exception, or a default | a lambda | 111 lines |
| **Rust** | an id | `None` | a closure with `tx` | 199 lines |

- **Python** is the shortest, and the best one for a script or for looking into a file.
- **Swift** reads almost the same, with types. It is made for applications: a window can be told when the document changes.
- **C++** is the surprise. With designated initializers, `auto` and `value_or`, it is closer to Python than to old C++.
- **Java** is the most explicit, and still one line for each step. It needs no other libraries.
- **Rust** is the longest by far. It is the only one that also talks to servers, and there it pays off that edits and reading are separate. But reading an attribute by its name should not need a function of one's own. The other four
  show what a more comfortable layer on top of it could look like.

The languages only decide how it looks. What is in the file is the same: list, items, trip, pixels and all. Write it with one of them, undo
it with another, and look at it with a third.

---

The complete programs are `examples/tour.py` in `pbinc`, `Examples/Tour/main.swift` in `binc-swift`, `examples/Tour.java` in `binc-java`,
`examples/tour.cpp` in `binc-cpp` and `repo/examples/tour.rs` in `binc-rs`. The format is described in the
[draft of binc v1.1](specification-v1.1.md), and texts are in the [proposal for v1.2](spec-proposals/sp19-texts.md).
