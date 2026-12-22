use super::*;
use binc_repo::Repo;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::sync::mpsc::channel;

fn show(doc: &DocHandle) -> (Tree, Receiver<Event>) {
    let (sender, events) = channel();
    (Tree::new(doc.clone(), "a.binc", "me", sender), events)
}

fn terminal(width: u16, height: u16) -> Terminal<TestBackend> {
    Terminal::new(TestBackend::new(width, height)).unwrap()
}

/// What is on the screen
fn draw(tree: &mut Tree, terminal: &mut Terminal<TestBackend>) -> String {
    let picker = Picker::halfblocks();
    terminal
        .draw(|frame| tree.draw(frame, frame.area(), &picker))
        .unwrap();
    terminal.backend().to_string()
}

fn soups() -> (DocHandle, NodeId, NodeId) {
    let doc = Repo::new().create();
    let nodes = doc.transact(|tx| {
        let soups = tx.add_node("group", ROOT)?;
        tx.set_name(soups, "Soups")?;
        let tomato = tx.add_node("recipe", soups)?;
        tx.set_name(tomato, "Tomato")?;
        tx.set_string(tomato, "text", "First\nsecond\x1b[31m")?;
        tx.set_bool(tomato, "vegan", true)?;
        tx.add_node("recipe", ROOT)?;
        Ok((soups, tomato))
    });
    let (soups, tomato) = nodes.unwrap();
    (doc, soups, tomato)
}

