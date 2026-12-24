//! Several people who change the same text (SP19)

use binc::alias::{AliasMap, Origin};
use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::error::Error;
use binc::journal::Journal;
use binc::moved::Moved;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::replica::{Replica, Unconfirmed};
use binc::text::{Inherit, Selection, Text};
use binc::transaction::Transaction;
use std::iter::empty;
use uuid::Uuid;

const ROOT: NodeId = NodeId::ROOT_NODE;

/// The confirmed document, which does what a server does with the changes of several people
struct Server(Document);

impl Server {
    fn new(text: &str) -> Server {
        let mut document = Document::default();
        document
            .transact(|tx| tx.set_attribute(ROOT, "text", Text::from(text)))
            .unwrap();
        Server(document)
    }

    fn client(&self, session: u128) -> Replica {
        let mut client = Replica::new(Uuid::from_u128(session));
        self.update(&mut client);
        client
    }

    /// Send everything that a client doesn't have
    fn update(&self, client: &mut Replica) {
        let journal = &self.0.journal;
        let mut bytes = vec![];
        let range = client.revision()..journal.len();
        journal.write_operations(range, &mut bytes).unwrap();
        client.receive(&bytes).unwrap();
        client.update_view();
    }

    /// Accept what a client has not sent yet. It hears of that with the next `update`.
    fn accept(&mut self, client: &Replica) -> Result<(), Error> {
        let mut moved = Moved::default();
        let known = client.revision();
        for (i, operation) in self.0.journal.operations()[known..].iter().enumerate() {
            moved.note(operation, known + i + 1);
            moved.note_shift(operation);
        }
        let mut aliases = AliasMap::default();
        for draft in client.drafts() {
            let sent = Journal::parse_operations(&draft.encode())?;
            let (all, origin) = (0..sent.len(), Origin::default());
            let places = &mut empty();
            self.0
                .accept(&sent, all, origin, &mut aliases, places, &mut moved)?;
        }
        Ok(())
    }

    fn change(&mut self, edit: impl FnOnce(&mut Transaction) -> Result<(), Error>) {
        self.0.transact(edit).unwrap();
    }
}

fn text(nodes: &NodeStore) -> &Text {
    let id = nodes.attribute_names.get_index("text").unwrap();
    let root = nodes.get(ROOT).unwrap();
    match root.attributes.iter().find(|a| a.key == id).unwrap().value {
        AttributeValue::Text(ref text) => text,
        ref other => panic!("{other}"),
    }
}

fn show(client: &Replica) -> String {
    text(client.nodes()).to_string()
}

fn splice(
    start: usize,
    remove: usize,
    insert: &str,
) -> impl Fn(&mut Transaction) -> Result<(), Error> + '_ {
    move |tx| tx.splice_text(ROOT, "text", start, remove, insert, Inherit::Before)
}

fn cursor(client: &Replica, head: usize) -> Selection {
    let attribute = client.nodes().attribute_names.get_index("text").unwrap();
    Selection {
        node: ROOT,
        attribute,
        anchor: head,
        head,
    }
}

#[test]
fn two_people_type_at_the_same_time() {
    let mut server = Server::new("one two");
    let (mut a, mut b) = (server.client(1), server.client(2));
    a.transact(splice(3, 0, ",")).unwrap();
    b.transact(splice(7, 0, "!")).unwrap();
    b.transact(splice(4, 1, "T")).unwrap();
    server.accept(&a).unwrap();
    server.accept(&b).unwrap();
    server.update(&mut a);
    server.update(&mut b);
    assert_eq!(show(&a), "one, Two!");
    assert_eq!(show(&a), show(&b));
    assert_eq!(a.drafts().len() + b.drafts().len(), 0);
}

