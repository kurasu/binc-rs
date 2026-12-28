//! What is in the trash of a server (SP18)

use crate::handle::{Repo, parse_url};
use crate::{Details, Entry, Error};
use binc_protocol::moves::{Deleted, TRASH};
use binc_protocol::url::DocumentUrl;

/// Something that was deleted on a server, and can be put back
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// When it was deleted, in milliseconds since 1970
    pub time: Option<u64>,
    /// Where it is now. `DocumentUrl::without_trash` is where it was.
    pub url: DocumentUrl,
    pub entry: Entry,
}

fn trashed(server: &DocumentUrl, path: &str, entry: Entry) -> Trashed {
    Trashed {
        time: Deleted::read(path).and_then(|deleted| deleted.time),
        url: DocumentUrl {
            path: path.to_string(),
            ..server.clone()
        },
        entry,
    }
}

impl Repo {
    /// Everything in the trash of a server, with the newest first. The path of the address has no meaning. What was
    /// deleted together, as a directory, is one of them.
    pub fn trash(&self, server: &str) -> Result<Vec<Trashed>, Error> {
        let server = parse_url(server)?;
        let lists = self.lists(&server)?;
        // Each directory in the trash has the path of one thing. All of them are asked for at the same time, one level
        // after the other.
        let mut directories = vec![TRASH.to_string()];
        let mut found = vec![];
        while !directories.is_empty() {
            let ask = |path: &String| lists.ask(path, Details::ALL);
            let answers: Vec<_> = directories.iter().map(ask).collect();
            let mut next = vec![];
            for (directory, answer) in std::mem::take(&mut directories).iter().zip(answers) {
                let entries = match answer.get() {
                    Ok(entries) => entries,
                    // Somebody has just put it back
                    Err(Error::NotFound(_)) => continue,
                    Err(e) => return Err(e),
                };
                let is_part_of_path = Deleted::read(directory).is_none() || entries.len() == 1;
                if is_part_of_path {
                    let path = |entry: &Entry| format!("{directory}/{}", entry.name);
                    next.extend(entries.into_iter().map(|entry| (path(&entry), entry)));
                } else {
                    let name = directory.rsplit('/').next().unwrap_or_default();
                    let entry = Entry {
                        name: name.to_string(),
                        is_directory: true,
                        ..Entry::default()
                    };
                    found.push(trashed(&server, directory, entry));
                }
            }
            for (path, entry) in next {
                match entry.is_directory {
                    true => directories.push(path),
                    false => found.push(trashed(&server, &path, entry)),
                }
            }
        }
        found.sort_by(|a, b| (b.time, &a.url.path).cmp(&(a.time, &b.url.path)));
        Ok(found)
    }
}
