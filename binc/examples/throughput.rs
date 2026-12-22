//! Measures how fast each step of reading and writing is, for several kinds of large documents:
//!
//! ```bash
//! cargo run --release -p binc --example throughput
//! ```
//!
//! With names of documents as arguments, it only measures those. The results are in `docs/throughput.md`.

use binc::array::{Array, ElementType};
use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::error::Error;
use binc::journal::Journal;
use binc::node_id::NodeId;
use binc::readwrite::ReadExt;
use std::time::{Duration, Instant};

const ROOT: NodeId = NodeId::ROOT_NODE;
/// Each step is repeated, and the fastest time counts
const REPEAT: usize = 5;

/// The same "random" numbers every time
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }
}

/// A list of tasks as an application makes it: 100,000 nodes, each with a name and two attributes
fn tree() -> Result<Document, Error> {
    let mut document = Document::default();
    for list in 0..1000 {
        document.transact(|tx| {
            let parent = tx.add_node("list", ROOT)?;
            for task in 0..100 {
                let node = tx.add_node("task", parent)?;
                tx.set_name(node, "Buy milk and bread")?;
                tx.set_string(node, "note", "On the way home, if there is time")?;
                tx.set_bool(node, "done", (list + task) % 3 == 0)?;
            }
            Ok(())
        })?;
    }
    Ok(document)
}

/// A long history: 400,000 changes to the numbers of only 1,000 nodes, each with its own transaction
fn history() -> Result<Document, Error> {
    let mut document = Document::default();
    let nodes = document.transact(|tx| {
        let nodes = (0..1000).map(|_| tx.add_node("sensor", ROOT));
        nodes.collect::<Result<Vec<_>, _>>()
    })?;
    let mut random = Random(1);
    for change in 0..400_000u32 {
        let node = nodes[random.below(nodes.len())];
        document.transact(|tx| {
            tx.set_attribute(node, "value", change)?;
            tx.set_attribute(node, "time", u64::from(change) * 1000)
        })?;
    }
    Ok(document)
}

/// A picture with 8192 × 4096 pixels in RGB, 101 MB, with smooth areas and noise
fn picture() -> Result<Document, Error> {
    let (height, width) = (4096usize, 8192usize);
    let mut random = Random(1);
    let mut pixels = Vec::with_capacity(height * width * 3);
    for y in 0..height {
        for x in 0..width {
            let noise = random.next();
            for channel in 0..3 {
                let smooth = (x / 7 + y / 5 * (channel + 1)) as u64;
                pixels.push((smooth + (noise >> (channel * 8) & 7)) as u8);
            }
        }
    }
    let array = Array::from_bytes(ElementType::U8, &[height, width, 3], &pixels)?;
    let mut document = Document::default();
    document.transact(|tx| tx.set_attribute(ROOT, "pixels", array))?;
    Ok(document)
}

/// Painting on a canvas with 3840 × 2160 pixels: 20,000 updates of 64 × 64 pixels in RGBA
fn painting() -> Result<Document, Error> {
    const BRUSH: usize = 64;
    let mut random = Random(1);
    let canvas = Array::zeros(ElementType::U8, &[2160, 3840, 4])?;
    let mut document = Document::default();
    document.transact(|tx| tx.set_attribute(ROOT, "pixels", canvas))?;
    for _ in 0..1000 {
        document.transact(|tx| {
            for _ in 0..20 {
                let mut brush = vec![];
                for i in 0..BRUSH * BRUSH {
                    let noise = (random.next() & 3) as u8;
                    brush.extend([(i / BRUSH) as u8 + noise, (i % BRUSH) as u8, 90, 255]);
                }
                let brush = Array::new(&[BRUSH, BRUSH, 4], &brush)?;
                let at = [random.below(2160 - BRUSH), random.below(3840 - BRUSH), 0];
                tx.update_array(ROOT, "pixels", &at, &brush)?;
            }
            Ok(())
        })?;
    }
    Ok(document)
}

