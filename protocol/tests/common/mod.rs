//! What several tests need

use binc::summary::{LastChange, Summary};
use binc_protocol::directory::names_in;
use binc_protocol::message::{Details, Entry, FileInfo, Kind};
use binc_protocol::moves::{Moves, after_move, is_below};
use binc_protocol::people::People;
use binc_protocol::rights::RIGHTS;
use binc_protocol::server::{ListRequest, Storage};
use std::collections::{BTreeMap, BTreeSet};
use std::io;

#[derive(Default)]
pub struct Memory(
    pub BTreeMap<String, Vec<u8>>,
    pub Moves,
    pub People,
    pub bool,
    /// Whether directories stay when nothing is in them, as on a disk. Each has a file `KEEP` then.
    pub bool,
);

pub const KEEP: &str = ".keep";

impl Memory {
    /// Make the directories above a path
    pub fn keep_directories(&mut self, path: &str) {
        let ends: Vec<_> = path.match_indices('/').map(|(i, _)| i).collect();
        for directory in ends.into_iter().map(|end| &path[..end]).filter(|_| self.4) {
            self.0.insert(format!("{directory}/{KEEP}"), vec![]);
        }
    }

    /// Directories of the trash don't stay
    fn clean_trash(&mut self) {
        let is_kept = |p: &String| p.ends_with(KEEP);
        let directory = |p: &String| p.split('/').take(2).collect::<Vec<_>>().join("/");
        let used = self.0.keys().filter(|p| !is_kept(p)).map(directory);
        let used: BTreeSet<_> = used.collect();
        (self.0).retain(|p, _| !p.starts_with(".trash/") || used.contains(&directory(p)));
    }

    fn below(&self, path: &str) -> Vec<String> {
        let paths = self.0.keys().filter(|p| is_below(p, path));
        paths.cloned().collect()
    }
}

impl Storage for Memory {
    fn list(&mut self, list: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        if list.path == "later" {
            return None;
        }
        let names = names_in(self.0.keys().map(String::as_str), &list.path, list.below);
        if !list.path.is_empty() && self.below(&list.path).is_empty() {
            return Some(Err(io::ErrorKind::NotFound.into()));
        }
        let full = |name: &str| match list.path.as_str() {
            "" => name.to_string(),
            path => format!("{path}/{name}"),
        };
        let entry = |(name, _): (String, bool)| Entry {
            name: name.clone(),
            ..self.find(&full(&name), list.details).unwrap().unwrap()
        };
        Some(Ok(names.into_iter().map(entry).collect()))
    }

    fn create(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        if self.0.contains_key(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.0.insert(path.to_string(), data.to_vec());
        self.keep_directories(path);
        Ok(())
    }

    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        let file = self.0.get(path);
        file.cloned().ok_or(io::ErrorKind::NotFound.into())
    }

    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        self.0.get_mut(path).unwrap().extend(data);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        *self.0.get_mut(path).unwrap() = data.to_vec();
        Ok(())
    }

    fn truncate(&mut self, path: &str, length: u64) -> io::Result<()> {
        self.0.get_mut(path).unwrap().truncate(length as usize);
        Ok(())
    }

    fn find(&mut self, path: &str, _: Details) -> io::Result<Option<Entry>> {
        let Some(data) = self.0.get(path) else {
            let directory = Entry {
                is_directory: true,
                file: Some(FileInfo::default()),
                kind: Some(Kind::Unknown),
                last_change: Some(LastChange::default()),
                ..Entry::default()
            };
            return Ok((!self.below(path).is_empty()).then_some(directory));
        };
        let summary = Summary::read(io::Cursor::new(data)).unwrap();
        Ok(Some(Entry {
            file: Some(FileInfo {
                size: data.len() as u64,
                time: 5,
            }),
            last_change: summary.as_ref().map(|s| s.last_change.clone()),
            kind: Some(summary.map_or(Kind::Other, |s| Kind::Document {
                id: s.id,
                document_type: s.document_type,
            })),
            ..Entry::default()
        }))
    }

    fn rename(&mut self, path: &str, new: &str) -> io::Result<()> {
        if !self.below(new).is_empty() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        for old in self.below(path) {
            let data = self.0.remove(&old).unwrap();
            self.0.insert(after_move(&old, path, new).unwrap(), data);
        }
        self.1.add(path, new);
        self.keep_directories(new);
        self.clean_trash();
        Ok(())
    }

    fn remove(&mut self, path: &str) -> io::Result<()> {
        self.0.retain(|p, _| !is_below(p, path));
        self.clean_trash();
        Ok(())
    }

    fn moves(&self) -> &Moves {
        &self.1
    }

    fn people(&self) -> &People {
        &self.2
    }

    fn add_name(&mut self, id: &str, name: &str) -> io::Result<()> {
        self.2.add(id, name);
        Ok(())
    }

    fn trash(&mut self) -> io::Result<Vec<String>> {
        let names = self.0.keys().filter_map(|p| p.strip_prefix(".trash/"));
        let names = names.filter_map(|p| p.split('/').next());
        Ok(names.map(str::to_string).collect())
    }

    fn rights(&mut self) -> Vec<String> {
        let is_rights = |p: &&String| p.rsplit('/').next() == Some(RIGHTS);
        self.0.keys().filter(is_rights).cloned().collect()
    }

    fn had_rights(&self) -> bool {
        self.3
    }

    fn note_rights(&mut self) -> io::Result<()> {
        self.3 = true;
        Ok(())
    }
}
