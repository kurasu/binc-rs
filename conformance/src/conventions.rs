//! The example files for `docs/conventions`. What a program should find in them is written by hand, in the `.json` files
//! next to them.

use crate::{Result, parse_hex};
use binc::attributes::{AttributeValue, Image};
use binc::document::Document;
use binc::error::Error;
use binc::node_id::NodeId;
use binc::source::Reference;
use binc::time::Time;
use binc::transaction::Transaction;
use std::path::{Path, PathBuf};
use uuid::{Uuid, uuid};

const TASK: &str = "binc.task";
const PERSON: &str = "binc.person";
const CONTACT: &str = "binc.contact";
const PARTICIPANT: &str = "binc.participant";

/// Whoever knows a type may add nodes of it
const DATA: &str = "https://github.com/kurasu/binc#data";
const PEOPLE: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b01");
const TASKS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b02");
const ASSIGNED: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b03");
const NOWHERE: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b04");

/// One brown pixel
const PHOTO: &str = "89504e470d0a1a0a 0000000d49484452 00000001000000010802000000907753de
    0000000c49444154 78da63d89060000003040141b94f4209 0000000049454e44ae426082";

type Edit<T> = std::result::Result<T, Error>;

fn time(text: &str) -> AttributeValue {
    let time: Time = text.parse().expect("a valid time");
    time.into()
}

fn add(
    tx: &mut Transaction,
    parent: NodeId,
    kind: &str,
    name: &str,
    attributes: &[(&str, AttributeValue)],
) -> Edit<NodeId> {
    let id = tx.add_node(kind, parent)?;
    if !name.is_empty() {
        tx.set_name(id, name)?;
    }
    for (attribute, value) in attributes {
        tx.set_attribute(id, attribute, value.clone())?;
    }
    Ok(id)
}

fn document(id: Uuid, edit: impl FnOnce(&mut Transaction) -> Edit<()>) -> Result<Document> {
    let mut document = Document::default();
    document.transact(|tx| {
        tx.set_string(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE, DATA)?;
        tx.set_string(NodeId::ROOT_NODE, Document::ID_ATTRIBUTE, &id.to_string())?;
        edit(tx)
    })?;
    Ok(document)
}

fn people() -> Result<Document> {
    let photo = Image::new(parse_hex(PHOTO)?).ok_or("not an image")?;
    document(PEOPLE, |tx| {
        let root = NodeId::ROOT_NODE;
        // Only for order
        let team = add(tx, root, "", "Planning team", &[])?;
        let walter = [
            ("uid", "2f1c1c1e-5a0b-4a57-8a55-6f7d6a1d9a10".into()),
            ("organization", "Example Events".into()),
            ("birthday", time("1980-05-01")),
        ];
        let walter = add(tx, team, PERSON, "Walter Sobchak", &walter)?;
        for (kind, value, label) in [
            ("email", "walter@example.com", "work"),
            ("phone", "+1 555 0100", ""),
            ("address", "1 Example Street\nExampletown", "home"),
            ("url", "https://example.com/walter", ""),
        ] {
            let mut contact = vec![("kind", kind.into()), ("value", value.into())];
            if !label.is_empty() {
                contact.push(("label", label.into()));
            }
            add(tx, walter, CONTACT, "", &contact)?;
        }
        let tom = [("birthday", time("--08-17")), ("photo", photo.into())];
        add(tx, team, PERSON, "Tom Reed", &tom)?;
        // Only a name, and not below anything
        add(tx, root, PERSON, "Ines Costa", &[])?;
        // Values and nodes that nobody has to know, but keep: the birthday is a text
        let priya = [
            ("birthday", "in May".into()),
            ("com.example.color", "red".into()),
        ];
        let priya = add(tx, root, PERSON, "Priya Nair", &priya)?;
        let chat = [
            ("kind", "chat".into()),
            ("value", "@priya".into()),
            ("com.example.order", AttributeValue::U8(2)),
        ];
        add(tx, priya, CONTACT, "", &chat)?;
        add(tx, priya, "com.example.diet", "Vegetarian", &[])?;
        // Similar names, which mean something else
        add(tx, root, "person", "Not a person for others", &[])?;
        add(tx, root, "binc.person2", "Not known yet", &[])?;
        Ok(())
    })
}