#[test]
fn moving_and_details() {
    let (doc, soups, tomato) = soups();
    let (mut tree, _events) = show(&doc);
    let mut terminal = terminal(100, 12);
    let text = draw(&mut tree, &mut terminal);
    for part in ["▾ a.binc", "  ▾ Soups  group", "• Tomato  recipe", "• #3"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    tree.right();
    tree.right();
    assert_eq!(tree.selected_id(), Some(tomato));
    let text = draw(&mut tree, &mut terminal);
    for part in ["✔ true", "  First ", "  second\\u{1b}[31m "] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(tree.left());
    assert_eq!(tree.selected_id(), Some(soups));
    // Closes it, goes to the root, closes that, and then there is nothing left
    assert!(tree.left());
    assert!(draw(&mut tree, &mut terminal).contains("▸ Soups  group  1"));
    assert!(tree.left());
    assert_eq!(tree.selected_id(), Some(ROOT));
    assert!(!tree.left());
    tree.go(isize::MAX);
    assert_eq!(tree.selected, 2);
    tree.go(isize::MIN);
    assert_eq!(tree.selected, 0);

    // A narrow window has the details below, and a small one shows one of them
    tree.go(2);
    let text = draw(&mut tree, &mut self::terminal(40, 30));
    assert!(
        text.contains("Soups") && text.contains("type  recipe"),
        "{text}"
    );
    let mut narrow = self::terminal(40, 12);
    assert!(draw(&mut tree, &mut narrow).contains("Soups"));
    tree.toggle_details();
    assert!(!draw(&mut tree, &mut narrow).contains("Soups"));
}

#[test]
fn changes_by_others() {
    let (doc, soups, tomato) = soups();
    let (mut tree, _events) = show(&doc);
    let mut terminal = terminal(100, 12);
    draw(&mut tree, &mut terminal);
    tree.go(2);
    let edit = |tree: &mut Tree, f: &dyn Fn(&mut binc::transaction::Transaction)| {
        doc.transact(|tx| {
            f(tx);
            Ok(())
        })
        .unwrap();
        tree.update();
        let mut glowing: Vec<_> = tree.glowing.drain().map(|(id, _)| id.index()).collect();
        glowing.sort();
        glowing
    };
    // The selection stays at the node, also if the row is another one
    let glowing = edit(&mut tree, &|tx| {
        let node = tx.add_node("group", ROOT).unwrap();
        tx.move_node(node, ROOT, 0).unwrap();
    });
    assert_eq!((glowing, tree.selected_id()), (vec![4], Some(tomato)));
    draw(&mut tree, &mut terminal);
    let glowing = edit(&mut tree, &|tx| tx.set_name(tomato, "Tomatoes").unwrap());
    assert_eq!(glowing, [2]);
    draw(&mut tree, &mut terminal);
    // Rows that only appear because another one is gone don't glow
    edit(&mut tree, &|tx| tx.remove_node(soups).unwrap());
    assert!(tree.glowing.is_empty());
    assert_eq!(tree.rows.len(), 3);
    assert_eq!(tree.selected_id(), Some(NodeId::new(3)));
    draw(&mut tree, &mut terminal);
}

#[test]
fn pictures() {
    use ::image::{ImageFormat, Rgba, RgbaImage};
    use binc::attributes::Image;
    let mut bytes = std::io::Cursor::new(vec![]);
    let red = RgbaImage::from_pixel(64, 48, Rgba([255, 0, 0, 255]));
    red.write_to(&mut bytes, ImageFormat::Png).unwrap();
    let good = Image::new(bytes.into_inner()).unwrap();
    let damaged = Image::new(&good.data[..40]).unwrap();
    for (image, expected) in [(good, "64 by 48 pixels"), (damaged, "can't be shown")] {
        let doc = Repo::new().create();
        doc.transact(|tx| tx.set_attribute(ROOT, "photo", image.clone()))
            .unwrap();
        let (mut tree, events) = show(&doc);
        let mut terminal = terminal(100, 20);
        assert!(!draw(&mut tree, &mut terminal).contains(expected));
        let Ok(Event::Picture(picture)) = events.recv() else {
            panic!("there should be a picture");
        };
        tree.set_picture(picture);
        let text = draw(&mut tree, &mut terminal);
        assert!(text.contains(expected), "{text}");
        let cells = terminal.backend().buffer().content();
        let is_red = |c: &&ratatui::buffer::Cell| c.bg == Color::Rgb(255, 0, 0);
        assert_eq!(
            cells.iter().filter(is_red).count() > 0,
            expected.starts_with("64")
        );
        // It isn't decoded again
        draw(&mut tree, &mut terminal);
        assert!(events.try_recv().is_err());
        // Comments are not hidden by it
        for i in 0..5 {
            doc.transact(|tx| tx.add_comment(ROOT, None, 0, "bob", &format!("Remark {i}")))
                .unwrap();
        }
        tree.update();
        let text = draw(&mut tree, &mut terminal);
        assert!(text.contains("Remark 0") && !text.contains("Remark 4"));
        assert!(text.contains("more lines"), "{text}");
        tree.scroll_details(100);
        let text = draw(&mut tree, &mut terminal);
        assert!(text.contains("Remark 4") && !text.contains("more lines"));
    }
}

#[test]
fn arrays() {
    use binc::array::Array;
    let doc = Repo::new().create();
    let numbers = Array::new(&[2, 10], &[-5i16; 20]).unwrap();
    let blue = Array::new(&[2, 2, 3], &[0u8, 0, 255].repeat(4)).unwrap();
    doc.transact(|tx| tx.set_attribute(ROOT, "numbers", numbers))
        .unwrap();
    let (mut tree, events) = show(&doc);
    let mut terminal = terminal(140, 20);
    let text = draw(&mut tree, &mut terminal);
    assert!(text.contains(&("-5  ".repeat(8) + "…")), "{text}");
    // It looks like a picture
    doc.transact(|tx| tx.set_attribute(ROOT, "pixels", blue))
        .unwrap();
    draw(&mut tree, &mut terminal);
    let Ok(Event::Picture(picture)) = events
        .iter()
        .find(|e| matches!(e, Event::Picture(_)))
        .ok_or(())
    else {
        panic!("there should be a picture");
    };
    tree.set_picture(picture);
    let text = draw(&mut tree, &mut terminal);
    assert!(text.contains("2 by 2 pixels"), "{text}");
}

#[test]
fn unusual_documents() {
    // Deeper than the stack, with a name that is much longer than a row
    let doc = Repo::new().create();
    doc.transact(|tx| {
        let mut parent = ROOT;
        for _ in 0..20_000 {
            parent = tx.add_node("", parent)?;
        }
        tx.set_name(parent, &"long ".repeat(1_000_000))
    })
    .unwrap();
    let (mut tree, _events) = show(&doc);
    tree.expand_all();
    tree.go_to_end();
    for (width, height) in [(100, 12), (30, 5), (3, 3), (1, 1), (200, 60)] {
        let mut terminal = terminal(width, height);
        draw(&mut tree, &mut terminal);
        tree.toggle_details();
        draw(&mut tree, &mut terminal);
    }
    tree.collapse_all();
    assert_eq!((tree.rows.len(), tree.selected), (2, 1));
}

#[test]
fn wrapping() {
    assert_eq!(wrap("one two three", 8), ["one two ", "three"]);
    assert_eq!(wrap("one two three", 7), ["one two", "three"]);
    assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
    assert_eq!(wrap("日本語", 4), ["日本", "語"]);
    assert_eq!(wrap("", 4), [""]);
    assert_eq!(wrap("ab", 0), ["a", "b"]);
}

/// The trial of docs/cli.md: cargo test --release -p binc-cli frame_times -- --nocapture --ignored
#[test]
#[ignore = "measures times"]
fn frame_times() {
    let doc = Repo::new().create();
    doc.transact(|tx| {
        for i in 0..1000 {
            let group = tx.add_node("group", ROOT)?;
            tx.set_name(group, &format!("Group {i}"))?;
            for j in 0..100 {
                let node = tx.add_node("item", group)?;
                tx.set_name(node, &format!("Item {j} of group {i}"))?;
                tx.set_bool(node, "done", j % 2 == 0)?;
            }
        }
        Ok(())
    })
    .unwrap();
    let measure = |name: &str, times: &mut Vec<Duration>| {
        times.sort();
        let (middle, worst) = (times[times.len() / 2], times[times.len() - 1]);
        println!("{name}: middle {middle:?}, worst {worst:?}");
        worst
    };
    let start = Instant::now();
    let (mut tree, _events) = show(&doc);
    println!("open: {:?}", start.elapsed());
    let start = Instant::now();
    tree.expand_all();
    println!("open all {} nodes: {:?}", tree.rows.len(), start.elapsed());
    let mut terminal = terminal(200, 60);
    let mut times = vec![];
    for _ in 0..1000 {
        let start = Instant::now();
        tree.go(97);
        draw(&mut tree, &mut terminal);
        times.push(start.elapsed());
    }
    let worst = measure("scroll", &mut times);
    let mut times = vec![];
    for i in 0..100 {
        let node = tree.selected_id().unwrap();
        doc.transact(|tx| tx.set_name(node, &format!("Changed {i}")))
            .unwrap();
        let start = Instant::now();
        tree.update();
        draw(&mut tree, &mut terminal);
        times.push(start.elapsed());
    }
    let worst = worst.max(measure("change by others", &mut times));
    let mut times = vec![];
    for collapse in [false, true] {
        if collapse {
            tree.collapse_all();
        }
        tree.start_search();
        // The first letters are in all nodes, and the last ones in few
        for text in ["i", "it", "item", "item 7", "item 7 group 99", "nothing"] {
            let start = Instant::now();
            tree.search(Query::new(text));
            draw(&mut tree, &mut terminal);
            times.push(start.elapsed());
            println!("  {text}: {:?}", times[times.len() - 1]);
        }
        tree.end_search(false);
    }
    measure("search while typing", &mut times);
    assert!(worst < Duration::from_millis(16), "{worst:?}");
}
