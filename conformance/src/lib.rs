//! The test files for implementations of binc and its protocols. See `conformance/README.md`.

pub mod conventions;
pub mod exchange;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors")
}

/// All files with an extension, sorted by path
pub fn files(extension: &str) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    for group in fs::read_dir(vectors())? {
        let group = group?.path();
        if group.is_dir() {
            for file in fs::read_dir(group)? {
                let file = file?.path();
                if file.extension().is_some_and(|e| e == extension) {
                    files.push(file);
                }
            }
        }
    }
    files.sort();
    Ok(files)
}

pub fn name(file: &Path) -> String {
    let group = file.parent().and_then(Path::file_name).unwrap_or_default();
    let stem = file.file_stem().unwrap_or_default();
    format!("{}/{}", group.to_string_lossy(), stem.to_string_lossy())
}

/// Bytes in hexadecimal, with spaces anywhere between them
pub fn parse_hex(text: &str) -> Result<Vec<u8>> {
    let digits: String = text.split_whitespace().collect();
    if !digits.is_ascii() || !digits.len().is_multiple_of(2) {
        return Err("not a whole number of bytes".into());
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&digits[i..i + 2], 16)?))
        .collect()
}
