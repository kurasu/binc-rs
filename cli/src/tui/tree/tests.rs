use super::*;
use binc::attributes::attribute_type;
use binc_repo::Repo;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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
    tree.set_in_details(!tree.in_details);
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
    tree.go(isize::MAX);
    for (width, height) in [(100, 12), (30, 5), (3, 3), (1, 1), (200, 60)] {
        let mut terminal = terminal(width, height);
        draw(&mut tree, &mut terminal);
        tree.set_in_details(!tree.in_details);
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
    let (mut tree, events) = show(&doc);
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

    // A long history
    for i in 0..20_000 {
        let node = NodeId::new(1 + i * 5);
        doc.transact(|tx| tx.set_name(node, &format!("Again {i}")))
            .unwrap();
    }
    tree.update();
    tree.expand_all();
    let (mut times, mut frames) = (vec![], vec![]);
    let start = Instant::now();
    press(&mut tree, KeyCode::Char('H'));
    for i in 0..60 {
        let start = Instant::now();
        while tree.history.as_ref().unwrap().is_waiting() {
            match events.recv_timeout(Duration::from_secs(20)).unwrap() {
                Event::Past(id, found) => {
                    let start = Instant::now();
                    tree.set_past(id, found);
                    draw(&mut tree, &mut terminal);
                    frames.push(start.elapsed());
                }
                _ => tree.update(),
            }
        }
        times.push(start.elapsed());
        press(&mut tree, KeyCode::Char(if i < 30 { 'h' } else { '<' }));
    }
    println!("all steps in the history: {:?}", start.elapsed());
    measure("another state", &mut times);
    let worst = worst.max(measure("a frame with it", &mut frames));
    assert!(worst < Duration::from_millis(16), "{worst:?}");
}

/// What somebody does with the keyboard
fn press(tree: &mut Tree, code: KeyCode) -> Wish {
    press_with(tree, code, KeyModifiers::NONE)
}

fn press_with(tree: &mut Tree, code: KeyCode, modifiers: KeyModifiers) -> Wish {
    let wish = tree.key(KeyEvent::new(code, modifiers));
    tree.update();
    wish
}

fn type_text(tree: &mut Tree, text: &str) {
    for c in text.chars() {
        press(tree, KeyCode::Char(c));
    }
    press(tree, KeyCode::Enter);
}

/// The names of the nodes, with those in them in brackets
fn names(doc: &DocHandle) -> String {
    fn add(view: &View, id: NodeId, text: &mut String) {
        for child in &view.get(id).unwrap().children {
            text.push_str(view.get(*child).unwrap().get_name().unwrap_or("-"));
            if view.get(*child).unwrap().children.is_empty() {
                text.push(' ');
            } else {
                text.push('(');
                add(view, *child, text);
                text.push(')');
            }
        }
    }
    let mut text = String::new();
    add(&doc.view(), ROOT, &mut text);
    text
}

