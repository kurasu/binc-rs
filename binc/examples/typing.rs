//! How much memory and space a text takes, and how fast it is edited (SP19): as one value, and with a node for each word.
//!
//! cargo run --release -p binc --example typing
use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::error::Error;
use binc::journal::Journal;
use binc::node_id::NodeId;
use binc::replica::Replica;
use binc::text::{Formats, Inherit, Selection, Text, TextId, TextPosition};
use binc::transaction::Transaction;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use uuid::Uuid;

const ROOT: NodeId = NodeId::ROOT_NODE;
const SIZE: usize = 1_000_000;

/// Counts what is allocated
struct Counter;

static USED: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        USED.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counter = Counter;

fn used() -> f64 {
    USED.load(Ordering::Relaxed) as f64 / 1e6
}

/// Words of different lengths, with a paragraph after every 80
fn words() -> Vec<String> {
    let mut words = vec![];
    let (mut length, mut state) = (0, 1u64);
    while length < SIZE {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let count = 2 + (state >> 40) as usize % 8;
        let letter = |i: usize| (b'a' + ((state >> (i * 4)) % 26) as u8) as char;
        let mut word: String = (0..count).map(letter).collect();
        word.push(if words.len() % 80 == 79 { '\n' } else { ' ' });
        length += word.len();
        words.push(word);
    }
    words
}

fn print(name: &str, document: &Document, nodes_used: f64) {
    let mut file = vec![];
    document.write(&mut file).unwrap();
    let start = Instant::now();
    let read = Document::read(&mut &file[..]).unwrap();
    let time = start.elapsed();
    assert_eq!(read.num_operations(), document.num_operations());
    println!(
        "{name:44} {:9} operations {:7.1} MB file {nodes_used:7.1} MB memory of the nodes, read in {:.0} ms",
        document.num_operations(),
        file.len() as f64 / 1e6,
        time.as_secs_f64() * 1e3
    );
}

