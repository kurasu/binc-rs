//! What is in a directory of this computer, in the same form as a list from a server

use crate::message::{Details, Entry, FileInfo, Kind};
use binc::summary::{LastChange, Summaries};
use std::collections::BTreeMap;
use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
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
    let mut found = Found::default();
    found.look(directory, "", details, follow_links)?;
    Ok(found.finish(details, known))
}

/// The same with everything in the directories there, and below them. The names are paths, with `/`. Links are left out,
/// because they could lead in a circle.
pub fn list_below(directory: &Path, details: Details, known: &Summaries) -> io::Result<Vec<Entry>> {
    let mut found = Found::default();
    found.look(directory, "", details, false)?;
    let mut next = 0;
    while next < found.entries.len() {
        let entry = &found.entries[next];
        next += 1;
        if entry.is_directory {
            let name = entry.name.clone();
            let result = found.look(&directory.join(&name), &format!("{name}/"), details, false);
            match result {
                // It can be gone by now, and nobody may look into some
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::NotFound
                            | ErrorKind::NotADirectory
                            | ErrorKind::PermissionDenied
                    ) => {}
                result => result?,
            }
        }
    }
    Ok(found.finish(details, known))
}

/// What is in a directory, for a storage that only has the paths of files: the names, and whether they are directories. With
/// `below`, this is everything below it, as in `list_below`. Hidden files are left out.
pub fn names_in<'a>(
    paths: impl Iterator<Item = &'a str>,
    directory: &str,
    below: bool,
) -> BTreeMap<String, bool> {
    let mut names = BTreeMap::new();
    for path in paths {
        let rest = match directory {
            "" => Some(path),
            directory => path
                .strip_prefix(directory)
                .and_then(|rest| rest.strip_prefix('/')),
        };
        let Some(rest) = rest else {
            continue;
        };
        // A directory is also there if everything in it is hidden
        let hidden = match rest.starts_with('.') {
            true => Some(0),
            false => rest.find("/.").map(|slash| slash + 1),
        };
        let directories = rest.match_indices('/').map(|(end, _)| (&rest[..end], true));
        let directories = directories.take_while(|(d, _)| hidden.is_none_or(|h| d.len() < h));
        let file = hidden.is_none().then_some((rest, false));
        let all = directories.chain(file);
        let all = all.filter(|(name, _)| below || !name.contains('/'));
        names.extend(all.map(|(name, is_directory)| (name.to_string(), is_directory)));
    }
    names
}

/// One file or directory, which has the metadata already. The name is empty.
pub fn describe(path: PathBuf, metadata: Metadata, details: Details, known: &Summaries) -> Entry {
    let mut found = Found::default();
    found.add(
        String::new(),
        path,
        metadata.is_dir(),
        Some(metadata),
        details,
    );
    let mut entries = found.finish(details, known);
    entries.pop().expect("it was added")
}

#[derive(Default)]
struct Found {
    entries: Vec<Entry>,
    /// Those that have to be read, each with the index of its entry
    indexes: Vec<usize>,
    files: Vec<(PathBuf, Metadata)>,
}

impl Found {
    fn look(
        &mut self,
        directory: &Path,
        prefix: &str,
        details: Details,
        follow_links: bool,
    ) -> io::Result<()> {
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
            if details != Details::NONE && !file_type.is_dir() {
                // It can be gone by now
                metadata = metadata.or_else(|| found.metadata().ok());
            }
            let name = format!("{prefix}{name}");
            self.add(name, found.path(), file_type.is_dir(), metadata, details);
        }
        Ok(())
    }

    fn add(
        &mut self,
        name: String,
        path: PathBuf,
        is_directory: bool,
        metadata: Option<Metadata>,
        details: Details,
    ) {
        let mut entry = Entry {
            name,
            is_directory,
            ..Entry::default()
        };
        if details != Details::NONE {
            entry.file = Some(FileInfo::default());
            entry.kind = Some(Kind::Unknown);
            entry.last_change = Some(LastChange::default());
            if let Some(metadata) = metadata.filter(|_| !is_directory) {
                entry.file = Some(FileInfo {
                    size: metadata.len(),
                    time: metadata.modified().map_or(0, milliseconds),
                });
                self.indexes.push(self.entries.len());
                self.files.push((path, metadata));
            }
        }
        self.entries.push(entry);
    }

    fn finish(mut self, details: Details, known: &Summaries) -> Vec<Entry> {
        if details.contains(Details::KIND) || details.contains(Details::LAST_CHANGE) {
            for (index, summary) in self.indexes.into_iter().zip(known.get(&self.files)) {
                let entry = &mut self.entries[index];
                entry.kind = Some(match summary {
                    Ok(Some(summary)) => {
                        entry.last_change = Some(summary.last_change);
                        Kind::Document {
                            id: summary.id,
                            document_type: summary.document_type,
                        }
                    }
                    Ok(None) => Kind::Other,
                    Err(_) => Kind::Unknown,
                });
            }
        }
        self.entries
    }
}

/// Since 1970
fn milliseconds(time: SystemTime) -> u64 {
    let time = time.duration_since(SystemTime::UNIX_EPOCH);
    time.map_or(0, |t| t.as_millis() as u64)
}
