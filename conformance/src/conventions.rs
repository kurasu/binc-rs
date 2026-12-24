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
const EVENT: &str = "binc.event";
const CHANGE: &str = "binc.event.change";
const BOOKMARK: &str = "binc.bookmark";
const FOLDER: &str = "binc.folder";

/// Whoever knows a type may add nodes of it
const DATA: &str = "https://github.com/kurasu/binc#data";
const PEOPLE: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b01");
const TASKS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b02");
const ASSIGNED: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b03");
const EVENTS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b05");
const REPEATING: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b06");
const BOOKMARKS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b07");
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

/// Add something that starts at a time, with attributes that are all texts, except for times
fn plan(
    tx: &mut Transaction,
    parent: NodeId,
    name: &str,
    start: &str,
    others: &[(&str, &str)],
) -> Edit<NodeId> {
    let mut attributes = vec![("start", time(start))];
    for (attribute, value) in others {
        let is_time = ["duration", "of"].contains(attribute);
        let value = if is_time {
            time(value)
        } else {
            (*value).into()
        };
        attributes.push((attribute, value));
    }
    add(tx, parent, EVENT, name, &attributes)
}

/// Everything with a time zone is in the past, because countries can still change the rules for later years
fn events() -> Result<Document> {
    document(EVENTS, |tx| {
        let root = NodeId::ROOT_NODE;
        let people = tx.add_source(PEOPLE, "People", "people.binc")?;
        let party = add(tx, root, "", "Spring party", &[])?;
        let meeting = [
            ("duration", "PT1H30M"),
            ("location", "Room 1"),
            ("text", "Bring your ideas.\nAnd a pen."),
            ("uid", "9b0d7c1a-3d5e-4f0e-8f5b-1c2d3e4f5a02"),
        ];
        let start = "2026-03-12T18:00[Europe/Berlin]";
        let meeting = plan(tx, party, "Planning", start, &meeting)?;
        tx.set_tag(meeting, "important")?;
        let tom = Reference::to(people, NodeId::new(7), "Tom");
        let guest = [("person", tom.into()), ("reply", "accepted".into())];
        add(tx, meeting, PARTICIPANT, "Tom", &guest)?;
        add(tx, meeting, PARTICIPANT, "Somebody from the venue", &[])?;
        // Still a task, although it is in an event
        add(tx, meeting, TASK, "Print the plan", &[])?;
        // Summer time begins in that night
        let start = "2026-03-28T19:00[Europe/Berlin]";
        plan(tx, party, "Party", start, &[("duration", "PT8H")])?;
        let start = "2026-03-28T09:00[Europe/Berlin]";
        plan(tx, party, "Rent a van", start, &[("duration", "P1D")])?;
        let trip = [("duration", "P3D"), ("status", "tentative")];
        plan(tx, root, "Company trip", "2026-06-12", &trip)?;
        // Hours don't fit to a day
        let hours = [("duration", "PT5H")];
        plan(tx, root, "Open day", "2026-06-20", &hours)?;
        // At 7:00, wherever somebody is
        plan(tx, root, "Wake-up call", "2026-03-29T07:00", &[])?;
        let start = "2026-03-20T15:00[America/New_York]";
        plan(tx, root, "Video call", start, &[("duration", "PT1H")])?;
        // A time zone that nobody knows
        let start = "2026-04-01T12:00[Example/Nowhere]";
        plan(tx, root, "Call the station", start, &[("duration", "PT1H")])?;
        let start = "2026-05-02T20:00[Europe/Berlin]";
        plan(tx, root, "Concert", start, &[("status", "cancelled")])?;
        // From another program, or a later version
        let postponed = [("status", "postponed")];
        plan(tx, root, "Market", "2026-05-09", &postponed)?;
        // Not times that somebody can plan with
        plan(tx, root, "Webinar", "2026-03-25T17:00Z", &[])?;
        let soon = [
            ("start", "soon".into()),
            ("com.example.color", "red".into()),
        ];
        add(tx, root, EVENT, "Fireworks", &soon)?;
        // In something that only one application knows, and in a task
        let note = add(tx, root, "com.example.note", "Ideas", &[])?;
        plan(tx, note, "Picnic", "2026-07-04", &[])?;
        let tent = add(tx, root, TASK, "Set up the tent", &[])?;
        let start = "2026-03-27T08:00[Europe/Berlin]";
        plan(tx, tent, "Delivery", start, &[("duration", "PT30M")])?;
        Ok(())
    })
}

