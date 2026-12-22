#![no_main]
//! Any file can be opened, and what could be read must survive being written and read again.

use binc::document::Document;
use binc::error::Problem;
use binc::journal::Journal;
use binc::repair::repair;
use libfuzzer_sys::fuzz_target;

fn save(document: &Document) -> Vec<u8> {
    let mut bytes = vec![];
    document.write(&mut bytes).unwrap();
    bytes
}

fuzz_target!(|data: &[u8]| {
    // Add the file header here, so that the fuzzer doesn't have to discover it
    let mut file = vec![];
    Journal::new().write(&mut file).unwrap();
    file.extend_from_slice(data);

    let loaded = Document::load(&mut file.as_slice()).unwrap();
    for operation in loaded.document.journal.operations() {
        let _ = operation.to_string();
    }

    // Exactly the start of the original file
    let bytes = save(&loaded.document);
    assert!(file.starts_with(&bytes));
    if !matches!(loaded.problem, Some(Problem::Checkpoint { .. })) {
        assert!(Document::read(&mut bytes.as_slice()).is_ok());
    }

    // The history can be removed anywhere. This compares the documents itself.
    let journal = &loaded.document.journal;
    if let Ok(Some(new)) = loaded.document.compact(journal.previous_boundary(journal.len() / 2)) {
        let new = Document::read(&mut save(&new).as_slice()).unwrap();
        assert_eq!(new.nodes.root().children, loaded.document.nodes.root().children);
    }

    if let Ok(repaired) = repair(&mut file.as_slice()) {
        let bytes = save(&repaired.document);
        assert!(Document::read(&mut bytes.as_slice()).is_ok());
    }
});
