#![no_main]
//! Whatever can be read from a journal must survive being written and read again.
//! Operations are not applied, since applying an invalid operation still panics.

use binc::journal::Journal;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Add the file header here, so that the fuzzer doesn't have to discover it
    let mut file = vec![];
    Journal::new().write(&mut file).unwrap();
    file.extend_from_slice(data);

    let journal = Journal::read(&mut file.as_slice()).unwrap();
    for operation in &journal.operations {
        let _ = operation.to_string();
    }

    let mut written = vec![];
    journal.write(&mut written).unwrap();
    let copy = Journal::read(&mut written.as_slice()).unwrap();
    assert_eq!(
        format!("{:?}", copy.operations),
        format!("{:?}", journal.operations)
    );
});
