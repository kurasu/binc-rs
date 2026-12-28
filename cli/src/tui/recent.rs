//! The servers and documents that were used last, in a file with one address or path per line, the newest first

use super::place::Place;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// Older ones are forgotten
const LARGEST: usize = 50;

/// Copies are for the same file
#[derive(Clone, Default)]
pub struct Recent {
    /// Without it, nothing is stored
    file: Option<PathBuf>,
    /// Only one thread changes the file at a time
    lock: Arc<Mutex<()>>,
}

impl Recent {
    pub fn new(file: Option<PathBuf>) -> Recent {
        Recent {
            file,
            ..Recent::default()
        }
    }

    /// The file of this user
    pub fn of_user() -> Recent {
        Recent::new(dirs::config_dir().map(|folder| folder.join("binc").join("recent")))
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn load(&self) -> Vec<Place> {
        let text = self.file.as_ref().and_then(|f| fs::read_to_string(f).ok());
        let text = text.unwrap_or_default();
        text.lines().filter_map(Place::parse_stored).collect()
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Place>)) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let _lock = self.lock();
        let mut places = self.load();
        change(&mut places);
        places.truncate(LARGEST);
        let lines = places.iter().map(|place| format!("{place}\n"));
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Another program that writes at the same time can win, but never leaves half a file
        let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temporary, lines.collect::<String>())?;
        fs::rename(temporary, file)
    }

    /// Put a place at the start. Places that can't be written as a line are left out.
    pub fn add(&self, place: &Place) -> io::Result<()> {
        if Place::parse_stored(&place.to_string()).as_ref() != Some(place) {
            return Ok(());
        }
        self.change(|places| {
            places.retain(|p| p != place);
            places.insert(0, place.clone());
        })
    }

    /// A document has another address now
    pub fn replace(&self, old: &Place, new: &Place) -> io::Result<()> {
        let is_storable = Place::parse_stored(&new.to_string()).as_ref() == Some(new);
        self.change(|places| {
            places.retain(|p| p != old && p != new);
            if is_storable {
                places.insert(0, new.clone());
            }
        })
    }

    pub fn remove(&self, place: &Place) -> io::Result<()> {
        self.change(|places| places.retain(|p| p != place))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first() {
        let folder = std::env::temp_dir().join(format!("binc-recent-{}", std::process::id()));
        let recent = Recent::new(Some(folder.join("a/recent")));
        assert_eq!(recent.load(), []);
        let server = Place::parse("binc://nas.local").unwrap();
        let local = |name: &str| Place::Local(folder.join(name));
        for place in [&server, &local("a b"), &local("c"), &server] {
            recent.add(place).unwrap();
        }
        assert_eq!(recent.load(), [server.clone(), local("c"), local("a b")]);
        // It would become two lines
        recent.add(&local("d\ne")).unwrap();
        recent.remove(&local("c")).unwrap();
        assert_eq!(recent.load(), [server, local("a b")]);
        for i in 0..LARGEST {
            recent.add(&local(&i.to_string())).unwrap();
        }
        assert_eq!(recent.load().len(), LARGEST);
        // Something else wrote to it
        fs::write(folder.join("a/recent"), "\nrelative\nbinc://\n\u{1b}[31m\n").unwrap();
        assert_eq!(recent.load(), []);
        fs::remove_dir_all(folder).unwrap();
    }
}
