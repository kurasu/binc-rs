//! The example files for `docs/conventions`. What a program should find in them is written by hand, in the `.json` files
//! next to them.

use crate::{Result, parse_hex};
use binc::array::Array;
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
const ORGANIZATION: &str = "binc.organization";
const PLACE: &str = "binc.place";
const RECIPE: &str = "binc.recipe";
const PART: &str = "binc.recipe.part";
const INGREDIENT: &str = "binc.ingredient";
const STEP: &str = "binc.step";
const FILE: &str = "binc.file";
const REMINDER: &str = "binc.reminder";
const ARRAY: &str = "binc.array";
const AXIS: &str = "binc.array.axis";
const LABEL: &str = "binc.array.label";

/// Whoever knows a type may add nodes of it
const DATA: &str = "https://github.com/kurasu/binc#data";
const PEOPLE: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b01");
const TASKS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b02");
const ASSIGNED: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b03");
const EVENTS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b05");
const REPEATING: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b06");
const BOOKMARKS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b07");
const ORGANIZATIONS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b08");
const PLACES: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b09");
const RECIPES: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b0a");
const FILES: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b0b");
const REMINDERS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b0c");
const ARRAYS: Uuid = uuid!("7d0e6a52-6f0b-4c2e-9a39-0d6a3c8f5b0d");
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

