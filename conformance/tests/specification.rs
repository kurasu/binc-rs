//! The examples in the specification are right: together they are one file, and it has the result that is in the text.

use binc::document::Document;
use binc::dump::{dump_info, dump_tree};
use binc_conformance::parse_hex;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn text() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/specification-v1.1.md");
    fs::read_to_string(path).unwrap()
}

/// The text of a chapter, without the ones after it
fn chapter(text: &str, number: usize) -> &str {
    let start = text.find(&format!("\n## {number}. ")).unwrap();
    let end = text[start + 1..].find("\n## ");
    &text[start..end.map_or(text.len(), |end| start + 1 + end)]
}

fn code_blocks(text: &str) -> impl Iterator<Item = &str> {
    text.split("```text\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
}

#[test]
fn examples_are_one_file() {
    let text = text();
    let mut file = b"binc\0\0\0\x01".to_vec();
    let mut operations = 0;
    for number in 5..=10 {
        for line in code_blocks(chapter(&text, number)).flat_map(str::lines) {
            // The picture of the pieces has no bytes
            if let Some((bytes, _)) = line.split_once("  # ") {
                file.extend(parse_hex(bytes).unwrap());
                operations += 1;
            }
        }
    }

    let loaded = Document::load(&mut &file[..]).unwrap();
    assert!(loaded.problem.is_none(), "{:?}", loaded.problem);
    let result = chapter(&text, 15);
    assert_eq!(
        dump_tree(&loaded.document.nodes),
        code_blocks(result).next().unwrap()
    );
    let info = dump_info(&loaded);
    let hash = info.lines().find_map(|l| l.strip_prefix("hash ")).unwrap();
    assert!(result.contains(hash), "{info}");
    let size = format!("{} bytes and {operations} operations", file.len());
    assert!(result.contains(&size), "{size}");
}

/// Every operation has its place in the list, and the headings have the same ids
#[test]
fn list_of_operations() {
    let text = text();
    let mut listed = BTreeSet::new();
    for row in chapter(&text, 14).lines().filter(|l| l.starts_with("| ")) {
        let cells: Vec<_> = row.split('|').map(str::trim).collect();
        for i in [1, 5] {
            listed.extend(cells.get(i).and_then(|c| c.parse::<usize>().ok()));
        }
    }
    let expected = (1..=10)
        .chain([20, 24, 25, 33])
        .chain(66..=68)
        .chain(70..=76)
        .chain(78..=86)
        .chain(160..=166);
    assert_eq!(listed, expected.collect());
    for heading in text.lines().filter(|l| l.starts_with("### ")) {
        for part in heading.split('(').skip(1) {
            let id = part.split(')').next().unwrap().parse().unwrap();
            assert!(listed.contains(&id), "{heading}");
        }
    }
}

/// Links inside of the text lead somewhere
#[test]
fn links() {
    let text = text();
    let mut anchors = BTreeSet::new();
    for heading in text.lines().filter(|l| l.starts_with('#')) {
        let name = heading.trim_start_matches('#').trim().to_lowercase();
        let anchor: String = name
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .map(|c| if c == ' ' { '-' } else { c })
            .collect();
        let count = (1..).find(|n| !anchors.contains(&format!("{anchor}-{n}")));
        if !anchors.insert(anchor.clone()) {
            anchors.insert(format!("{anchor}-{}", count.unwrap()));
        }
    }
    for link in text.split("](#").skip(1) {
        let link = link.split(')').next().unwrap();
        assert!(anchors.contains(link), "#{link}");
    }
}
