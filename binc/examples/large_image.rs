//! Measures how fast a large canvas is, as an image editor would use it:
//!
//! ```bash
//! cargo run --release -p binc --example large_image
//! ```

use binc::array::{Array, ElementType};
use binc::attributes::AttributeValue;
use binc::document::Document;
use binc::error::Error;
use binc::node_id::NodeId;
use std::time::{Duration, Instant};

const HEIGHT: usize = 2160;
const WIDTH: usize = 3840;
const BRUSH: usize = 64;
const STROKES: usize = 100;
/// Rectangles in each stroke
const DABS: usize = 20;
const ROOT: NodeId = NodeId::ROOT_NODE;

fn time<R>(what: &str, times: usize, run: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let result = run();
    let each: Duration = start.elapsed() / times as u32;
    println!("{what:<46} {each:>12.3?}");
    result
}

/// A soft, round brush
fn brush() -> Array {
    let mut pixels = vec![];
    for y in 0..BRUSH {
        for x in 0..BRUSH {
            let distance = |a: usize| a as f32 - BRUSH as f32 / 2.0;
            let radius = distance(x).hypot(distance(y)) / (BRUSH as f32 / 2.0);
            let alpha = ((1.0 - radius).max(0.0) * 255.0) as u8;
            pixels.extend([200, 40, 90, alpha]);
        }
    }
    Array::new(&[BRUSH, BRUSH, 4], &pixels).unwrap()
}

fn canvas(document: &Document) -> &Array {
    match document.nodes.root().get_attribute(0) {
        Some(AttributeValue::Array(array)) => array,
        other => panic!("{other:?}"),
    }
}

fn main() -> Result<(), Error> {
    let mut document = Document::default();
    let zeros = Array::zeros(ElementType::U8, &[HEIGHT, WIDTH, 4])?;
    time("a new canvas", 1, || {
        document.transact(|tx| tx.set_attribute(ROOT, "pixels", zeros))
    })?;
    let brush = brush();
    let position = |i: usize| [(i * 37) % (HEIGHT - BRUSH), (i * 91) % (WIDTH - BRUSH), 0];
    time("a dab of the brush", STROKES * DABS, || {
        for stroke in 0..STROKES {
            document.transact(|tx| {
                (0..DABS).try_for_each(|dab| {
                    let start = position(stroke * DABS + dab);
                    tx.update_array(ROOT, "pixels", &start, &brush)
                })
            })?;
        }
        Ok::<_, Error>(())
    })?;

    let painted = canvas(&document).clone();
    let mut file = vec![];
    time("save", 1, || document.write(&mut file))?;
    let kilobytes = file.len() / 1024;
    println!("{:<46} {kilobytes:>9} KB", "size of the file");
    let read = time("open", 1, || Document::read(&mut file.as_slice()))?;
    assert!(*canvas(&read) == painted);

    time("undo a stroke, in a file", 1, || document.undo());
    document.redo();
    document.mark_synced();
    time("a stroke in a shared document", 1, || {
        document.transact(|tx| {
            (0..DABS)
                .try_for_each(|dab| tx.update_array(ROOT, "pixels", &position(dab * 7), &brush))
        })
    })?;
    time("undo it", 1, || document.undo());
    assert!(*canvas(&document) == painted);

    let snapshot = document.nodes.clone();
    time("a dab while the old view is still used", 1, || {
        document.transact(|tx| tx.update_array(ROOT, "pixels", &position(5), &brush))
    })?;
    drop(snapshot);

    let border = Array::zeros(ElementType::U8, &[100, WIDTH, 4])?;
    time("insert 100 rows at the top", 1, || {
        document.transact(|tx| tx.splice_array(ROOT, "pixels", 0, 0, 0, &border))
    })?;
    let border = Array::zeros(ElementType::U8, &[HEIGHT + 100, 100, 4])?;
    time("insert 100 columns at the left", 1, || {
        document.transact(|tx| tx.splice_array(ROOT, "pixels", 1, 0, 0, &border))
    })?;
    let all = canvas(&document).clone();
    time("set the whole canvas", 1, || {
        document.transact(|tx| tx.set_attribute(ROOT, "pixels", all))
    })?;
    time("all pixels as bytes", 1, || canvas(&document).to_bytes());
    Ok(())
}