fn main() -> Result<(), Error> {
    let words = words();
    let string: String = words.concat();
    println!("{} words, {:.1} MB", words.len(), string.len() as f64 / 1e6);

    // Every tenth word is bold in all of them
    let mut document = Document::default();
    document.transact(|tx| {
        let bold = tx.attribute_id("strong")?;
        let mut text = Text::new();
        for (i, word) in words.iter().enumerate() {
            let mut formats = Formats::default();
            if i % 10 == 0 {
                formats.set(bold, Some(AttributeValue::Bool(true)));
            }
            text.push(word, formats);
        }
        tx.set_attribute(ROOT, "text", text)
    })?;
    let before = used();
    let copy = Document::read(&mut &file(&document)[..])?;
    let Document { nodes, journal, .. } = copy;
    drop(journal);
    let size = used() - before;
    drop(nodes);
    print("One text", &document, size);

    let mut paragraphs = Document::default();
    paragraphs.transact(|tx| {
        let bold = tx.attribute_id("strong")?;
        let mut text = Text::new();
        for (i, word) in words.iter().enumerate() {
            let mut formats = Formats::default();
            if i % 10 == 0 {
                formats.set(bold, Some(AttributeValue::Bool(true)));
            }
            text.push(word.trim_end_matches('\n'), formats);
            if word.ends_with('\n') || i + 1 == words.len() {
                let node = tx.add_node("paragraph", ROOT)?;
                tx.set_attribute(node, "text", std::mem::take(&mut text))?;
            }
        }
        Ok(())
    })?;
    let before = used();
    let Document { nodes, journal, .. } = Document::read(&mut &file(&paragraphs)[..])?;
    drop(journal);
    let size = used() - before;
    drop(nodes);
    let count = paragraphs.node_count() - 1;
    print(
        &format!("A node for each of {count} paragraphs"),
        &paragraphs,
        size,
    );

    let mut runs = Document::default();
    runs.transact(|tx| {
        for (i, word) in words.iter().enumerate() {
            let node = tx.add_node("run", ROOT)?;
            tx.set_name(node, word.as_str())?;
            if i % 10 == 0 {
                tx.set_attribute(node, "strong", true)?;
            }
        }
        Ok(())
    })?;
    let before = used();
    let Document { nodes, journal, .. } = Document::read(&mut &file(&runs)[..])?;
    drop(journal);
    let size = used() - before;
    drop(nodes);
    print("A node for each word", &runs, size);
    drop(runs);

    // Typing the whole text, in a document on a server
    let mut typed = Document::default();
    typed.transact(|tx| tx.set_attribute(ROOT, "text", Text::new()))?;
    typed.mark_synced();
    let start = Instant::now();
    for (i, letter) in string.char_indices() {
        typed.transact(|tx| {
            tx.splice_text(
                ROOT,
                "text",
                i,
                0,
                letter.encode_utf8(&mut [0; 4]),
                Inherit::Before,
            )
        })?;
        typed.mark_synced();
    }
    let time = start.elapsed().as_secs_f64();
    let before = used();
    let nodes = Document::read(&mut &file(&typed)[..])?.nodes;
    let size = used() - before;
    drop(nodes);
    print("Typed, one operation for each key", &typed, size);
    println!("  {:.1} µs for each key", time * 1e6 / string.len() as f64);
    drop(typed);

    // Keys in the middle of the large text, in what a client shows
    let mut client = Replica::new(Uuid::from_u128(1));
    let mut bytes = vec![];
    let journal: &Journal = &document.journal;
    journal.write_operations(0..journal.len(), &mut bytes)?;
    client.receive(&bytes)?;
    client.update_view();
    let attribute = client.nodes().attribute_names.get_index("text").unwrap();
    let text = TextId::attribute(ROOT, attribute);
    let cursor = |at: usize| Selection::cursor(TextPosition { text, at });
    client.set_selection(Some(cursor(SIZE / 2)));
    let type_letter = |tx: &mut Transaction| {
        let head = tx.selection().unwrap().head.at;
        tx.splice_text(ROOT, "text", head, 0, "x", Inherit::Before)
    };
    // Keys at the same place that were not sent become one operation, so go somewhere else each time
    let start = Instant::now();
    for i in 0..1000 {
        let head = i * 7919 % SIZE;
        client.set_selection(Some(cursor(head)));
        client.transact(type_letter)?;
    }
    println!(
        "  {:.1} µs for a key anywhere, with up to 1000 that wait",
        start.elapsed().as_secs_f64() * 1e3
    );
    assert_eq!(client.drafts().count(), 1000);
    let start = Instant::now();
    client.update_view();
    println!(
        "  {:.2} ms to put {} waiting changes on top again",
        start.elapsed().as_secs_f64() * 1e3,
        client.drafts().count()
    );
    let nodes = client.nodes().clone();
    let start = Instant::now();
    client.transact(type_letter)?;
    println!(
        "  {:.1} µs for a key while somebody has a view",
        start.elapsed().as_secs_f64() * 1e6
    );
    drop(nodes);

    // The same with paragraphs that are nodes
    let mut client = Replica::new(Uuid::from_u128(2));
    let mut bytes = vec![];
    let journal = &paragraphs.journal;
    journal.write_operations(0..journal.len(), &mut bytes)?;
    client.receive(&bytes)?;
    client.update_view();
    let nodes = client.nodes().root().children.clone();
    let start = Instant::now();
    for i in 0..1000 {
        let node = nodes[i * 7919 % nodes.len()];
        client.transact(|tx| tx.splice_text(node, "text", 0, 0, "x", Inherit::After))?;
    }
    println!(
        "  {:.1} µs for a key in a paragraph, with up to 1000 that wait",
        start.elapsed().as_secs_f64() * 1e3
    );
    let start = Instant::now();
    for i in 0..500 {
        let index = i * 2 * 7919 % nodes.len();
        client.transact(|tx| {
            let new = tx.insert_node("paragraph", ROOT, index + 1)?;
            tx.move_text(nodes[index], "text", 2, 1, new, 0)
        })?;
    }
    println!(
        "  {:.1} µs to split a paragraph",
        start.elapsed().as_secs_f64() * 2e3
    );
    let start = Instant::now();
    client.update_view();
    println!(
        "  {:.2} ms to put {} waiting changes on top again",
        start.elapsed().as_secs_f64() * 1e3,
        client.drafts().count()
    );
    Ok(())
}

fn file(document: &Document) -> Vec<u8> {
    let mut file = vec![];
    document.write(&mut file).unwrap();
    file
}