fn repeating() -> Result<Document> {
    document(REPEATING, |tx| {
        let root = NodeId::ROOT_NODE;
        let people = tx.add_source(PEOPLE, "People", "people.binc")?;
        let tom = Reference::to(people, NodeId::new(7), "Tom Reed");

        // Everything that can change
        let weekly = [
            ("duration", "PT1H30M"),
            ("repeat", "FREQ=WEEKLY;COUNT=4"),
            ("location", "Room 1"),
        ];
        let start = "2026-03-16T10:00[Europe/Berlin]";
        let weekly = plan(tx, root, "Weekly meeting", start, &weekly)?;
        let accepted = ("reply", "accepted".into());
        let guest = [("person", tom.clone().into()), accepted.clone()];
        add(tx, weekly, PARTICIPANT, "Tom Reed", &guest)?;
        add(tx, weekly, PARTICIPANT, "Lena Fischer", &[accepted])?;
        let cancelled = [
            ("of", time("2026-03-23T10:00")),
            ("status", "cancelled".into()),
        ];
        add(tx, weekly, CHANGE, "", &cancelled)?;
        let long = [
            ("of", time("2026-03-30T10:00")),
            ("start", time("2026-03-30T14:00[Europe/Berlin]")),
            ("duration", time("PT3H")),
            ("location", "Room 2".into()),
        ];
        let long = add(tx, weekly, CHANGE, "Long meeting", &long)?;
        // The same person with another name, somebody without a reference, and somebody new
        let guest = [("person", tom.into()), ("reply", "tentative".into())];
        add(tx, long, PARTICIPANT, "Tom", &guest)?;
        let declined = [("reply", "declined".into())];
        add(tx, long, PARTICIPANT, "Lena Fischer", &declined)?;
        add(tx, long, PARTICIPANT, "A guest", &[])?;
        // One more. The time zone was another one before, but that doesn't count.
        let extra = [("of", time("2026-04-02T10:00[America/New_York]"))];
        add(tx, weekly, CHANGE, "", &extra)?;

        // Two people have changed the same time, and in the end there is no location
        let reading = [
            ("duration", "PT2H"),
            ("repeat", "FREQ=WEEKLY;COUNT=2"),
            ("location", "Library"),
        ];
        let start = "2026-05-05T19:00[Europe/Berlin]";
        let reading = plan(tx, root, "Reading club", start, &reading)?;
        let first = [
            ("of", time("2026-05-12T19:00")),
            ("status", "tentative".into()),
            ("location", "Room 3".into()),
        ];
        add(tx, reading, CHANGE, "", &first)?;
        let second = [
            ("of", time("2026-05-12T19:00")),
            ("start", time("2026-05-13")),
            ("location", "".into()),
        ];
        add(tx, reading, CHANGE, "", &second)?;

        // Changes that have no effect: of another kind, and of no time
        let choir = [("repeat", "FREQ=WEEKLY;COUNT=2")];
        let choir = plan(tx, root, "Choir", "2026-01-07", &choir)?;
        for of in [Some(time("2026-01-14T10:00")), None] {
            let mut change = vec![("status", "cancelled".into())];
            change.extend(of.map(|of| ("of", of)));
            add(tx, choir, CHANGE, "", &change)?;
        }

        // The clocks change: it is skipped, happens twice, and is at another time in UTC
        let backup = [("duration", "PT1H"), ("repeat", "FREQ=DAILY;COUNT=3")];
        let start = "2026-03-28T02:30[Europe/Berlin]";
        plan(tx, root, "Backup", start, &backup)?;
        let start = "2026-10-25T02:30[Europe/Berlin]";
        let hours = [("duration", "PT2H")];
        let maintenance = plan(tx, root, "Maintenance", start, &hours)?;
        // It doesn't repeat, but there is one more
        let extra = [("of", time("2026-11-01T02:30"))];
        add(tx, maintenance, CHANGE, "", &extra)?;
        let start = "2026-10-21T10:00[Europe/Berlin]";
        let rule = "FREQ=DAILY;INTERVAL=2;UNTIL=20261029T090000Z";
        plan(tx, root, "Watering", start, &[("repeat", rule)])?;

        // The other forms of UNTIL
        let rule = "FREQ=WEEKLY;BYDAY=MO,WE,FR;UNTIL=20260116T070000";
        let run = [("duration", "PT45M"), ("repeat", rule)];
        plan(tx, root, "Morning run", "2026-01-05T07:00", &run)?;
        let rule = "FREQ=DAILY;UNTIL=20260703";
        let cleaning = [("repeat", rule)];
        plan(tx, root, "Cleaning", "2026-07-01", &cleaning)?;

        // The start is not a Tuesday, but the first of the three
        let rule = "FREQ=WEEKLY;BYDAY=TU;COUNT=3";
        let course = [("duration", "PT2H"), ("repeat", rule)];
        let start = "2026-09-03T18:00[Europe/Berlin]";
        plan(tx, root, "Course", start, &course)?;

        // Days that don't exist in every month or year
        let rent = [("repeat", "FREQ=MONTHLY;COUNT=3")];
        plan(tx, root, "Pay the rent", "2026-01-31", &rent)?;
        let leap = [("repeat", "FREQ=YEARLY")];
        plan(tx, root, "Leap day", "2024-02-29", &leap)?;

        // The last Friday, and the last day of work
        let start = "2026-01-30T12:00[Europe/Berlin]";
        let lunch = [("repeat", "FREQ=MONTHLY;BYDAY=-1FR")];
        plan(tx, root, "Team lunch", start, &lunch)?;
        let rule = "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3";
        plan(
            tx,
            root,
            "Close the books",
            "2026-01-30",
            &[("repeat", rule)],
        )?;

        // No program can know this one
        let walk = [("repeat", "every full moon")];
        plan(tx, root, "Night walk", "2026-01-03T20:00", &walk)?;
        // There is no such day after the first
        let rule = "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30";
        plan(tx, root, "Never again", "2026-02-01", &[("repeat", rule)])?;
        Ok(())
    })
}