/// A reference in the same document, with a name that can be another one than now
fn here(node: NodeId, name: &str) -> AttributeValue {
    Reference {
        name: name.to_string(),
        ..Reference::here(node)
    }
    .into()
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

fn organizations() -> Result<Document> {
    let logo = Image::new(parse_hex(PHOTO)?).ok_or("not an image")?;
    document(ORGANIZATIONS, |tx| {
        let root = NodeId::ROOT_NODE;
        let contact = |kind: &str, value: &str| [("kind", kind.into()), ("value", value.into())];
        let events = [
            ("uid", "9b0d7c1a-3d5e-4f0e-8f5b-1c2d3e4f5a03".into()),
            ("text", "Everything for a party".into()),
            ("logo", logo.into()),
            ("added", time("2026-12-27T10:00:00Z")),
        ];
        let events = add(tx, root, ORGANIZATION, "Example Events", &events)?;
        tx.set_tag(events, "work")?;
        let office = contact("email", "office@example.com");
        add(tx, events, CONTACT, "", &office)?;
        let address = contact("address", "1 Example Street\nExampletown");
        add(tx, events, CONTACT, "", &address)?;
        let page = [("url", "https://example.com/".into())];
        add(tx, events, BOOKMARK, "Their page", &page)?;
        let accounting = add(tx, events, ORGANIZATION, "Accounting", &[])?;
        let invoices = contact("email", "invoices@example.com");
        add(tx, accounting, CONTACT, "", &invoices)?;
        // A part of it as well, although there is a group in between
        let others = add(tx, events, FOLDER, "Others", &[])?;
        add(tx, others, ORGANIZATION, "Kitchen", &[])?;

        let person = |tx: &mut Transaction, name, text: Option<&str>, other| {
            let mut attributes = vec![];
            attributes.extend(text.map(|text| ("organization", text.into())));
            attributes.extend(other);
            add(tx, root, PERSON, name, &attributes)
        };
        let member = |node, name| Some(("member-of", here(node, name)));
        let walter = member(accounting, "Accounting");
        person(tx, "Walter Sobchak", Some("Accounting"), walter)?;
        person(tx, "Nora Lind", Some("Another Company"), None)?;
        // Somebody has changed the text later, with a program that only knows that
        let tom = member(accounting, "Accounting");
        person(tx, "Tom Reed", Some("Garden Club"), tom)?;
        // No text at all
        person(tx, "Lena Fischer", None, member(events, "Example Events"))?;
        // It had another name then. Both still say the same.
        let ines = member(events, "Events and More");
        person(tx, "Ines Costa", Some("Events and More"), ines)?;
        // Somebody has made the text empty, so there is none
        let priya = member(events, "Example Events");
        person(tx, "Priya Nair", Some(""), priya)?;
        // It was removed
        let marco = member(NodeId::new(999), "Chess Club");
        person(tx, "Marco Rossi", Some("Chess Club"), marco)?;
        // Not a reference
        let karl = Some(("member-of", "Kitchen".into()));
        person(tx, "Karl Weber", Some("Kitchen"), karl)?;
        add(tx, root, "organization", "Not one for others", &[])?;
        Ok(())
    })
}

fn places() -> Result<Document> {
    document(PLACES, |tx| {
        let root = NodeId::ROOT_NODE;
        let at = |text: &str| ("position", AttributeValue::from(text));
        let hall = [
            ("address", "5 Example Street\nExampletown".into()),
            at("geo:52.5200,13.4050"),
            ("text", "The entrance is in the yard.".into()),
            ("added", time("2026-12-27T10:00:00Z")),
        ];
        let hall = add(tx, root, PLACE, "Community hall", &hall)?;
        let phone = [("kind", "phone".into()), ("value", "+1 555 0101".into())];
        add(tx, hall, CONTACT, "", &phone)?;
        let page = [("url", "https://example.org/hall".into())];
        add(tx, hall, BOOKMARK, "Prices", &page)?;
        let room = add(tx, hall, PLACE, "Small room", &[])?;
        let shed = [at("geo:52.5201,13.4062;u=40")];
        add(tx, hall, PLACE, "Shed", &shed)?;
        // South and west, and 520 meters high
        let meadow = [at("geo:-33.5,-70.25,520")];
        let meadow = add(tx, root, PLACE, "Meadow", &meadow)?;
        add(tx, root, PLACE, "Buoy", &[at("GEO:0,0;CRS=WGS84;x=1")])?;
        // Outside of the world, on another one, and in another form
        add(tx, root, PLACE, "Camp", &[at("geo:95,13")])?;
        add(tx, root, PLACE, "Crater", &[at("geo:1,2;crs=moon-2011")])?;
        add(tx, root, PLACE, "Station", &[at("52.5250, 13.3694")])?;
        add(tx, root, PLACE, "The bench at the lake", &[])?;

        let at = |tx: &mut Transaction, parent, kind, name, when: (&str, &str), text, place| {
            let mut attributes = vec![(when.0, time(when.1))];
            attributes.extend(Option::map(text, |text: &str| ("location", text.into())));
            attributes.extend(Option::map(place, |(node, name)| {
                ("place", here(node, name))
            }));
            add(tx, parent, kind, name, &attributes)
        };
        let start = ("start", "2026-03-02T18:00[Europe/Berlin]");
        let small = Some((room, "Small room"));
        let planning = at(
            tx,
            root,
            EVENT,
            "Planning",
            start,
            Some("Small room"),
            small,
        )?;
        tx.set_string(planning, "repeat", "FREQ=WEEKLY;COUNT=5")?;
        // Somewhere else, which is no place, another place, one without a text, and one that is the same
        let second = ("of", "2026-03-09T18:00");
        at(tx, planning, CHANGE, "", second, Some("Online"), None)?;
        let third = ("of", "2026-03-16T18:00");
        let to = Some((meadow, "Meadow"));
        at(tx, planning, CHANGE, "", third, Some("Meadow"), to)?;
        let fourth = ("of", "2026-03-23T18:00");
        let to = Some((hall, "Community hall"));
        at(tx, planning, CHANGE, "", fourth, None, to)?;
        let fifth = ("of", "2026-03-30T18:00");
        at(tx, planning, CHANGE, "At last", fifth, None, None)?;

        // Somebody has changed the text later, with a program that only knows that
        let day = ("start", "2026-07-04");
        let to = Some((meadow, "Meadow"));
        at(tx, root, EVENT, "Picnic", day, Some("Lake"), to)?;
        // It had another name then. Both still say the same.
        let to = Some((hall, "Old hall"));
        at(tx, root, EVENT, "Concert", day, Some("Old hall"), to)?;
        // Somebody has made the text empty, so there is none
        let to = Some((hall, "Community hall"));
        at(tx, root, EVENT, "Party", day, Some(""), to)?;
        // It was removed
        let to = Some((NodeId::new(999), "Library"));
        at(tx, root, EVENT, "Reading", day, None, to)?;
        add(tx, root, "place", "Not a place for others", &[])?;
        Ok(())
    })
}

fn recipes() -> Result<Document> {
    let photo = Image::new(parse_hex(PHOTO)?).ok_or("not an image")?;
    document(RECIPES, |tx| {
        let root = NodeId::ROOT_NODE;
        let baking = add(tx, root, FOLDER, "Baking", &[])?;
        let bread = [
            ("text", "For a large pan".into()),
            ("yield", "6 pieces".into()),
            ("prep-time", time("PT15M")),
            ("cook-time", time("PT10M")),
            ("total-time", time("PT1H25M")),
            ("added", time("2026-12-27T10:00:00Z")),
        ];
        let bread = add(tx, baking, RECIPE, "Flat bread", &bread)?;
        tx.set_tag(bread, "quick")?;
        let ingredient = |tx: &mut Transaction, parent, name, amount: &str, text: &str| {
            let fields = [("amount", amount), ("text", text)];
            let fields = fields.into_iter().filter(|(_, value)| !value.is_empty());
            let fields: Vec<_> = fields.map(|(field, value)| (field, value.into())).collect();
            add(tx, parent, INGREDIENT, name, &fields)
        };
        let step = |tx: &mut Transaction, parent, name, text: &str| {
            add(tx, parent, STEP, name, &[("text", text.into())])
        };
        ingredient(tx, bread, "flour", "300 g", "")?;
        ingredient(tx, bread, "water", "180 ml", "lukewarm")?;
        ingredient(tx, bread, "salt", "1 pinch", "")?;
        step(tx, bread, "", "Mix everything, and knead for five minutes.")?;
        let rest = step(tx, bread, "Rest", "Cover it, and wait for an hour.")?;
        tx.set_attribute(rest, "photo", photo.clone())?;
        let top = add(tx, bread, PART, "For the top", &[])?;
        ingredient(tx, top, "garlic", "2-3 cloves", "finely chopped")?;
        step(tx, top, "", "Fry it with the bread.")?;
        let page = [("url", "https://example.com/bread".into())];
        add(tx, bread, BOOKMARK, "Where it is from", &page)?;
        // Still a part of the recipe, although it is in a group
        let optional = add(tx, bread, FOLDER, "If you like", &[])?;
        ingredient(tx, optional, "sesame", "a little", "")?;
        // A recipe of its own, and a task that is not a part of it
        let butter = add(tx, bread, RECIPE, "Herb butter", &[])?;
        ingredient(tx, butter, "butter", "1/2 cup", "")?;
        add(tx, bread, TASK, "Buy flour", &[])?;

        // A photo of a card, and what an import makes of a text that it can't take apart
        let card = [("photo", photo.into())];
        add(tx, root, RECIPE, "Plum cake", &card)?;
        let stock = [("total-time", time("P2D"))];
        let stock = add(tx, root, RECIPE, "Soup stock", &stock)?;
        ingredient(tx, stock, "1 bunch of carrots, peeled", "", "")?;
        // Values of other types, and a time that can't be
        let wrong = [
            ("yield", AttributeValue::U8(4)),
            ("prep-time", "ten minutes".into()),
            ("cook-time", time("-PT10M")),
            ("total-time", time("PT0S")),
        ];
        add(tx, root, RECIPE, "Unknown values", &wrong)?;
        // Not in a recipe, and not one for others
        ingredient(tx, root, "sugar", "1 kg", "")?;
        add(tx, root, "recipe", "Not a recipe for others", &[])?;
        Ok(())
    })
}

fn small_files() -> Result<Document> {
    let image = Image::new(parse_hex(PHOTO)?).ok_or("not an image")?;
    document(FILES, |tx| {
        let root = NodeId::ROOT_NODE;
        let data = |bytes: &[u8]| ("data", AttributeValue::Binary(bytes.into()));
        let kind = |text: &str| ("media-type", AttributeValue::from(text));
        let added = ("added", time("2026-12-27T10:00:00Z"));
        let start = [("start", time("2027-02-20T20:00[Europe/Berlin]"))];
        let concert = add(tx, root, EVENT, "Concert", &start)?;
        let ticket = [
            data(b"%PDF-1.7\n%%EOF\n"),
            kind("application/pdf"),
            added,
            ("text", "For two people".into()),
        ];
        let ticket = add(tx, concert, FILE, "ticket.pdf", &ticket)?;
        tx.set_tag(ticket, "print")?;
        let poster = [("data", AttributeValue::from(image))];
        add(tx, concert, FILE, "poster.png", &poster)?;

        // Files that are only kept, one of them for something
        let papers = add(tx, root, FOLDER, "Papers", &[])?;
        // Elsewhere, for example because it is too large
        let film = [kind("video/mp4")];
        add(tx, papers, FILE, "film.mp4", &film)?;
        add(tx, papers, FILE, "empty.txt", &[data(b"")])?;
        let invoice = [
            data(b"12.50"),
            kind("text/plain"),
            ("about", here(concert, "Concert")),
        ];
        add(tx, papers, FILE, "invoice.txt", &invoice)?;
        let lost = [
            data(b"?"),
            ("about", here(NodeId::new(999), "Old contract")),
        ];
        add(tx, papers, FILE, "scan", &lost)?;

        // What is about something else doesn't belong to the task
        let lamp = add(tx, root, TASK, "Buy a lamp", &[])?;
        let page = [("url", "https://example.com/lamp".into())];
        add(tx, lamp, BOOKMARK, "The lamp", &page)?;
        let way = [
            ("url", "https://example.org/way".into()),
            ("about", here(concert, "Concert")),
        ];
        add(tx, lamp, BOOKMARK, "How to get there", &way)?;
        let form = [data(b"Name:"), ("about", here(concert, "Concert"))];
        add(tx, lamp, FILE, "form.txt", &form)?;
        // Not a reference, so it is about the task
        let plan = [data(b"1, 2"), ("about", "Concert".into())];
        add(tx, lamp, FILE, "plan.csv", &plan)?;

        let walter = add(tx, root, PERSON, "Walter Sobchak", &[])?;
        // The name must not say where it is saved, and the other values are of other types
        let script = [
            ("data", "rm".into()),
            ("media-type", true.into()),
            ("added", time("2026-12-27")),
        ];
        add(tx, walter, FILE, "../../start.sh", &script)?;
        let group = add(tx, lamp, "", "Group", &[])?;
        add(tx, group, FILE, "note.txt", &[data(b"old")])?;
        add(tx, root, "file", "Not a file for others", &[])?;
        Ok(())
    })
}

fn reminders() -> Result<Document> {
    document(REMINDERS, |tx| {
        let root = NodeId::ROOT_NODE;
        let remind = |tx: &mut Transaction, parent, name, at: &str, relative_to: Option<&str>| {
            let mut attributes = vec![("at", time(at))];
            attributes.extend(relative_to.map(|r| ("relative-to", r.into())));
            add(tx, parent, REMINDER, name, &attributes)
        };
        let meeting = [("duration", "PT1H30M"), ("repeat", "FREQ=WEEKLY;COUNT=4")];
        let start = "2027-01-11T18:00[Europe/Berlin]";
        let meeting = plan(tx, root, "Planning", start, &meeting)?;
        remind(tx, meeting, "", "-PT15M", None)?;
        remind(tx, meeting, "Print the plan", "-P1D", Some("start"))?;
        remind(tx, meeting, "Close the windows", "PT0S", Some("end"))?;
        remind(tx, meeting, "Order the food", "2027-01-08T12:00", None)?;
        let second = [
            ("of", time("2027-01-18T18:00")),
            ("status", "cancelled".into()),
        ];
        let second = add(tx, meeting, CHANGE, "", &second)?;
        remind(tx, second, "", "-PT1H", None)?;
        let third = [
            ("of", time("2027-01-25T18:00")),
            ("start", time("2027-01-26T10:00[Europe/Berlin]")),
        ];
        let third = add(tx, meeting, CHANGE, "Planning, in the morning", &third)?;
        remind(tx, third, "", "-PT1H", None)?;
        let fourth = remind(tx, third, "Get the key", "2027-01-25T09:00:00Z", None)?;
        tx.set_attribute(fourth, "added", time("2026-12-27T10:00:00Z"))?;

        // The clock changes in the night before
        let start = "2027-03-28T09:00[Europe/Berlin]";
        let breakfast = plan(tx, root, "Breakfast", start, &[])?;
        remind(tx, breakfast, "Same time on the clock", "-P1D", None)?;
        remind(tx, breakfast, "24 hours", "-PT24H", None)?;
        // It has no end
        remind(tx, breakfast, "", "PT0S", Some("end"))?;
        let birthday = [("repeat", "FREQ=YEARLY;COUNT=2")];
        let birthday = plan(tx, root, "Birthday", "2027-05-01", &birthday)?;
        remind(tx, birthday, "Call", "-PT15H", None)?;
        remind(tx, birthday, "It was yesterday", "PT0S", Some("end"))?;
        let start = "2027-03-20T15:00[America/New_York]";
        let call = plan(tx, root, "Video call", start, &[("duration", "P1D")])?;
        remind(tx, call, "", "-PT10M", None)?;
        remind(tx, call, "", "-P1D", Some("end"))?;
        let run = plan(tx, root, "Morning run", "2027-06-01T07:00", &[])?;
        remind(tx, run, "", "PT0S", None)?;
        let concert = plan(
            tx,
            root,
            "Concert",
            "2027-02-20T20:00[Europe/Berlin]",
            &[("status", "cancelled")],
        )?;
        remind(tx, concert, "", "-PT1H", None)?;
        remind(tx, concert, "", "2027-02-20T12:00", None)?;

        let due = [("due", time("2027-02-15"))];
        let invite = add(tx, root, TASK, "Send invitations", &due)?;
        remind(tx, invite, "", "2027-02-13T10:00", None)?;
        remind(tx, invite, "", "-P1D", None)?;
        remind(tx, invite, "", "PT18H", Some("end"))?;
        // It has no start
        remind(tx, invite, "", "-PT1H", Some("start"))?;
        let done = [("status", "completed".into()), due[0].clone()];
        let done = add(tx, root, TASK, "Book a room", &done)?;
        remind(tx, done, "", "-P1D", None)?;

        // When nobody knows when that is, nothing happens
        remind(tx, run, "", "-PT1H", Some("middle"))?;
        remind(tx, run, "", "2027-06-01", None)?;
        add(tx, run, REMINDER, "", &[("at", "-PT1H".into())])?;
        add(tx, run, REMINDER, "", &[])?;

        // Those for the events of others
        let mine = add(tx, root, FOLDER, "Mine", &[])?;
        let events = tx.add_source(EVENTS, "Events", "events.binc")?;
        let about = |tx: &mut Transaction, parent, at, about: AttributeValue| {
            let id = remind(tx, parent, "", at, None)?;
            tx.set_attribute(id, "about", about)
        };
        about(tx, mine, "-PT2H", here(birthday, "Birthday"))?;
        let there = Reference::to(events, NodeId::new(2), "Planning");
        about(tx, mine, "-PT2H", there.into())?;
        about(tx, mine, "-PT30M", here(third, "Planning"))?;
        // It belongs to what it is about, and not to what it is in
        about(tx, invite, "-PT3H", here(run, "Morning run"))?;
        // It was removed, and this one belongs to nothing
        about(tx, mine, "2027-01-10T10:00", here(NodeId::new(999), "Old"))?;
        remind(tx, mine, "", "2027-01-10T10:00", None)?;
        add(tx, root, "reminder", "Not a reminder for others", &[])?;
        Ok(())
    })
}

/// It has units (SP21), so programs for v1.1 only read the rest of it
fn arrays() -> Result<Document> {
    type Numbers<'a> = (Array, &'a str);
    fn array(
        tx: &mut Transaction,
        parent: NodeId,
        name: &str,
        (values, unit): Numbers,
    ) -> Edit<NodeId> {
        let id = add(tx, parent, ARRAY, name, &[])?;
        tx.set_attribute_with_unit(id, "values", values, unit)?;
        Ok(id)
    }
    /// The attributes have a value and a unit
    fn axis(
        tx: &mut Transaction,
        parent: NodeId,
        name: &str,
        dimension: u8,
        attributes: &[(&str, AttributeValue, &str)],
    ) -> Edit<NodeId> {
        let id = add(tx, parent, AXIS, name, &[("dimension", dimension.into())])?;
        for (attribute, value, unit) in attributes {
            match unit.is_empty() {
                true => tx.set_attribute(id, attribute, value.clone())?,
                false => tx.set_attribute_with_unit(id, attribute, value.clone(), unit)?,
            }
        }
        Ok(id)
    }
    let photo = Image::new(parse_hex(PHOTO)?).ok_or("not an image")?;
    let temperature = Array::new(&[4], &[21.5f32, 21.25, f32::NAN, 21.0])?;
    let humidity = Array::new(&[4], &[40u8, 41, 255, 42])?;
    let door = Array::new(&[3], &[false, true, true])?;
    let pressure = Array::new(&[2], &[1013i16, -999])?;
    let pixels: Vec<u8> = (0..12).collect();
    let pixels = Array::new(&[2, 2, 3], &pixels)?;
    let pulse = Array::new(&[3], &[90i32, 120, 150])?;
    let distances = Array::new(&[3], &[0.5f64, 2.0, 5.0])?;
    let second = Array::new(&[2], &[95i32, 130])?;
    let pair = Array::new(&[2], &[1i64, -2])?;
    document(ARRAYS, |tx| {
        let root = NodeId::ROOT_NODE;
        let begin = time("2026-12-27T10:00:00Z");
        // A table, with one array for each column
        let about = [
            ("text", "With the sensor on the shelf".into()),
            ("added", begin.clone()),
        ];
        let office = add(tx, root, ARRAY, "Office", &about)?;
        let seconds = [("start", begin.clone(), ""), ("step", 10u8.into(), "s")];
        axis(tx, office, "Time", 0, &seconds)?;
        array(tx, office, "Temperature", (temperature, "Cel"))?;
        let humidity = array(tx, office, "Humidity", (humidity, "%"))?;
        tx.set_attribute(humidity, "missing", 255u8)?;
        // One is shorter, and one has an axis of its own
        array(tx, office, "Door is open", (door, ""))?;
        let pressure = array(tx, office, "Pressure", (pressure, "hPa"))?;
        tx.set_attribute(pressure, "missing", -999.0)?;
        let later = time("2026-12-27T10:05:00Z");
        let minutes = [("start", later, ""), ("step", 0.5.into(), "min")];
        axis(tx, pressure, "Later", 0, &minutes)?;

        // The order of the axes means nothing
        let picture = array(tx, root, "Picture", (pixels, ""))?;
        let width = [("start", 10u8.into(), "mm"), ("step", (-0.5).into(), "mm")];
        axis(tx, picture, "Width", 1, &width)?;
        axis(tx, picture, "Height", 0, &[("step", 0.25.into(), "mm")])?;
        let color = axis(tx, picture, "Color", 2, &[])?;
        for name in ["red", "green", "blue"] {
            add(tx, color, LABEL, name, &[])?;
        }

        // Positions that aren't at the same distance, and too few numbers for them in the second array
        let run = array(tx, root, "Pulse", (pulse, "/min"))?;
        axis(
            tx,
            run,
            "Distance",
            0,
            &[("values", distances.into(), "km")],
        )?;
        array(tx, run, "Pulse, second time", (second, "/min"))?;

        // A moment and a length, two different units, no distance at all, and too few labels
        let wrong = [("start", begin, ""), ("step", 1u8.into(), "m")];
        let one = array(tx, root, "Unknown unit", (pair.clone(), ""))?;
        axis(tx, one, "Way", 0, &wrong)?;
        // Only the first one for a dimension counts, and there is no sixth dimension
        axis(tx, one, "Way, again", 0, &[("step", 2u8.into(), "m")])?;
        axis(tx, one, "Nothing", 5, &[])?;
        let wrong = [("start", 1u8.into(), "km"), ("step", 1u8.into(), "m")];
        let two = array(tx, root, "Two units", (pair.clone(), ""))?;
        axis(tx, two, "Way", 0, &wrong)?;
        let three = array(tx, root, "No distance", (pair.clone(), ""))?;
        axis(tx, three, "Way", 0, &[("step", 0u8.into(), "m")])?;
        let four = array(tx, root, "One label", (pair.clone(), ""))?;
        let side = axis(tx, four, "Side", 0, &[])?;
        add(tx, side, LABEL, "left", &[])?;

        // In a folder, it has nothing to do with the array around that
        let others = add(tx, two, FOLDER, "Others", &[])?;
        array(tx, others, "Without axes", (pair, "kg"))?;
        add(tx, root, ARRAY, "No array", &[("values", photo.into())])?;
        add(tx, root, "array", "Not an array for others", &[])?;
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
        ("organizations.binc", organizations()?),
        ("places.binc", places()?),
        ("recipes.binc", recipes()?),
        ("files.binc", small_files()?),
        ("reminders.binc", reminders()?),
        ("arrays.binc", arrays()?),
    ] {
        let mut bytes = vec![];
        document.write(&mut bytes)?;
        files.push((folder.join(name), bytes));
    }
    Ok(files)
}
