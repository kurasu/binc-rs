//! A short tour. The libraries for other languages have the same one, with the same output.

use binc_repo::prelude::*;

const NOON: u64 = 1_799_668_800_000;

fn main() -> Result<(), Error> {
    let path = std::env::args().nth(1).expect("the path of a file");

    // 1. A document is a tree of nodes
    let repo = Repo::new();
    let doc = repo.create();
    let shopping = doc.transact(|tx| {
        let shopping = tx.add(ROOT, NewNode::new("list").name("Shopping"))?;
        let milk = NewNode::new("item").name("Milk").set("amount", 2i64);
        let milk = tx.add(shopping, milk.set("done", false))?;
        let bread = tx.add(shopping, NewNode::new("item").name("Bread").tag("urgent"))?;
        tx.set_attribute(milk, "done", true)?;
        tx.move_node(bread, shopping, 0)?;
        Ok(shopping)
    })?;
    for item in doc.view().node(shopping).unwrap().children() {
        let done = if item.get("done").unwrap_or(false) {
            "done"
        } else {
            "open"
        };
        println!("{} {} {done}", item.name(), item.get("amount").unwrap_or(1));
    }

    // 2. Transactions, undo and earlier states
    let plan = TransactionInfo::new("Plan the trip").by("Ann").at(NOON);
    let trip = doc.transact_with(plan, |tx| {
        let trip = tx.add(ROOT, NewNode::new("trip").name("Lisbon"))?;
        tx.set_attribute(trip, "start", Time::day(2027, 3, 20).unwrap())?;
        tx.set_attribute(trip, "budget", 800u16)?;
        Ok(trip)
    })?;
    doc.add_snapshot(TransactionInfo::new("Version 1").at(NOON))?;
    doc.transact(|tx| tx.set_name(trip, "Porto"))?;
    let view = doc.view();
    let node = view.node(trip).unwrap();
    let (start, budget) = (node.get::<Time>("start"), node.get::<u16>("budget"));
    println!("{} {} {}", node.name(), start.unwrap(), budget.unwrap());
    let version_1 = doc.timeline().view_of(&doc.snapshots()[0]).unwrap();
    println!("{}", version_1.node(trip).unwrap().name());
    drop((view, version_1));
    doc.undo();
    println!("{}", doc.view().node(trip).unwrap().name());
    for change in doc.log(usize::MAX) {
        if !change.info.message.is_empty() {
            let kind = if change.is_snapshot {
                "snapshot"
            } else {
                "transaction"
            };
            let author = if change.info.author.is_empty() {
                "nobody"
            } else {
                &change.info.author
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
    println!("{}", doc.view().node(trip).unwrap().name());

    // 4. Texts with formats, where only the difference is stored
    let note = doc.transact(|tx| {
        let note = tx.add(trip, "paragraph")?;
        let train = Span::new("train").with("strong", true);
        tx.set_spans(note, "text", ["Take the ".into(), train, " there".into()])?;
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
    for span in doc.view().node(note).unwrap().spans("text") {
        let formats: String = span
            .formats
            .iter()
            .map(|(name, _)| format!(" {name}"))
            .collect();
        println!("\"{}\"{formats}", span.text);
    }

    // 5. Arrays with any number of dimensions
    let photo = doc.transact(|tx| {
        let pixels = Array::zeros(ElementType::U8, &[1080, 1920, 3])?;
        let photo = tx.add(trip, NewNode::new("photo").set("pixels", pixels))?;
        let orange = Array::new(&[1, 1, 3], &[255u8, 128, 0])?;
        tx.update_array(photo, "pixels", &[10, 20, 0], &orange)?;
        tx.cut_array(photo, "pixels", 0, 0..5)?;
        Ok(photo)
    })?;
    if let Some(pixels) = doc.view().node(photo).unwrap().get::<&Array>("pixels") {
        let size: String = pixels.size().iter().map(|n| format!("{n} ")).collect();
        println!("{size}{}", pixels.get::<u8>(&[5, 20, 1]).unwrap());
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
    for comment in doc.view().node(trip).unwrap().comments() {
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
    let names: Vec<_> = view.find("item").map(NodeRef::name).collect();
    println!("{}", names.join(" "));
    Ok(())
}
