//! Several people who change the same text (SP19)

use binc::alias::{AliasMap, Origin};
use binc::array::Array;
use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::error::Error;
use binc::journal::Journal;
use binc::moved::Moved;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::replica::{Replica, Unconfirmed};
use binc::text::{Inherit, Selection, Text, TextId, TextPosition};
use binc::transaction::Transaction;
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
        self.update_to(client, self.0.num_operations());
    }

    fn update_to(&self, client: &mut Replica, revision: usize) {
        self.send_to(client, revision);
        client.update_view();
    }

    /// Without updating the view, as when more is about to arrive
    fn send_to(&self, client: &mut Replica, revision: usize) {
        let journal = &self.0.journal;
        let mut bytes = vec![];
        let range = client.revision()..revision;
        journal.write_operations(range, &mut bytes).unwrap();
        client.receive(&bytes).unwrap();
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
            let places = &mut draft.places.iter().copied();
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
    Selection::cursor(TextPosition {
        text: TextId::attribute(ROOT, attribute),
        at: head,
    })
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
    assert_eq!(a.selection().unwrap().head.at, 7);

    // What is typed here is in front of the cursor
    a.transact(splice(7, 0, "ab")).unwrap();
    assert_eq!(a.selection().unwrap().head.at, 9);
    // The others don't know that yet
    assert_eq!(a.confirmed_selection().unwrap().head.at, 7);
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
    let text_id = TextId::attribute(ROOT, attribute);
    let position = |at: usize| TextPosition { text: text_id, at };
    let at = |anchor: usize, head: usize| Selection {
        anchor: position(anchor),
        head: position(head),
    };
    let place = |document: &Document| {
        let selection = document.selection().unwrap();
        (selection.anchor.at, selection.head.at)
    };
    document.set_selection(Some(at(3, 3)));
    // Typing finds the cursor in the transaction, and leaves it behind the letter
    for letter in ["x", "y"] {
        document
            .transact(|tx| {
                let head = tx.selection().unwrap().head.at;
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

/// The texts of all paragraphs, which are nodes below the root
fn paragraphs(nodes: &NodeStore) -> Vec<String> {
    let id = nodes.attribute_names.get_index("text").unwrap();
    let text = |node: &NodeId| TextId::attribute(*node, id).string_in(nodes);
    nodes.root().children.iter().filter_map(text).collect()
}

fn paragraph(client: &Replica, index: usize) -> NodeId {
    client.nodes().root().children[index]
}

/// The enter key in a paragraph
fn split(client: &mut Replica, index: usize, at: usize) {
    let old = paragraph(client, index);
    let length = paragraphs(client.nodes())[index].len();
    client
        .transact(|tx| {
            let new = tx.insert_node("paragraph", ROOT, index + 1)?;
            tx.move_text(old, "text", at, length - at, new, 0)
        })
        .unwrap();
}

/// Backspace at the start of a paragraph
fn join(client: &mut Replica, index: usize) {
    let (first, second) = (paragraph(client, index - 1), paragraph(client, index));
    let texts = paragraphs(client.nodes());
    client
        .transact(|tx| {
            let (from, to) = (&texts[index], &texts[index - 1]);
            tx.move_text(second, "text", 0, from.len(), first, to.len())?;
            tx.remove_node(second)
        })
        .unwrap();
}

fn type_in(client: &mut Replica, index: usize, at: usize, letters: &str) {
    let node = paragraph(client, index);
    let splice =
        |tx: &mut Transaction| tx.splice_text(node, "text", at, 0, letters, Inherit::Before);
    client.transact(splice).unwrap();
}

/// A server with some paragraphs, and two clients
fn with_paragraphs(texts: &[&str]) -> (Server, Replica, Replica) {
    let mut server = Server::new("");
    for text in texts {
        server.change(|tx| {
            let node = tx.add_node("paragraph", ROOT)?;
            tx.set_attribute(node, "text", Text::from(*text))
        });
    }
    let clients = (server.client(1), server.client(2));
    (server, clients.0, clients.1)
}

/// Everything of the first one arrives before that of the second one
fn exchange(server: &mut Server, first: &mut Replica, second: &mut Replica) -> Vec<String> {
    for client in [&mut *first, &mut *second] {
        server.accept(client).unwrap();
    }
    server.update(first);
    let expected = {
        // What the second one shows doesn't change when the server confirms it
        server.update(second);
        paragraphs(second.nodes())
    };
    assert_eq!(paragraphs(first.nodes()), expected);
    assert_eq!(paragraphs(&server.0.nodes)[1..], expected[1..]);
    expected
}

#[test]
fn enter_while_somebody_types() {
    for order in [false, true] {
        let (mut server, mut a, mut b) = with_paragraphs(&["one two", "end"]);
        split(&mut a, 0, 4);
        type_in(&mut b, 0, 7, " three");
        type_in(&mut b, 0, 3, "!");
        let (first, second) = if order {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        let result = exchange(&mut server, first, second);
        assert_eq!(result, ["one! ", "two three", "end"]);
    }
}

#[test]
fn backspace_while_somebody_types() {
    for order in [false, true] {
        let (mut server, mut a, mut b) = with_paragraphs(&["one", "two"]);
        join(&mut a, 1);
        type_in(&mut b, 1, 3, "3");
        type_in(&mut b, 1, 0, "2");
        type_in(&mut b, 0, 3, "1");
        let (first, second) = if order {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        assert_eq!(exchange(&mut server, first, second), ["one12two3"]);
    }
}

/// Both press enter in the same paragraph. The parts are in the right order, whoever is first.
#[test]
fn two_splits() {
    for (one, other, expected) in [
        (2, 4, ["ab", "cd", "ef"]),
        (4, 2, ["ab", "cd", "ef"]),
        (3, 3, ["abc", "", "def"]),
        (6, 2, ["ab", "cdef", ""]),
        (0, 2, ["", "ab", "cdef"]),
    ] {
        let (mut server, mut a, mut b) = with_paragraphs(&["abcdef"]);
        split(&mut a, 0, one);
        split(&mut b, 0, other);
        assert_eq!(
            exchange(&mut server, &mut a, &mut b),
            expected,
            "{one} {other}"
        );
    }
}

/// One splits a paragraph that the other one joins with the one before
#[test]
fn a_split_and_a_join() {
    for order in [false, true] {
        let (mut server, mut a, mut b) = with_paragraphs(&["ab", "cdef", "g"]);
        split(&mut a, 1, 2);
        join(&mut b, 1);
        let (first, second) = if order {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        assert_eq!(exchange(&mut server, first, second), ["abcd", "ef", "g"]);
    }
}

#[test]
fn undo_of_a_split_and_a_join() {
    let (mut server, mut a, mut b) = with_paragraphs(&["abcd", "ef"]);
    split(&mut a, 0, 2);
    exchange(&mut server, &mut a, &mut b);
    type_in(&mut b, 1, 2, "x");
    exchange(&mut server, &mut b, &mut a);
    assert_eq!(paragraphs(a.nodes()), ["ab", "cdx", "ef"]);
    // What somebody has typed there stays
    a.undo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["abcdx", "ef"]);
    a.redo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["ab", "cdx", "ef"]);

    join(&mut b, 2);
    exchange(&mut server, &mut b, &mut a);
    split(&mut a, 1, 1);
    type_in(&mut a, 2, 0, "y");
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["ab", "c", "ydxef"]);
    // The paragraph comes back behind the one with its text now
    b.undo();
    assert_eq!(
        exchange(&mut server, &mut b, &mut a),
        ["ab", "c", "ydx", "ef"]
    );
}

/// Nothing disappears because somebody removes a paragraph that has got the text of another one in the meantime
/// Somebody splits the last paragraph and joins the others into the first one, in one step. Then somebody else joins the new one
/// as well. Undo finds no text there, but the last paragraph still gets its own back, or the order would change.
#[test]
fn undo_of_several_joins_and_a_split() {
    let (mut server, mut a, mut b) = with_paragraphs(&["", "ab", "cd"]);
    let nodes = [0, 1, 2].map(|i| paragraph(&a, i));
    a.transact(|tx| {
        let new = tx.insert_node("paragraph", ROOT, 3)?;
        tx.move_text(nodes[2], "text", 2, 0, new, 0)?;
        tx.move_text(nodes[1], "text", 0, 2, nodes[0], 0)?;
        tx.remove_node(nodes[1])?;
        tx.move_text(nodes[2], "text", 0, 2, nodes[0], 2)?;
        tx.remove_node(nodes[2])
    })
    .unwrap();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["abcd", ""]);
    type_in(&mut b, 1, 0, "e");
    join(&mut b, 1);
    while b.drafts().len() > 0 {
        server.accept(&b).unwrap();
        server.update(&mut b);
    }
    server.update(&mut a);
    assert_eq!(paragraphs(a.nodes()), ["abcde"]);
    a.undo();
    assert_eq!(paragraphs(a.nodes()), ["", "ab", "cde"]);
}

#[test]
fn removing_a_paragraph() {
    let (mut server, mut a, mut b) = with_paragraphs(&["ab", "", "cd"]);
    join(&mut a, 2);
    let empty = paragraph(&b, 1);
    b.transact(|tx| tx.remove_node(empty)).unwrap();
    server.accept(&a).unwrap();
    assert!(server.accept(&b).is_err());
    server.update(&mut a);
    assert_eq!(paragraphs(a.nodes()), ["ab", "cd"]);
}

/// The names of nodes can be edited in the same way
#[test]
fn names() {
    let (mut server, mut a, mut b) = with_paragraphs(&[""]);
    let node = paragraph(&a, 0);
    server.change(|tx| tx.set_name(node, "Buy milk"));
    server.update(&mut a);
    server.update(&mut b);
    a.transact(|tx| tx.splice_name(node, 4, 0, "oat ")).unwrap();
    b.transact(|tx| tx.splice_name(node, 8, 0, " and bread"))
        .unwrap();
    server.accept(&a).unwrap();
    server.accept(&b).unwrap();
    server.update(&mut a);
    server.update(&mut b);
    let name = |client: &Replica| client.nodes().get(node).unwrap().name.clone();
    assert_eq!(name(&a).unwrap(), "Buy oat milk and bread");
    assert_eq!(name(&b), name(&a));
    // An empty name is the same as none
    let mut document = Document::default();
    document
        .transact(|tx| tx.splice_name(ROOT, 0, 0, "ab"))
        .unwrap();
    document
        .transact(|tx| tx.splice_name(ROOT, 0, 2, ""))
        .unwrap();
    assert_eq!(document.nodes.root().name, None);
    assert!(
        document
            .transact(|tx| tx.splice_name(ROOT, 1, 0, "a"))
            .is_err()
    );
}

/// A program starts again with an older copy, and a change from before that is about a paragraph that isn't there yet. What is
/// typed until the rest arrives was made without that change, and has to be moved past it.
#[test]
fn typing_in_an_older_copy() {
    // "ab" and "cd" were one paragraph in the older copy. With `is_rejected`, the change from before is given up while a part of
    // the rest is still missing. With `is_unclear`, the user wants to send it again, and it gets another id.
    let places = (0..=2).flat_map(|x| (2..=4).map(move |y| (x, y)));
    let cases = [(false, false), (false, true), (true, false)];
    for ((x, y), (is_rejected, is_unclear)) in places.flat_map(|p| cases.map(|c| (p, c))) {
        let (mut server, mut a, mut b) = with_paragraphs(&["abcd"]);
        let older = a.confirmed().clone();
        split(&mut b, 0, 2);
        server.accept(&b).unwrap();
        let split = server.0.num_operations();
        server.change(|tx| tx.set_name(ROOT, "later"));
        server.update(&mut a);
        type_in(&mut a, 1, x, "x");

        let mut unconfirmed = a.unconfirmed();
        (unconfirmed.sent, unconfirmed.unclear) = (1, usize::from(is_unclear));
        let mut a = Replica::resume(Uuid::from_u128(3), older, unconfirmed);
        assert_eq!(paragraphs(a.nodes()), ["abcd"]);
        type_in(&mut a, 0, y, "y");
        type_in(&mut a, 0, y + 1, "z");
        a.send_again();
        let mut first = String::from("ab");
        let mut second = String::from("cd");
        if is_rejected {
            server.update_to(&mut a, split);
            a.reject_first();
            a.update_view();
        } else {
            second.insert(x, 'x');
        }
        // What is typed where the paragraph was split stays in the first part
        match y {
            2 => first.push_str("yz"),
            _ => {
                let letter = ["c", "d"][y - 3];
                let at = second.find(letter).unwrap() + 1;
                // At the same place, the later one goes in front
                second.insert_str(at, "yz");
            }
        }
        let expected = [first, second];
        server.update(&mut a);
        assert_eq!(paragraphs(a.nodes()), expected, "{x} {y} {is_rejected}");
        server.accept(&a).unwrap();
        server.update(&mut a);
        assert_eq!(a.drafts().len(), 0);
        assert_eq!(paragraphs(a.nodes()), expected, "{x} {y} {is_rejected}");

        // Only what was typed since can be undone
        a.undo();
        let left = expected.map(|text| text.replace("yz", ""));
        assert_eq!(paragraphs(a.nodes()), left, "{x} {y} {is_rejected}");
    }
}

/// The change from before has removed letters, and so has the user in the older copy, without seeing that. If the first one is
/// rejected, the letters are there again, so the other one must not be accepted as if it had removed them.
#[test]
fn removing_the_same_in_an_older_copy() {
    for is_rejected in [false, true] {
        let (mut server, mut a, mut b) = with_paragraphs(&["abcd"]);
        let older = a.confirmed().clone();
        split(&mut b, 0, 2);
        server.accept(&b).unwrap();
        server.update(&mut a);
        let node = paragraph(&a, 1);
        let remove = |node: NodeId, start: usize, length: usize| {
            move |tx: &mut Transaction| {
                tx.splice_text(node, "text", start, length, "", Inherit::None)
            }
        };
        a.transact(remove(node, 0, 1)).unwrap();

        let unconfirmed = a.unconfirmed();
        let mut a = Replica::resume(Uuid::from_u128(3), older, unconfirmed);
        let node = paragraph(&a, 0);
        a.transact(remove(node, 2, 2)).unwrap();
        type_in(&mut a, 0, 0, "y");
        assert_eq!(paragraphs(a.nodes()), ["yab"]);
        server.update(&mut a);
        assert_eq!(paragraphs(a.nodes()), ["yab", ""]);

        let mut is_possible = vec![true, true];
        if is_rejected {
            a.reject_first();
            a.update_view();
            // What has nothing to do with it stays
            is_possible = vec![false, true];
            assert_eq!(paragraphs(a.nodes()), ["yab", "cd"]);
        } else {
            is_possible.insert(0, true);
        }
        let known: Vec<_> = a.drafts().map(|d| d.known.is_some()).collect();
        assert_eq!(known, is_possible);
    }
}

/// The change from before has replaced the whole text, so it is visible at once in the older copy. It knew what others did before,
/// so that must not move what is typed in the new text, but still what is typed in other paragraphs.
#[test]
fn typing_in_a_replaced_text_in_an_older_copy() {
    let replace = |a: &mut Replica, index: usize| {
        let node = paragraph(a, index);
        let text = Text::from("12345678");
        a.transact(|tx| tx.set_attribute(node, "text", text))
            .unwrap();
    };
    type Edit = fn(&mut Replica);
    // What others do before the first paragraph is replaced, what is typed in the second one, and the result
    let cases: [(Edit, usize, &[&str]); 7] = [
        (|b| type_in(b, 0, 0, "ooo"), 1, &["1234y5678", "ezfgh"]),
        (|b| type_in(b, 1, 0, "ooo"), 1, &["1234y5678", "oooezfgh"]),
        // The end of the first one goes to a new one
        (|b| split(b, 0, 2), 1, &["1234y5678", "cd", "ezfgh"]),
        // The second one is joined to the first one, so it was replaced as well
        (|b| join(b, 1), 1, &["1234y5678"]),
        // The same, but it has left the first one before that
        (
            |b| {
                join(b, 1);
                b.undo()
            },
            1,
            &["1234y5678", "ezfgh"],
        ),
        (
            |b| {
                join(b, 1);
                split(b, 0, 4)
            },
            1,
            &["1234y5678", "ezfgh"],
        ),
        (
            |b| {
                join(b, 1);
                split(b, 0, 6)
            },
            1,
            &["1234y5678", "gh"],
        ),
    ];
    for (edit, at, expected) in cases {
        let (mut server, mut a, mut b) = with_paragraphs(&["abcd", "efgh"]);
        let older = a.confirmed().clone();
        edit(&mut b);
        while b.drafts().len() > 0 {
            server.accept(&b).unwrap();
            server.update(&mut b);
        }
        server.update(&mut a);
        replace(&mut a, 0);

        let mut a = Replica::resume(Uuid::from_u128(3), older, a.unconfirmed());
        assert_eq!(paragraphs(a.nodes()), ["12345678", "efgh"]);
        type_in(&mut a, 1, at, "z");
        type_in(&mut a, 0, 4, "y");
        let attribute = a.nodes().attribute_names.get_index("text").unwrap();
        let text = TextId::attribute(paragraph(&a, 0), attribute);
        let cursor = Some(Selection::cursor(TextPosition { text, at: 5 }));
        a.set_selection(cursor);
        server.update(&mut a);
        assert_eq!(paragraphs(a.nodes()), expected);
        assert_eq!(a.selection(), cursor);
        // The ids that the old text had in the meantime are gone, also from what isn't possible any more
        let drafts = format!("{:?}", a.drafts().collect::<Vec<_>>());
        assert!(!drafts.contains("10737418"), "{drafts}");
    }

    // A change that is hidden comes before the one that has replaced the text
    let (mut server, mut a, mut b) = with_paragraphs(&["abcd"]);
    let older = a.confirmed().clone();
    type_in(&mut b, 0, 0, "ooo");
    server.accept(&b).unwrap();
    server.update(&mut a);
    type_in(&mut a, 0, 0, "xx");
    replace(&mut a, 0);
    let mut a = Replica::resume(Uuid::from_u128(3), older, a.unconfirmed());
    type_in(&mut a, 0, 4, "y");
    server.update(&mut a);
    assert_eq!(paragraphs(a.nodes()), ["1234y5678"]);
    server.accept(&a).unwrap();
    server.update(&mut a);
    assert_eq!(paragraphs(a.nodes()), ["1234y5678"]);
    a.undo();
    assert_eq!(paragraphs(a.nodes()), ["12345678"]);
}

/// The change from before is hidden, and has removed a paragraph that others had split. All of it is still there in the older
/// copy, so what is typed in the second part has to go there.
#[test]
fn typing_in_a_removed_paragraph_in_an_older_copy() {
    let (mut server, mut a, mut b) = with_paragraphs(&["abcd", "efgh"]);
    let older = a.confirmed().clone();
    split(&mut b, 1, 2);
    server.accept(&b).unwrap();
    server.update(&mut a);
    let (first, second) = (paragraph(&a, 0), paragraph(&a, 1));
    a.transact(|tx| {
        tx.splice_text(first, "text", 0, 0, "x", Inherit::None)?;
        tx.remove_node(second)
    })
    .unwrap();

    let mut a = Replica::resume(Uuid::from_u128(3), older, a.unconfirmed());
    assert_eq!(paragraphs(a.nodes()), ["abcd", "efgh"]);
    type_in(&mut a, 1, 3, "z");
    server.update(&mut a);
    assert_eq!(paragraphs(a.nodes()), ["xabcd", "gzh"]);
}

/// A program starts again with an older copy, and the user goes on typing in the same text. What was typed before that is hidden
/// until the rest arrives. It can be rejected after that, or the user doesn't want to send it again before.
#[test]
fn typing_in_the_same_text_in_an_older_copy() {
    let places = (0..=4).flat_map(|x| (0..=4).map(move |y| (x, y)));
    let cases = [(false, false), (true, false), (true, true)];
    for ((x, y), (is_rejected, is_unclear)) in places.flat_map(|p| cases.map(|c| (p, c))) {
        let (mut server, mut a, mut b) = with_paragraphs(&["abcd"]);
        let older = a.confirmed().clone();
        type_in(&mut b, 0, 2, "ooo");
        server.accept(&b).unwrap();
        server.update(&mut a);
        let moved = |at: usize| if at > 2 { at + 3 } else { at };
        type_in(&mut a, 0, moved(x), "x");

        let mut unconfirmed = a.unconfirmed();
        (unconfirmed.sent, unconfirmed.unclear) = (1, usize::from(is_unclear));
        let mut a = Replica::resume(Uuid::from_u128(3), older, unconfirmed);
        type_in(&mut a, 0, y, "y");
        type_in(&mut a, 0, y + 1, "z");
        assert!(a.drafts().all(|d| d.known.is_some()));
        // At the same place, the later one goes in front
        let mut expected = String::from("abcd");
        let mut insert = |at: usize, letters: &str| expected.insert_str(at, letters);
        insert(2, "ooo");
        if !is_rejected {
            insert(moved(x), "x");
        }
        let is_behind = !is_rejected && x < y;
        insert(moved(y) + usize::from(is_behind), "yz");

        let shown = paragraphs(a.nodes());
        a.discard_unclear();
        assert_eq!(paragraphs(a.nodes()), shown);
        server.update(&mut a);
        if is_rejected && !is_unclear {
            a.reject_first();
            a.update_view();
        }
        let case = format!("{x} {y} {is_rejected} {is_unclear}");
        assert_eq!(paragraphs(a.nodes()), [expected.as_str()], "{case}");
        server.accept(&a).unwrap();
        server.update(&mut a);
        assert_eq!(a.drafts().len(), 0);
        assert_eq!(paragraphs(a.nodes()), [expected.as_str()], "{case}");
        a.undo();
        assert_eq!(
            paragraphs(a.nodes()),
            [expected.replace("yz", "")],
            "{case}"
        );
    }
}

/// The change from before has joined two paragraphs, and the second one is still there in the older copy
#[test]
fn typing_in_a_joined_paragraph_in_an_older_copy() {
    let (mut server, mut a, mut b) = with_paragraphs(&["abcd", "efgh"]);
    let older = a.confirmed().clone();
    type_in(&mut b, 1, 0, "ooo");
    server.accept(&b).unwrap();
    server.update(&mut a);
    join(&mut a, 1);

    let mut a = Replica::resume(Uuid::from_u128(3), older, a.unconfirmed());
    assert_eq!(paragraphs(a.nodes()), ["abcd", "efgh"]);
    type_in(&mut a, 1, 1, "z");
    server.update(&mut a);
    assert_eq!(paragraphs(a.nodes()), ["abcdoooezfgh"]);
}

/// Nobody can move positions in arrays, so an edit of one that has a hidden change is not possible, unless it was replaced after that
#[test]
fn editing_an_array_in_an_older_copy() {
    let rows = |n: usize| Array::new(&[n], &vec![7u32; n]).unwrap();
    let cases = [(false, false), (false, true), (true, false), (true, true)];
    for (is_replaced, is_same) in cases {
        let mut server = Server::new("");
        server.change(|tx| tx.set_attribute(ROOT, "rows", rows(4)));
        let mut a = server.client(1);
        let older = a.confirmed().clone();
        server.change(|tx| match is_same {
            true => tx.splice_array(ROOT, "rows", 0, 0, 1, &rows(0)),
            false => tx.set_name(ROOT, "later"),
        });
        server.update(&mut a);
        a.transact(|tx| tx.splice_array(ROOT, "rows", 0, 0, 1, &rows(0)))
            .unwrap();
        if is_replaced {
            a.transact(|tx| tx.set_attribute(ROOT, "rows", rows(8)))
                .unwrap();
        }
        let mut a = Replica::resume(Uuid::from_u128(3), older, a.unconfirmed());
        a.transact(|tx| tx.update_array(ROOT, "rows", &[2], &rows(1)))
            .unwrap();
        server.update(&mut a);
        let last = a.drafts().last().unwrap();
        assert_eq!(last.known.is_some(), is_replaced);
    }
}

/// Others have moved the rows that an edit changes, which isn't in the view yet. So that edit can't be undone, but the one before
/// it can, and its letter isn't where it was.
#[test]
fn undo_before_an_edit_that_was_given_up() {
    let rows = |n: usize| Array::new(&[n], &vec![7u32; n]).unwrap();
    let mut server = Server::new("b");
    server.change(|tx| tx.set_attribute(ROOT, "rows", rows(4)));
    let mut a = server.client(1);
    a.transact(splice(0, 0, "a")).unwrap();
    server.accept(&a).unwrap();
    server.update(&mut a);

    let known = a.revision();
    server.change(|tx| tx.splice_array(ROOT, "rows", 0, 0, 1, &rows(0)));
    let mut bytes = vec![];
    let journal = &server.0.journal;
    journal
        .write_operations(known..journal.len(), &mut bytes)
        .unwrap();
    a.receive(&bytes).unwrap();
    a.transact(|tx| {
        splice(0, 1, "")(tx)?;
        tx.update_array(ROOT, "rows", &[0], &rows(1))
    })
    .unwrap();
    assert_eq!(show(&a), "b");
    a.undo();
    assert_eq!(show(&a), "b");
    a.update_view();
    assert_eq!(show(&a), "ab");
}

/// A change that was sent is given up here, because somebody has removed the node that it names. When they undo that before the
/// server has the change, it is accepted after all.
#[test]
fn a_change_that_is_accepted_after_it_was_given_up() {
    let start = || {
        let mut server = Server::new("bc");
        server.change(|tx| tx.add_node("", ROOT).map(|_| ()));
        let mut a = server.client(1);
        let node = a.nodes().root().children[0];
        a.transact(|tx| {
            splice(1, 0, "x")(tx)?;
            tx.set_name(node, "name")
        })
        .unwrap();
        (server, a, node)
    };
    // Returns what is shown before the server accepts what was sent
    let give_up_and_accept = |server: &mut Server, a: &mut Replica, sent: &Replica, node| {
        server.0.mark_synced();
        server.change(|tx| tx.remove_node(node));
        server.update(a);
        assert_eq!(a.drafts().next().unwrap().known, None);
        let shown = show(a);
        server.0.undo();
        server.accept(sent).unwrap();
        server.update(a);
        shown
    };
    let copy = |a: &Replica| {
        let session = Uuid::from_u128(2);
        Replica::resume(session, a.confirmed().clone(), a.unconfirmed())
    };

    // The server knows that the second letter was typed after the first one, because they were sent together
    let (mut server, mut a, node) = start();
    a.set_selection(Some(cursor(&a, 2)));
    a.transact(splice(2, 0, "y")).unwrap();
    a.set_selection(Some(cursor(&a, 3)));
    a.mark_sent(2);
    let sent = copy(&a);
    let shown = give_up_and_accept(&mut server, &mut a, &sent, node);
    assert_eq!((&*shown, &*show(&a)), ("byc", "bxyc"));
    assert_eq!(a.selection(), Some(cursor(&a, 3)));
    a.undo();
    assert_eq!(show(&a), "bxc");

    // Here it was typed in front of the first one
    let (mut server, mut a, node) = start();
    a.transact(splice(1, 0, "y")).unwrap();
    a.set_selection(Some(cursor(&a, 2)));
    a.mark_sent(2);
    let sent = copy(&a);
    let shown = give_up_and_accept(&mut server, &mut a, &sent, node);
    assert_eq!((&*shown, &*show(&a)), ("byc", "byxc"));
    assert_eq!(a.selection(), Some(cursor(&a, 2)));
    a.undo();
    assert_eq!(show(&a), "bxc");

    // The same if they are removed again
    let (mut server, mut a, node) = start();
    a.transact(splice(0, 2, "")).unwrap();
    a.mark_sent(2);
    let sent = copy(&a);
    a.transact(splice(1, 0, "y")).unwrap();
    a.set_selection(Some(cursor(&a, 2)));
    let shown = give_up_and_accept(&mut server, &mut a, &sent, node);
    assert_eq!((&*shown, &*show(&a)), ("cy", "cy"));
    assert_eq!(a.selection(), Some(cursor(&a, 2)));
    a.undo();
    assert_eq!(show(&a), "c");

    // What was not sent is made without it, so it doesn't remove its letter
    let (mut server, mut a, node) = start();
    a.mark_sent(1);
    let sent = copy(&a);
    a.transact(splice(0, 2, "")).unwrap();
    let shown = give_up_and_accept(&mut server, &mut a, &sent, node);
    assert_eq!((&*shown, &*show(&a)), ("c", "xc"));
    server.accept(&a).unwrap();
    server.update(&mut a);
    assert_eq!((&*show(&a), a.drafts().len()), ("xc", 0));
}

/// Undo of a removed node sets its text again, and that isn't a change by somebody else. So what was typed there before can
/// still be undone.
#[test]
fn undo_goes_on_after_a_node_came_back() {
    let mut doc = Document::default();
    let node = doc.transact(|tx| tx.add_node("note", ROOT)).unwrap();
    doc.mark_synced();
    doc.transact(|tx| {
        tx.set_attribute(node, "text", Text::new())?;
        tx.splice_text(node, "text", 0, 0, "abc", Inherit::None)
    })
    .unwrap();
    doc.transact(|tx| tx.remove_node(node)).unwrap();
    let has_text = |doc: &Document| {
        let node = doc.nodes.get(node).expect("the node is there");
        node.attributes.iter().next().is_some()
    };
    doc.undo();
    assert!(has_text(&doc));
    doc.undo();
    assert!(!has_text(&doc));
    assert!(!doc.can_undo());
    doc.redo();
    assert!(has_text(&doc));
    doc.redo();
    assert!(doc.nodes.get(node).is_none());
}

/// Two parts arrive before the view is updated: what somebody else has changed in a paragraph, and then that the server has the
/// new paragraph to which its text was moved here. That had no real id yet when the first part arrived.
fn receive_in_two_parts(server: &mut Server, client: &mut Replica, other: &Replica) {
    server.accept(other).unwrap();
    let revision = server.0.num_operations();
    server.accept(client).unwrap();
    server.send_to(client, revision);
    server.send_to(client, server.0.num_operations());
    client.update_view();
    assert_eq!(client.drafts().len(), 0);
    assert_eq!(paragraphs(client.nodes()), paragraphs(&server.0.nodes));
}

#[test]
fn undo_of_typing_in_a_new_paragraph() {
    let (mut server, mut a, mut b) = with_paragraphs(&["bd"]);
    type_in(&mut a, 0, 1, "c");
    exchange(&mut server, &mut a, &mut b);
    split(&mut a, 0, 0);
    let cursor = |a: &Replica, at: usize| {
        let attribute = a.nodes().attribute_names.get_index("text").unwrap();
        let text = TextId::attribute(paragraph(a, 1), attribute);
        Some(Selection::cursor(TextPosition { text, at }))
    };
    a.set_selection(cursor(&a, 2));
    type_in(&mut b, 0, 0, "a");
    receive_in_two_parts(&mut server, &mut a, &b);
    assert_eq!(paragraphs(a.nodes()), ["", "abcd"]);
    assert_eq!(a.selection(), cursor(&a, 3));
    a.undo();
    assert_eq!(paragraphs(a.nodes()), ["abcd"]);
    // Not the letter of the other one
    a.undo();
    assert_eq!(paragraphs(a.nodes()), ["abd"]);
}

#[test]
fn undo_of_a_split_of_a_new_paragraph() {
    let (mut server, mut a, mut b) = with_paragraphs(&["bcd"]);
    split(&mut a, 0, 0);
    split(&mut a, 1, 2);
    type_in(&mut b, 0, 0, "a");
    receive_in_two_parts(&mut server, &mut a, &b);
    assert_eq!(paragraphs(a.nodes()), ["", "abc", "d"]);
    // The letters keep their order
    a.undo();
    assert_eq!(paragraphs(a.nodes()), ["", "abcd"]);
}

/// Somebody has named a new paragraph, so it stays without text when the split is undone. Then the text that it had is split
/// again at another place. What is left of it in the first paragraph can't go past the rest with redo.
#[test]
fn redo_of_a_split_after_another_one() {
    let (mut server, mut a, mut b) = with_paragraphs(&["abcd"]);
    split(&mut a, 0, 2);
    exchange(&mut server, &mut a, &mut b);
    let second = paragraph(&b, 1);
    b.transact(|tx| tx.set_name(second, "name")).unwrap();
    exchange(&mut server, &mut b, &mut a);
    a.undo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["abcd"]);
    // Nothing is in between, so this is possible
    a.redo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["ab", "cd"]);
    a.undo();
    exchange(&mut server, &mut a, &mut b);

    split(&mut b, 0, 3);
    assert_eq!(exchange(&mut server, &mut b, &mut a), ["abc", "d"]);
    a.redo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["abc", "d", ""]);
    b.undo();
    assert_eq!(exchange(&mut server, &mut b, &mut a), ["abcd", ""]);
}