/// Every letter is sent on its own, and still the words don't mix
#[test]
fn words_at_the_same_place_stay_together() {
    let mut server = Server::new("[]");
    let (mut a, mut b) = (server.client(1), server.client(2));
    let next = |client: &Replica, typed: &str| match typed {
        "" => 1,
        typed => show(client).find(typed).unwrap() + typed.len(),
    };
    for i in 0..3 {
        let (start, other) = (next(&a, &"abc"[..i]), next(&b, &"xyz"[..i]));
        a.transact(splice(start, 0, &"abc"[i..=i])).unwrap();
        b.transact(splice(other, 0, &"xyz"[i..=i])).unwrap();
        server.accept(&a).unwrap();
        server.accept(&b).unwrap();
        server.update(&mut a);
        server.update(&mut b);
    }
    assert_eq!(show(&a), show(&b));
    let all = show(&a);
    assert!(all.contains("abc") && all.contains("xyz"), "{all}");
}

#[test]
fn what_others_insert_in_a_removed_range_stays() {
    let mut server = Server::new("one two three");
    let (mut a, mut b) = (server.client(1), server.client(2));
    a.transact(splice(4, 9, "")).unwrap();
    b.transact(splice(7, 0, "NEW")).unwrap();
    server.accept(&b).unwrap();
    server.accept(&a).unwrap();
    server.update(&mut a);
    server.update(&mut b);
    assert_eq!(show(&a), "one NEW");
    assert_eq!(show(&b), "one NEW");

    // Undo brings back what was removed here, in one piece
    a.undo();
    assert_eq!(show(&a), "one two threeNEW");
}

#[test]
fn undo_after_changes_by_others() {
    let mut server = Server::new("hello");
    let (mut a, mut b) = (server.client(1), server.client(2));
    a.transact(splice(5, 0, " world")).unwrap();
    server.accept(&a).unwrap();
    server.update(&mut a);
    server.update(&mut b);
    b.transact(splice(0, 0, "Oh, ")).unwrap();
    b.transact(splice(12, 0, "ly")).unwrap();
    server.accept(&b).unwrap();
    server.update(&mut a);
    assert_eq!(show(&a), "Oh, hello wolyrld");
    a.undo();
    assert_eq!(show(&a), "Oh, helloly");
    a.redo();
    assert_eq!(show(&a), "Oh, hello wolyrld");
}

#[test]
fn the_cursor_stays_behind_its_letter() {
    let mut server = Server::new("one two");
    let (mut a, mut b) = (server.client(1), server.client(2));
    a.set_selection(Some(cursor(&a, 4)));
    b.transact(splice(0, 3, "ein")).unwrap();
    b.transact(splice(0, 0, ">> ")).unwrap();
    // Something new at the cursor is behind it
    b.transact(splice(7, 0, "X")).unwrap();
    server.accept(&b).unwrap();
    server.update(&mut a);
    assert_eq!(show(&a), ">> ein Xtwo");
    assert_eq!(a.selection().unwrap().head, 7);

    // What is typed here is in front of the cursor
    a.transact(splice(7, 0, "ab")).unwrap();
    assert_eq!(a.selection().unwrap().head, 9);
    // The others don't know that yet
    assert_eq!(a.confirmed_selection().unwrap().head, 7);
}

#[test]
fn a_text_that_was_replaced() {
    let mut server = Server::new("one two");
    let mut a = server.client(1);
    a.transact(splice(7, 0, "!")).unwrap();
    server.change(|tx| tx.set_attribute(ROOT, "text", Text::from("1 2")));
    assert!(server.accept(&a).is_err());
    server.update(&mut a);
    // It is given up here as well
    assert_eq!(show(&a), "1 2");
    assert!(a.drafts().all(|d| d.known.is_none()));
    a.reject_first();
    a.update_view();
    assert_eq!(show(&a), "1 2");
    assert!(!a.can_undo());
}

/// A change of the text that isn't possible for another reason. The later ones, and undo, go on without it.
#[test]
fn a_change_that_is_rejected() {
    let mut server = Server::new("one two");
    server.change(|tx| tx.add_node("", ROOT).map(|_| ()));
    let mut a = server.client(1);
    a.transact(splice(0, 0, "<")).unwrap();
    a.transact(|tx| {
        tx.set_name(NodeId::new(1), "gone")?;
        splice(1, 0, "LOST ")(tx)
    })
    .unwrap();
    a.transact(splice(13, 0, ">")).unwrap();
    assert_eq!(show(&a), "<LOST one two>");
    server.change(|tx| tx.remove_node(NodeId::new(1)));
    server.update(&mut a);
    assert_eq!(show(&a), "<one two>");
    a.undo();
    assert_eq!(show(&a), "<one two");
    a.undo();
    assert_eq!(show(&a), "one two");
}