fn tasks() -> Result<Document> {
    document(TASKS, |tx| {
        let root = NodeId::ROOT_NODE;
        let party = add(tx, root, "", "Spring party", &[])?;
        let room = [
            ("uid", "9b0d7c1a-3d5e-4f0e-8f5b-1c2d3e4f5a01".into()),
            ("due", time("2027-03-01")),
            ("text", "For 40 people.\nWith a kitchen.".into()),
            ("com.example.color", "red".into()),
        ];
        let room = add(tx, party, TASK, "Book a room", &room)?;
        tx.set_tag(room, "urgent")?;
        tx.set_tag(room, "phone")?;
        let prices = [
            ("status", "completed".into()),
            ("completed", time("2027-01-08T09:30:00Z")),
        ];
        add(tx, room, TASK, "Ask for prices", &prices)?;
        let started = [("status", "in-process".into())];
        let rooms = add(tx, room, TASK, "Look at rooms", &started)?;
        let open = [("status", "needs-action".into())];
        add(tx, rooms, TASK, "The one at the lake", &open)?;
        let invitations = [
            ("start", time("2027-02-01")),
            ("due", time("2027-02-15T18:00[Europe/Berlin]")),
        ];
        add(tx, party, TASK, "Send invitations", &invitations)?;
        let balloons = [("due", time("2027-03-19T12:00"))];
        add(tx, party, TASK, "Buy balloons", &balloons)?;
        let cancelled = [("status", "cancelled".into())];
        add(tx, party, TASK, "Hire a band", &cancelled)?;
        // Nobody knows when. And what is in it doesn't have to be done.
        let cake = [("status", "completed".into())];
        let cake = add(tx, party, TASK, "Order a cake", &cake)?;
        add(tx, cake, TASK, "Candles", &[])?;
        // It was open again after that, so the time doesn't count
        let music = [("completed", time("2027-01-05T16:00:00Z"))];
        add(tx, party, TASK, "Choose the music", &music)?;
        // From another program, or a later version
        let neighbours = [
            ("status", "waiting".into()),
            ("com.example.waiting-for", "an answer".into()),
        ];
        add(tx, party, TASK, "Tell the neighbours", &neighbours)?;
        // Not times that somebody can plan with
        let decorate = [
            ("start", AttributeValue::Bool(true)),
            ("due", "tomorrow".into()),
        ];
        add(tx, party, TASK, "Decorate", &decorate)?;
        // In something that only one application knows
        let note = add(tx, root, "com.example.note", "Garden", &[])?;
        add(tx, note, TASK, "Water the flowers", &[])?;
        // Still a part of "Book a room"
        let later = add(tx, room, "", "Later", &[])?;
        let key = add(tx, later, TASK, "Get the key", &[])?;
        add(tx, key, TASK, "Ask who has it", &[])?;
        Ok(())
    })
}

fn assigned() -> Result<Document> {
    document(ASSIGNED, |tx| {
        let root = NodeId::ROOT_NODE;
        let people = tx.add_source(PEOPLE, "People", "people.binc")?;
        let nowhere = tx.add_source(NOWHERE, "Others", "there-is-no-such-file.binc")?;
        let here = |node, name: &str| -> AttributeValue {
            Reference {
                name: name.to_string(),
                ..Reference::here(node)
            }
            .into()
        };
        let there =
            |source, node, name| -> AttributeValue { Reference::to(source, node, name).into() };
        // Those in the source
        let (walter, tom) = (NodeId::new(2), NodeId::new(7));

        let lena = add(tx, root, PERSON, "Lena Fischer", &[])?;
        let office = add(tx, root, "", "Office move", &[])?;
        // Their names were others before
        let drinks = [("assignee", here(lena, "Lena"))];
        add(tx, office, TASK, "Order drinks", &drinks)?;
        let books = [("assignee", there(people, walter, "Walter"))];
        add(tx, office, TASK, "Pack the books", &books)?;
        // They were removed, one from the source and one from this document
        let lease = [("assignee", there(people, NodeId::new(999), "Karl"))];
        add(tx, office, TASK, "Cancel the lease", &lease)?;
        let gone = [("assignee", here(NodeId::new(998), ""))];
        add(tx, office, TASK, "Return the keys", &gone)?;
        // The source can't be opened
        let van = [("assignee", there(nowhere, walter, "Marco"))];
        add(tx, office, TASK, "Drive the van", &van)?;
        // Not a reference
        let plants = [("assignee", "Ines".into())];
        add(tx, office, TASK, "Water the plants", &plants)?;
        let desks = [("assignee", there(people, walter, "Walter Sobchak"))];
        let desks = add(tx, office, TASK, "Carry the desks", &desks)?;
        let guest = [
            ("person", there(people, tom, "Tom Reed")),
            ("reply", "accepted".into()),
        ];
        add(tx, desks, PARTICIPANT, "Tom", &guest)?;
        let guest = [
            ("person", here(lena, "Lena Fischer")),
            ("reply", "declined".into()),
        ];
        add(tx, desks, PARTICIPANT, "Lena Fischer", &guest)?;
        add(tx, desks, PARTICIPANT, "A neighbour", &[])?;
        Ok(())
    })
}

/// All example files, with their contents
pub fn examples() -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/conventions/examples");
    let mut files = vec![];
    for (name, document) in [
        ("people.binc", people()?),
        ("tasks.binc", tasks()?),
        ("assigned.binc", assigned()?),
    ] {
        let mut bytes = vec![];
        document.write(&mut bytes)?;
        files.push((folder.join(name), bytes));
    }
    Ok(files)
}