fn bookmarks() -> Result<Document> {
    let icon = Image::new(parse_hex(PHOTO)?).ok_or("not an image")?;
    document(BOOKMARKS, |tx| {
        let root = NodeId::ROOT_NODE;
        let url = |text: &str| ("url", AttributeValue::from(text));
        let about = [("text", "Only what somebody has tried".into())];
        let cooking = add(tx, root, FOLDER, "Cooking", &about)?;
        tx.set_tag(cooking, "home")?;
        let soup = [
            url("https://example.com/soup?day=monday&for=2#salt"),
            ("added", time("2023-11-14T22:13:21Z")),
            (
                "text",
                "Half the salt is enough.\nBetter on the second day.".into(),
            ),
            ("icon", icon.into()),
            ("com.example.color", "red".into()),
        ];
        let soup = add(tx, cooking, BOOKMARK, "Soup of the day", &soup)?;
        tx.set_tag(soup, "quick")?;
        tx.set_tag(soup, "autumn")?;
        // It has no type, but is shown as a folder as well
        let bread = add(tx, cooking, "", "Bread", &[])?;
        add(
            tx,
            bread,
            BOOKMARK,
            "",
            &[url("https://example.net/bücher")],
        )?;
        // The same address in another folder
        let again = [url("https://example.com/soup?day=monday&for=2#salt")];
        add(tx, bread, BOOKMARK, "What goes with bread", &again)?;
        add(tx, cooking, FOLDER, "Empty", &[])?;

        // Links of other things. The one in the group is only a bookmark.
        let trip = add(tx, root, "", "Trip to the lake", &[])?;
        let cabin = [("due", time("2027-02-01"))];
        let cabin = add(tx, trip, TASK, "Book a cabin", &cabin)?;
        let view = [
            url("https://example.net/cabins?beds=4"),
            ("added", time("2026-12-21T09:30:00Z")),
        ];
        add(tx, cabin, BOOKMARK, "Cabins with a view", &view)?;
        let form = [url("https://example.net/form")];
        add(tx, cabin, BOOKMARK, "The form", &form)?;
        let later = add(tx, cabin, "", "Later", &[])?;
        let paths = [url("https://example.org/maps#north")];
        add(tx, later, BOOKMARK, "Map of the paths", &paths)?;
        let concert = plan(tx, trip, "Concert", "2027-02-20", &[])?;
        let page = [url("https://example.org/concert")];
        add(tx, concert, BOOKMARK, "Who is playing", &page)?;
        let nora = add(tx, trip, PERSON, "Nora Lind", &[])?;
        let blog = [url("https://example.com/nora")];
        add(tx, nora, BOOKMARK, "Pictures of last year", &blog)?;
        let note = add(tx, root, "com.example.note", "Garden", &[])?;
        let roses = [url("https://example.com/roses")];
        add(tx, note, BOOKMARK, "Roses", &roses)?;

        // Not only web pages. The first two are never opened.
        for (name, address) in [
            ("A script", "javascript:alert(1)"),
            ("A file", "file:///etc/hosts"),
            ("Write to Walter", "mailto:walter@example.com"),
            ("The plan", "binc://localhost/plans/party.binc"),
            // What is typed isn't always whole
            ("Without a scheme", "example.com/soup"),
        ] {
            add(tx, root, BOOKMARK, name, &[url(address)])?;
        }
        add(tx, root, BOOKMARK, "Nothing to open", &[])?;
        // Values of other types, and a day instead of a moment
        let wrong = [
            ("url", AttributeValue::U8(7)),
            ("added", time("2026-12-21")),
            ("icon", "https://example.com/icon.png".into()),
        ];
        add(tx, root, BOOKMARK, "Unknown values", &wrong)?;
        let other = [url("https://example.com/")];
        add(tx, root, "bookmark", "Not a bookmark for others", &other)?;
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
        ("events.binc", events()?),
        ("repeating.binc", repeating()?),
        ("bookmarks.binc", bookmarks()?),
    ] {
        let mut bytes = vec![];
        document.write(&mut bytes)?;
        files.push((folder.join(name), bytes));
    }
    Ok(files)
}