/// Text that was moved past others comes back to where it was
#[test]
fn undo_of_moving_text_past_other_paragraphs() {
    let (_, mut a, _) = with_paragraphs(&["ab", "cd", "ef"]);
    let (first, last) = (paragraph(&a, 0), paragraph(&a, 2));
    a.transact(|tx| tx.move_text(last, "text", 0, 2, first, 2))
        .unwrap();
    for _ in 0..2 {
        assert_eq!(paragraphs(a.nodes()), ["abef", "cd", ""]);
        a.undo();
        assert_eq!(paragraphs(a.nodes()), ["ab", "cd", "ef"]);
        a.redo();
    }
    a.transact(|tx| tx.move_text(first, "text", 0, 2, last, 0))
        .unwrap();
    a.undo();
    a.redo();
    assert_eq!(paragraphs(a.nodes()), ["ef", "cd", "ab"]);
}

/// Somebody has named a paragraph that came back with undo, so redo joins its text with the one before, but leaves it there,
/// empty. Somebody types in it. When the text comes back again, it is in front of that, as it was in between.
#[test]
fn undo_of_a_join_after_typing_in_the_empty_paragraph() {
    let (mut server, mut a, mut b) = with_paragraphs(&["ab", "cd"]);
    join(&mut a, 1);
    a.undo();
    exchange(&mut server, &mut a, &mut b);
    let second = paragraph(&b, 1);
    b.transact(|tx| tx.set_name(second, "name")).unwrap();
    exchange(&mut server, &mut b, &mut a);
    a.redo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["abcd", ""]);

    type_in(&mut b, 1, 0, "e");
    assert_eq!(exchange(&mut server, &mut b, &mut a), ["abcd", "e"]);
    a.undo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["ab", "cde"]);
    // What was typed there is still at the right place for the steps before and after
    a.redo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["abcd", "e"]);
    b.undo();
    assert_eq!(exchange(&mut server, &mut b, &mut a), ["abcd", ""]);
}

/// The same if somebody joins the next paragraph with the empty one
#[test]
fn undo_of_a_join_after_another_one_with_the_empty_paragraph() {
    let (mut server, mut a, mut b) = with_paragraphs(&["ab", "cd", "ef"]);
    let (first, second) = (paragraph(&a, 0), paragraph(&a, 1));
    a.transact(|tx| tx.move_text(second, "text", 0, 2, first, 2))
        .unwrap();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["abcd", "", "ef"]);
    join(&mut b, 2);
    assert_eq!(exchange(&mut server, &mut b, &mut a), ["abcd", "ef"]);
    a.undo();
    assert_eq!(exchange(&mut server, &mut a, &mut b), ["ab", "cdef"]);
}