#[test]
fn formats_with_changes_by_others() {
    let mut server = Server::new("one two");
    let (mut a, mut b) = (server.client(1), server.client(2));
    let bold = |tx: &mut Transaction| tx.format_text(ROOT, "text", 0, 7, "bold", Some(true.into()));
    a.transact(bold).unwrap();
    b.transact(splice(3, 0, " and")).unwrap();
    server.accept(&b).unwrap();
    server.accept(&a).unwrap();
    server.update(&mut a);
    server.update(&mut b);
    // It is one word for whoever makes it bold
    let runs = text(a.nodes()).runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].0, 0..11);
    assert_eq!(text(a.nodes()), text(b.nodes()));
    a.undo();
    assert!(text(a.nodes()).runs()[0].1.is_empty());
}

/// A program stops, and starts again with the changes that were not sent
#[test]
fn unsent_changes_that_were_stored() {
    let mut server = Server::new("one two");
    let mut a = server.client(1);
    a.transact(splice(7, 0, " three")).unwrap();
    let (confirmed, unconfirmed): (_, Unconfirmed) = (a.confirmed().clone(), a.unconfirmed());
    server.change(splice(0, 0, "zero "));
    let mut a = Replica::resume(Uuid::from_u128(3), confirmed, unconfirmed);
    assert_eq!(show(&a), "one two three");
    server.update(&mut a);
    assert_eq!(show(&a), "zero one two three");
    server.0 = {
        let revision = server.0.num_operations();
        server.0.compact(revision).unwrap().unwrap()
    };
    // Its history is another one now, and it has nothing new
    a.restart();
    server.update(&mut a);
    assert!(show(&a).starts_with("zero one two"), "{}", show(&a));
}

/// Undo in a file, where nobody else changes anything
#[test]
fn typing_in_a_file() {
    let mut document = Server::new("").0;
    for (i, c) in "a word".char_indices() {
        document.transact(splice(i, 0, &c.to_string())).unwrap();
    }
    assert_eq!(text(&document.nodes).to_string(), "a word");
    while document.can_undo() && !text(&document.nodes).is_empty() {
        document.undo();
    }
    document.redo();
    assert!("a word".starts_with(&text(&document.nodes).to_string()));
}

#[test]
fn the_selection_of_a_document() {
    let mut document = Server::new("one two").0;
    let attribute = document.nodes.attribute_names.get_index("text").unwrap();
    let at = |anchor: usize, head: usize| Selection {
        node: ROOT,
        attribute,
        anchor,
        head,
    };
    let place = |document: &Document| {
        let selection = document.selection().unwrap();
        (selection.anchor, selection.head)
    };
    document.set_selection(Some(at(3, 3)));
    // Typing finds the cursor in the transaction, and leaves it behind the letter
    for letter in ["x", "y"] {
        document
            .transact(|tx| {
                let head = tx.selection().unwrap().head;
                tx.splice_text(ROOT, "text", head, 0, letter, Inherit::Before)
            })
            .unwrap();
    }
    assert_eq!(text(&document.nodes).to_string(), "onexy two");
    assert_eq!(place(&document), (5, 5));
    // Undo goes to what it has changed
    document.set_selection(Some(at(9, 9)));
    document.undo();
    assert_eq!(place(&document).1, 3);
    document.redo();
    assert_eq!(text(&document.nodes).to_string(), "onexy two");
    assert_eq!(place(&document).1, 5);
    // Nothing happens to it if a transaction fails
    let failed = document.transact(|tx| {
        tx.splice_text(ROOT, "text", 0, 0, "abc", Inherit::None)?;
        tx.splice_text(ROOT, "text", 1000, 0, "abc", Inherit::None)
    });
    assert!(failed.is_err());
    assert_eq!(place(&document).1, 5);
    // What is selected is gone
    document.set_selection(Some(at(0, 9)));
    document.transact(splice(0, 9, "")).unwrap();
    assert_eq!(place(&document), (0, 0));
}