/// 100 files with 1 MB each, that can't be compressed
fn files() -> Result<Document, Error> {
    let mut random = Random(1);
    let mut document = Document::default();
    for _ in 0..100 {
        let bytes: Vec<u8> = (0..125_000)
            .flat_map(|_| random.next().to_ne_bytes())
            .collect();
        document.transact(|tx| {
            let node = tx.add_node("file", ROOT)?;
            tx.set_attribute(node, "content", AttributeValue::from(bytes))
        })?;
    }
    Ok(document)
}

/// The same document with checkpoints, as a server writes them
fn with_checkpoints(document: &Document) -> Result<Document, Error> {
    let journal = &document.journal;
    let mut result = Document::default();
    let mut bytes = vec![];
    for transaction in journal.transactions() {
        journal.write_operations(transaction, &mut bytes)?;
        if bytes.len() >= Journal::CHECKPOINT_DISTANCE {
            result.append_operations(&bytes)?;
            result.add_checkpoint();
            bytes.clear();
        }
    }
    result.append_operations(&bytes)?;
    Ok(result)
}

fn fastest<R>(mut run: impl FnMut() -> R) -> Duration {
    let time = |_| {
        let start = Instant::now();
        let result = run();
        let time = start.elapsed();
        drop(result);
        time
    };
    (0..REPEAT).map(time).min().unwrap()
}

/// Find out where each operation starts, which is all that has to be done in order
fn scan(file: &[u8]) -> usize {
    let mut r = &file[Journal::HEADER_LENGTH..];
    let mut count = 0;
    while !r.is_empty() {
        r.read_varint_flipped().unwrap();
        let length = r.read_length().unwrap();
        r = &r[length..];
        count += 1;
    }
    count
}

fn measure(name: &str, original: Document) {
    let document = with_checkpoints(&original).unwrap();
    let mut file = vec![];
    document.write(&mut file).unwrap();
    let count = scan(&file);
    let megabytes = file.len() as f64 / 1e6;
    println!("\n{name}: {megabytes:.1} MB, {count} operations");
    let print = |step: &str, time: Duration| {
        let seconds = time.as_secs_f64();
        let each = seconds * 1e9 / count as f64;
        let speed = megabytes / seconds;
        println!(
            "  {step:<28} {:>9.2} ms {speed:>9.0} MB/s {each:>12.0} ns each",
            seconds * 1e3
        );
    };
    print("find the operations", fastest(|| scan(&file)));
    print(
        "read the operations",
        fastest(|| Journal::load(&mut &file[..]).unwrap()),
    );
    let journal = Journal::load(&mut &file[..]).unwrap().0;
    let copies = std::cell::RefCell::new(vec![journal; REPEAT]);
    let build = || Document::new(copies.borrow_mut().pop().unwrap()).unwrap();
    print("check them and build nodes", fastest(build));
    print("hash", fastest(|| document.hash()));
    print("hash without checkpoints", fastest(|| original.hash()));
    print(
        "write",
        fastest(|| {
            let mut out = Vec::with_capacity(file.len());
            document.write(&mut out).unwrap();
            out
        }),
    );
    print(
        "read and hash the document",
        fastest(|| {
            let document = Document::read(&mut &file[..]).unwrap();
            (document.hash(), document)
        }),
    );
    print("copy the nodes", fastest(|| document.nodes.clone()));
}

fn main() -> Result<(), Error> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    println!("{cores} cores");
    let wanted: Vec<_> = std::env::args().skip(1).collect();
    type Make = fn() -> Result<Document, Error>;
    let documents: [(&str, Make); 5] = [
        ("tree", tree),
        ("history", history),
        ("picture", picture),
        ("painting", painting),
        ("files", files),
    ];
    for (name, make) in documents {
        if wanted.is_empty() || wanted.iter().any(|w| w == name) {
            let start = Instant::now();
            let document = make()?;
            let time = start.elapsed();
            measure(name, document);
            println!("  {:<28} {:>9.2} ms", "make it", time.as_secs_f64() * 1e3);
        }
    }
    Ok(())
}