#[test]
fn editing_nodes() {
    let (doc, soups, tomato) = soups();
    let (mut tree, _events) = show(&doc);
    let mut terminal = terminal(100, 20);
    tree.go_to(tomato);
    draw(&mut tree, &mut terminal);
    press(&mut tree, KeyCode::Char('a'));
    assert!(draw(&mut tree, &mut terminal).contains("New recipe after Tomato"));
    type_text(&mut tree, "Pumpkin");
    assert_eq!(names(&doc), "Soups(Tomato Pumpkin )- ");
    let pumpkin = tree.selected_id().unwrap();
    assert!(draw(&mut tree, &mut terminal).contains("Pumpkin  recipe"));
    // What was done here doesn't glow
    assert!(tree.glowing.is_empty());

    press(&mut tree, KeyCode::Char('A'));
    type_text(&mut tree, "");
    assert_eq!(names(&doc), "Soups(Tomato Pumpkin(- ))- ");
    press(&mut tree, KeyCode::Char('e'));
    type_text(&mut tree, "Seeds");
    press(&mut tree, KeyCode::Char('t'));
    type_text(&mut tree, "part");
    press(&mut tree, KeyCode::Char('#'));
    type_text(&mut tree, "hot");
    let text = draw(&mut tree, &mut terminal);
    assert!(
        text.contains("Seeds  part") && text.contains("hot"),
        "{text}"
    );
    press(&mut tree, KeyCode::Char('#'));
    type_text(&mut tree, "hot");
    assert!(!draw(&mut tree, &mut terminal).contains("hot"));

    // One step out, up and in again
    press_with(&mut tree, KeyCode::Left, KeyModifiers::SHIFT);
    assert_eq!(names(&doc), "Soups(Tomato Pumpkin Seeds )- ");
    press_with(&mut tree, KeyCode::Up, KeyModifiers::SHIFT);
    press_with(&mut tree, KeyCode::Right, KeyModifiers::SHIFT);
    assert_eq!(names(&doc), "Soups(Tomato(Seeds )Pumpkin )- ");
    press_with(&mut tree, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(names(&doc), "Soups(Tomato(Seeds )Pumpkin )- ");
    // All steps were one move
    press(&mut tree, KeyCode::Char('u'));
    assert_eq!(names(&doc), "Soups(Tomato Pumpkin(Seeds ))- ");
    press(&mut tree, KeyCode::Char('U'));

    // Somewhere else, with the arrows
    tree.go_to(pumpkin);
    press(&mut tree, KeyCode::Char('m'));
    assert!(draw(&mut tree, &mut terminal).contains("◂ moving"));
    tree.go(isize::MIN);
    press(&mut tree, KeyCode::Enter);
    assert_eq!(names(&doc), "Soups(Tomato(Seeds ))- Pumpkin ");
    press(&mut tree, KeyCode::Char('m'));
    tree.go_to(soups);
    press(&mut tree, KeyCode::Enter);
    assert_eq!(names(&doc), "Soups(Tomato(Seeds ))Pumpkin - ");
    assert_eq!(tree.selected_id(), Some(pumpkin));

    // Not into itself, and it can still go elsewhere then
    tree.go_to(soups);
    press(&mut tree, KeyCode::Char('m'));
    tree.go_to(tomato);
    press(&mut tree, KeyCode::Char('i'));
    assert!(tree.message().unwrap().1 && tree.moving == Some(soups));
    while tree.step_back() {}
    assert!(tree.moving.is_none());

    tree.go_to(soups);
    press(&mut tree, KeyCode::Char('x'));
    assert_eq!(names(&doc), "Pumpkin - ");
    let message = tree.message().unwrap().0;
    assert_eq!(message, "Removed Soups and 2 nodes in it. u brings it back");
    press(&mut tree, KeyCode::Char('u'));
    assert_eq!(names(&doc), "Soups(Tomato(Seeds ))Pumpkin - ");
    tree.go(isize::MIN);
    for key in ['x', 'm'] {
        press(&mut tree, KeyCode::Char(key));
    }
    assert!(tree.moving.is_none() && names(&doc).starts_with("Soups"));
}

/// The type and the value of an attribute
fn value(doc: &DocHandle, id: NodeId, name: &str) -> Option<String> {
    let view = doc.view();
    let key = view.nodes().attribute_names.get_index(name)?;
    let value = view.get(id)?.get_attribute(key)?;
    Some(format!("{} {value}", attribute_type(value)))
}

#[test]
fn editing_values() {
    let (doc, _, tomato) = soups();
    let (mut tree, events) = show(&doc);
    let mut terminal = terminal(100, 24);
    tree.go_to(tomato);
    press(&mut tree, KeyCode::Tab);
    assert_eq!(tree.field, Some(Field::Type));
    press(&mut tree, KeyCode::Char('a'));
    type_text(&mut tree, "minutes:u8=40");
    assert_eq!(value(&doc, tomato, "minutes"), Some("U8 40".into()));
    assert_eq!(tree.field, Some(Field::Attribute("minutes".into())));
    // What doesn't fit stays there to be corrected
    press(&mut tree, KeyCode::Enter);
    type_text(&mut tree, "0");
    let text = draw(&mut tree, &mut terminal);
    assert!(
        text.contains("“400” is not a whole number from 0 to 255"),
        "{text}"
    );
    press(&mut tree, KeyCode::Backspace);
    // Somebody else was faster
    doc.transact(|tx| tx.set_attribute(tomato, "minutes", 50u8))
        .unwrap();
    press(&mut tree, KeyCode::Backspace);
    type_text(&mut tree, "5");
    let text = draw(&mut tree, &mut terminal);
    assert!(text.contains("Somebody has changed this to “50”"), "{text}");
    press(&mut tree, KeyCode::Enter);
    assert_eq!(value(&doc, tomato, "minutes"), Some("U8 45".into()));

    // A time is shown and typed as text, and stays one
    press(&mut tree, KeyCode::Char('a'));
    type_text(&mut tree, "due:time=2027-03-20");
    press(&mut tree, KeyCode::Enter);
    type_text(&mut tree, "0");
    let text = draw(&mut tree, &mut terminal);
    assert!(text.contains("“2027-03-200” is not a time"), "{text}");
    assert!(text.contains("PT1H30M or P2D"), "{text}");
    press(&mut tree, KeyCode::Backspace);
    type_text(&mut tree, " 18:00[Europe/Berlin]");
    let expected = "Time 2027-03-20T18:00:00[Europe/Berlin]";
    assert_eq!(value(&doc, tomato, "due"), Some(expected.into()));

    // The type of the others is used
    tree.set_in_details(false);
    tree.go(1);
    let other = tree.selected_id().unwrap();
    press(&mut tree, KeyCode::Tab);
    press(&mut tree, KeyCode::Char('a'));
    type_text(&mut tree, "minutes=5");
    assert_eq!(value(&doc, other, "minutes"), Some("U8 5".into()));
    press(&mut tree, KeyCode::Char('x'));
    assert_eq!(value(&doc, other, "minutes"), None);

    tree.set_in_details(false);
    tree.go_to(tomato);
    press(&mut tree, KeyCode::Tab);
    tree.field = Some(Field::Attribute("vegan".into()));
    press(&mut tree, KeyCode::Enter);
    assert_eq!(value(&doc, tomato, "vegan"), Some("Bool false".into()));
    tree.field = Some(Field::Attribute("text".into()));
    press(&mut tree, KeyCode::Enter);
    // The end of a line in the clipboard is not the key for it, and other keys do nothing either
    tree.paste("\nq\n");
    let save = KeyModifiers::CONTROL;
    assert_eq!(
        press_with(&mut tree, KeyCode::Char('e'), save),
        Wish::Program("First\nsecond\x1b[31m\nq\n".into())
    );
    tree.set_text(Ok("other".into()));
    press_with(&mut tree, KeyCode::Char('s'), save);
    assert_eq!(value(&doc, tomato, "text"), Some("String other".into()));

    // Files are read by another thread
    press(&mut tree, KeyCode::Char('a'));
    type_text(&mut tree, "photo:image=/no such file");
    let next = || events.recv_timeout(Duration::from_secs(10)).unwrap();
    while !matches!(next(), Event::Failed(text) if text.starts_with("/no such file")) {}
    let file = std::env::temp_dir().join(format!("binc-value-{}", std::process::id()));
    std::fs::write(&file, "contents").unwrap();
    press(&mut tree, KeyCode::Char('a'));
    type_text(&mut tree, &format!("data:binary={}", file.display()));
    let end = Instant::now() + Duration::from_secs(10);
    while value(&doc, tomato, "data").is_none() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::remove_file(file).unwrap();

    // The node is gone, but not what somebody was typing
    tree.set_in_details(false);
    press(&mut tree, KeyCode::Char('e'));
    doc.transact(|tx| tx.remove_node(tomato)).unwrap();
    type_text(&mut tree, " soup");
    let text = draw(&mut tree, &mut terminal);
    assert!(
        text.contains("Tomato soup") && text.contains("doesn't exist"),
        "{text}"
    );
}

#[test]
fn writing_comments() {
    let (doc, _, tomato) = soups();
    let (mut tree, _events) = show(&doc);
    let mut terminal = terminal(110, 26);
    let send = |tree: &mut Tree, text: &str| {
        tree.paste(text);
        press_with(tree, KeyCode::Char('s'), KeyModifiers::CONTROL);
    };
    tree.go_to(tomato);
    press(&mut tree, KeyCode::Char('c'));
    send(&mut tree, "More salt");
    let bob = doc.transact(|tx| {
        let first = tx.nodes().discussions(tomato)[0].1.id;
        tx.add_comment(tomato, Some(first), 5, "bob", "No")
    });
    let bob = bob.unwrap();
    tree.update();
    let text = draw(&mut tree, &mut terminal);
    assert!(text.contains("More salt") && text.contains("bob"), "{text}");

    press(&mut tree, KeyCode::Tab);
    tree.go(isize::MAX);
    assert_eq!(tree.field, Some(Field::Comment(bob)));
    // Not those of others
    press(&mut tree, KeyCode::Char('e'));
    press(&mut tree, KeyCode::Char('x'));
    assert!(tree.editor.is_none());
    assert_eq!(doc.view().nodes().comment(bob).unwrap().text, "No");
    press(&mut tree, KeyCode::Enter);
    send(&mut tree, "Yes!");
    let own = tree.field.clone();
    let Some(Field::Comment(id)) = own else {
        panic!("{own:?}")
    };
    assert_eq!(doc.view().nodes().comment(id).unwrap().parent, Some(bob));
    press(&mut tree, KeyCode::Char('e'));
    send(&mut tree, " Please");
    let comment = doc.view().nodes().comment(id).unwrap().clone();
    assert_eq!(
        (comment.text.as_str(), comment.author.as_str()),
        ("Yes! Please", "me")
    );
    tree.go(isize::MIN);
    while !matches!(tree.field, Some(Field::Comment(_))) {
        tree.go(1);
    }
    press(&mut tree, KeyCode::Char('v'));
    let is_resolved = |doc: &DocHandle| doc.view().nodes().discussions(tomato)[0].1.is_resolved;
    assert!(is_resolved(&doc));
    press(&mut tree, KeyCode::Char('v'));
    assert!(!is_resolved(&doc));
    tree.field = Some(Field::Comment(id));
    press(&mut tree, KeyCode::Char('x'));
    assert!(!draw(&mut tree, &mut terminal).contains("Please"));
    // A click selects what is there
    let position = Position::new(tree.details_area.x + 1, tree.details_area.y + 1);
    tree.click(position);
    assert_eq!(tree.field, Some(Field::Type));
}

/// Handle events until the state that was asked for is here
fn wait_for_past(tree: &mut Tree, events: &Receiver<Event>) {
    while tree.history.as_ref().unwrap().is_waiting() {
        match events.recv_timeout(Duration::from_secs(20)).unwrap() {
            Event::Past(id, found) => tree.set_past(id, found),
            _ => tree.update(),
        }
    }
}

#[test]
fn history() {
    let (doc, soups, tomato) = soups();
    let snapshot = |message: &str| binc::operation::TransactionInfo {
        message: message.to_string(),
        author: "bob".to_string(),
        time: 1_766_400_000_000,
        id: None,
    };
    doc.add_snapshot(snapshot("Draft")).unwrap();
    doc.transact(|tx| tx.set_attribute(tomato, "minutes", 40u8))
        .unwrap();
    doc.transact(|tx| tx.remove_node(tomato)).unwrap();
    doc.add_snapshot(snapshot("Final")).unwrap();
    let new = doc.transact(|tx| tx.add_node("group", ROOT)).unwrap();

    let (mut tree, events) = show(&doc);
    let mut terminal = terminal(100, 24);
    tree.go_to(soups);
    assert!(!draw(&mut tree, &mut terminal).contains("Tomato"));
    let step = |tree: &mut Tree, code| {
        press(tree, code);
        wait_for_past(tree, &events);
    };
    step(&mut tree, KeyCode::Char('H'));
    let text = draw(&mut tree, &mut terminal);
    let expected = format!("• #{new}  group  +");
    for part in [
        expected.as_str(),
        "History 6 / 6",
        "Draft",
        "Final",
        "● now",
        "what this change did",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert_eq!(tree.selected_id(), Some(new));

    // The one before is a snapshot, which has everything since the other one
    step(&mut tree, KeyCode::Left);
    let text = draw(&mut tree, &mut terminal);
    for part in [
        "2025-12-22 10:40 UTC",
        "Snapshot “Final”",
        "- “Tomato”",
        "History 5 / 6",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains(&expected));
    step(&mut tree, KeyCode::Left);
    let text = draw(&mut tree, &mut terminal);
    assert!(
        text.contains("Removed “Tomato”") && text.contains("After change 4"),
        "{text}"
    );
    // Where it was
    assert_eq!(tree.selected_id(), Some(soups));
    step(&mut tree, KeyCode::Left);
    assert_eq!(tree.selected_id(), Some(tomato));
    let text = draw(&mut tree, &mut terminal);
    for part in [
        "• Tomato  recipe  ~",
        "minutes: nothing ➡ 40",
        "minutes  40",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    // Everything since then
    step(&mut tree, KeyCode::Char('d'));
    let text = draw(&mut tree, &mut terminal);
    for part in ["• Tomato  recipe  -", "- “Tomato”", "since then"] {
        assert!(text.contains(part), "{part}: {text}");
    }

    // Nothing can be changed
    let before = doc.log(100).len();
    for key in "aAetx#cmusU".chars() {
        press(&mut tree, KeyCode::Char(key));
        assert!(tree.editor.is_none() && tree.moving.is_none(), "{key}");
    }
    press_with(&mut tree, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(doc.log(100).len(), before);
    assert!(tree.message().unwrap().0.contains("Esc goes back to now"));

    // Others go on, and it stays as it is
    doc.transact(|tx| tx.set_name(new, "Bread")).unwrap();
    tree.update();
    let text = draw(&mut tree, &mut terminal);
    assert!(
        text.contains("there are newer changes") && !text.contains("Bread"),
        "{text}"
    );

    step(&mut tree, KeyCode::Char('['));
    assert_eq!(tree.history.as_ref().unwrap().position, 2);
    step(&mut tree, KeyCode::Char('g'));
    assert!(draw(&mut tree, &mut terminal).contains("The document was empty"));
    // A click on the line
    let line = tree.history.as_ref().unwrap().line;
    tree.click(Position::new(line.right() - 1, line.y));
    wait_for_past(&mut tree, &events);
    assert_eq!(tree.history.as_ref().unwrap().position, 6);

    assert!(tree.step_back());
    assert!(!tree.is_in_history() && !tree.step_back());
    assert_eq!(tree.selected_id(), Some(soups));
    let text = draw(&mut tree, &mut terminal);
    assert!(
        text.contains("Bread") && !text.contains("History"),
        "{text}"
    );
    assert!(tree.glowing.is_empty());

    // Small windows
    press(&mut tree, KeyCode::Char('H'));
    wait_for_past(&mut tree, &events);
    for (width, height) in [(40, 16), (20, 8), (10, 4), (3, 3), (1, 1)] {
        draw(&mut tree, &mut self::terminal(width, height));
    }
}
