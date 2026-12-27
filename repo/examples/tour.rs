//! A short tour. The libraries for other languages have the same one, with the same output.

use binc::array::{Array, ElementType};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::operation::TransactionInfo;
use binc::text::{Formats, Inherit, Text};
use binc::time::Time;
use binc_repo::{Error, Notice, Repo};

const NOON: u64 = 1_799_668_800_000;

/// The value of an attribute, by its name
fn value<'a>(nodes: &'a NodeStore, node: NodeId, name: &str) -> Option<&'a AttributeValue> {
    nodes
        .get(node)?
        .get_attribute(nodes.attribute_names.get_index(name)?)
}

fn name(nodes: &NodeStore, node: NodeId) -> &str {
    nodes.get(node).and_then(|n| n.get_name()).unwrap_or("")
}

fn info(message: &str, author: &str) -> TransactionInfo {
    TransactionInfo {
        message: message.into(),
        author: author.into(),
        time: NOON,
        id: None,
    }
}

fn main() -> Result<(), Error> {
    let path = std::env::args().nth(1).expect("the path of a file");

    // 1. A document is a tree of nodes
    let repo = Repo::new();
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
    let view = doc.view();
    for &item in &view.get(shopping).unwrap().children {
        let amount = match value(view.nodes(), item, "amount") {
            Some(AttributeValue::I64(amount)) => *amount,
            _ => 1,
        };
        let done = match value(view.nodes(), item, "done") {
            Some(AttributeValue::Bool(true)) => "done",
            _ => "open",
        };
        println!("{} {amount} {done}", name(view.nodes(), item));
    }
    drop(view);

    // 2. Transactions, undo and earlier states
    let trip = doc.transact_with(info("Plan the trip", "Ann"), |tx| {
        let trip = tx.add_node("trip", NodeId::ROOT_NODE)?;
        tx.set_name(trip, "Lisbon")?;
        tx.set_attribute(trip, "start", Time::day(2027, 3, 20).unwrap())?;
        tx.set_attribute(trip, "budget", 800u16)?;
        Ok(trip)
    })?;
    doc.add_snapshot(info("Version 1", ""))?;
    doc.transact(|tx| tx.set_name(trip, "Porto"))?;
    let view = doc.view();
    if let Some(AttributeValue::Time(start)) = value(view.nodes(), trip, "start")
        && let Some(AttributeValue::U16(budget)) = value(view.nodes(), trip, "budget")
    {
        println!("{} {start} {budget}", name(view.nodes(), trip));
    }
    drop(view);
    let version_1 = doc.snapshots()[0].range.clone().unwrap().end;
    println!("{}", name(doc.timeline().view_at(version_1).nodes(), trip));
    doc.undo();
    println!("{}", name(doc.view().nodes(), trip));
    for change in doc.log(usize::MAX) {
        if !change.info.message.is_empty() {
            let kind = if change.is_snapshot {
                "snapshot"
            } else {
                "transaction"
            };
            let author = match change.info.author.as_str() {
                "" => "nobody",
                author => author,
            };
            println!("{kind} {} {author}", change.info.message);
        }
    }

    // 3. If something fails, nothing has happened
    let result = doc.transact(|tx| {
        tx.set_name(trip, "Madrid")?;
        tx.set_name(NodeId::new(99), "Nobody")
    });
    if let Err(Error::Document(binc::error::Error::Invalid(reason))) = result {
        println!("{reason}");
    }
    println!("{}", name(doc.view().nodes(), trip));

    // 4. Texts with formats, where only the difference is stored
    let note = doc.transact(|tx| {
        let note = tx.add_node("paragraph", trip)?;
        let mut strong = Formats::default();
        strong.set(tx.attribute_id("strong")?, Some(true.into()));
        let mut text = Text::from("Take the ");
        text.push("train", strong);
        text.push(" there", Formats::default());
        tx.set_attribute(note, "text", text)?;
        tx.splice_text(note, "text", 9, 0, "night ", Inherit::After)?;
        tx.format_text(
            note,
            "text",
            0,
            4,
            "link",
            Some("https://example.com".into()),
        )?;
        Ok(note)
    })?;
    let view = doc.view();
    if let Some(AttributeValue::Text(text)) = value(view.nodes(), note, "text") {
        for (range, formats) in text.runs() {
            let names: String = formats
                .iter()
                .map(|(id, _)| format!(" {}", view.attribute_name(id)))
                .collect();
            println!("\"{}\"{names}", text.string(range));
        }
    }
    drop(view);

    // 5. Arrays with any number of dimensions
    let photo = doc.transact(|tx| {
        let photo = tx.add_node("photo", trip)?;
        let pixels = Array::zeros(ElementType::U8, &[1080, 1920, 3])?;
        tx.set_attribute(photo, "pixels", pixels)?;
        let orange = Array::new(&[1, 1, 3], &[255u8, 128, 0])?;
        tx.update_array(photo, "pixels", &[10, 20, 0], &orange)?;
        let nothing = Array::zeros(ElementType::U8, &[0, 1920, 3])?;
        tx.splice_array(photo, "pixels", 0, 0, 5, &nothing)?;
        Ok(photo)
    })?;
    if let Some(AttributeValue::Array(pixels)) = value(doc.view().nodes(), photo, "pixels") {
        let [height, width, channels] = pixels.size() else {
            unreachable!()
        };
        let green = pixels.range(&[5, 20, 1], &[1, 1, 1]);
        let green = green.map_err(|e| Error::Document(e.into()))?.to_bytes()[0];
        println!("{height} {width} {channels} {green}");
    }

    // 6. Comments
    doc.transact(|tx| {
        let question = tx.add_comment(trip, None, NOON, "Ann", "Which hotel?")?;
        tx.add_comment(
            trip,
            Some(question),
            NOON,
            "Ben",
            "The one near the station",
        )?;
        tx.resolve_comment(question, true)
    })?;
    for comment in doc.view().nodes().comments_on(trip) {
        let state = if comment.is_resolved {
            "resolved"
        } else {
            "open"
        };
        println!("{} {} {state}", comment.author, comment.text);
    }

    // 7. Files, which can only be edited in one place. Others can read them.
    doc.save_as(&path)?;
    if Repo::new().open(&path)?.notice() == Some(Notice::InUse) {
        println!("in use");
    }
    drop(doc);
    let doc = repo.open(&path)?;
    let view = doc.view();
    let items = view.get(shopping).unwrap().children.iter();
    let names: Vec<_> = items.map(|&item| name(view.nodes(), item)).collect();
    println!("{}", names.join(" "));
    Ok(())
}
