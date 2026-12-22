//! What is in a directory of this computer, in the same form as a list from a server

use crate::message::{Details, Entry, FileInfo, Kind};
use binc::summary::Summaries;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Hidden files are left out, and so is everything that is neither a file nor a directory. If links are not
/// followed, they are left out as well. The order is not defined.
pub fn list(
    directory: &Path,
    details: Details,
    follow_links: bool,
    known: &Summaries,
) -> io::Result<Vec<Entry>> {
    let mut entries = vec![];
    let mut files: Vec<(PathBuf, Metadata)> = vec![];
    // For each file, which entry it is
    let mut indexes = vec![];
    for found in fs::read_dir(directory)? {
        let found = found?;
        // Names that are not Unicode can't be opened by a client
        let Ok(name) = found.file_name().into_string() else {
            continue;
        };
        let Ok(mut file_type) = found.file_type() else {
            continue;
        };
        let mut metadata = None;
        if file_type.is_symlink() && follow_links {
            // One that leads nowhere
            let Ok(target) = fs::metadata(found.path()) else {
                continue;
            };
            file_type = target.file_type();
            metadata = Some(target);
        }
        if name.starts_with('.') || !(file_type.is_file() || file_type.is_dir()) {
            continue;
        }
        let mut entry = Entry {
            name,
            is_directory: file_type.is_dir(),
            ..Entry::default()
        };
        if details != Details::NONE {
            entry.file = Some(FileInfo::default());
            entry.kind = Some(Kind::Unknown);
            // It can be gone by now
            let metadata = metadata.or_else(|| found.metadata().ok());
            if let Some(metadata) = metadata.filter(|_| !entry.is_directory) {
                entry.file = Some(FileInfo {
                    size: metadata.len(),
                    time: metadata.modified().map_or(0, milliseconds),
                });
                indexes.push(entries.len());
                files.push((found.path(), metadata));
            }
        }
        entries.push(entry);
    }
    if details.contains(Details::KIND) {
        for (index, summary) in indexes.into_iter().zip(known.get(&files)) {
            entries[index].kind = Some(match summary {
                Ok(Some(summary)) => Kind::Document {
                    id: summary.id,
                    document_type: summary.document_type,
                },
                Ok(None) => Kind::Other,
                Err(_) => Kind::Unknown,
            });
        }
    }
    Ok(entries)
}

/// Since 1970
fn milliseconds(time: SystemTime) -> u64 {
    let time = time.duration_since(SystemTime::UNIX_EPOCH);
    time.map_or(0, |t| t.as_millis() as u64)
}
