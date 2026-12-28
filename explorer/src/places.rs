//! Folders and documents, here or on a server, and those that were used last

use binc_repo::{Deleted, Details, DocumentUrl, Error, Kind, Repo, TRASH, Trashed, is_in_trash};
use binc_view::changes::format_time;
use binc_view::moving::Target;
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::{fs, io};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    /// The servers and documents that were used last
    Home,
    Local(PathBuf),
    /// The address, without slashes at the end
    Server(String),
}

/// Something in a folder
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub place: Place,
    pub name: String,
    pub is_folder: bool,
    /// The type of a document, or where something is that was used last
    pub about: String,
    /// The `binc.id` of a document
    pub id: Option<Uuid>,
}

impl Item {
    /// For renaming and deleting. `None` if it isn't on a server.
    pub fn target(&self) -> Option<Target> {
        let url = self.place.url().filter(|url| !url.path.is_empty())?;
        Some(Target::new(url, self.id))
    }

    /// Something in the trash, with the path that it had
    fn deleted(trashed: Trashed) -> Item {
        Item {
            name: trashed.url.without_trash().path,
            about: trashed.time.and_then(format_time).unwrap_or_default(),
            is_folder: trashed.entry.is_directory,
            id: match trashed.entry.kind {
                Some(Kind::Document { id, .. }) => id,
                _ => None,
            },
            place: Place::Server(trashed.url.to_string()),
        }
    }
}

impl Display for Place {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Place::Home => write!(f, "Places"),
            Place::Local(path) => write!(f, "{}", path.display()),
            Place::Server(url) => write!(f, "{url}"),
        }
    }
}

impl Place {
    /// An address or a path that somebody types. A name alone is that of a server.
    pub fn parse(text: &str) -> Result<Place, Error> {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix('~')
            && let Some(home) = dirs::home_dir()
        {
            return Ok(Place::Local(home.join(rest.trim_start_matches('/'))));
        }
        if text.starts_with(['/', '.']) || Path::new(text).is_absolute() {
            return Ok(Place::Local(std::path::absolute(text)?));
        }
        let text = match text.contains("://") {
            true => text.to_string(),
            false => format!("binc://{text}"),
        };
        let mut url = DocumentUrl::parse(&text).map_err(|e| Error::Address(e.to_string()))?;
        url.path = url.path.trim_matches('/').to_string();
        Ok(Place::Server(url.to_string()))
    }

    pub fn url(&self) -> Option<DocumentUrl> {
        match self {
            Place::Server(url) => DocumentUrl::parse(url).ok(),
            _ => None,
        }
    }

    /// The trash of the server where this is
    pub fn trash(&self) -> Option<Place> {
        let mut url = self.url()?;
        url.path = TRASH.to_string();
        Some(Place::Server(url.to_string()))
    }

    pub fn is_trash(&self) -> bool {
        self.url().is_some_and(|url| url.path == TRASH)
    }

    /// Whether this is something in the trash of a server
    pub fn is_deleted(&self) -> bool {
        self.url().is_some_and(|url| is_in_trash(&url.path))
    }

    /// The last part of the path, or the server
    pub fn name(&self) -> String {
        match self {
            Place::Home => self.to_string(),
            Place::Local(path) => match path.file_name() {
                Some(name) => name.to_string_lossy().into_owned(),
                None => self.to_string(),
            },
            Place::Server(url) => match DocumentUrl::parse(url) {
                Ok(url) if url.path.is_empty() => url.host,
                Ok(url) if url.path == TRASH => "Trash".to_string(),
                Ok(url) => url.path.rsplit('/').next().unwrap_or("").to_string(),
                Err(_) => url.clone(),
            },
        }
    }

    pub fn parent(&self) -> Place {
        match self {
            Place::Home => Place::Home,
            Place::Local(path) => path
                .parent()
                .map_or(Place::Home, |p| Place::Local(p.into())),
            Place::Server(url) => match DocumentUrl::parse(url) {
                Ok(mut url) if !url.path.is_empty() => {
                    let parent = url.path.rsplit_once('/').map_or("", |(parent, _)| parent);
                    // The folders with the time are only there for the trash itself
                    let is_inside = is_in_trash(parent) && Deleted::read(parent).is_none();
                    url.path = if is_inside { TRASH } else { parent }.to_string();
                    Place::Server(url.to_string())
                }
                _ => Place::Home,
            },
        }
    }

    fn join(&self, name: &str) -> Place {
        match self {
            Place::Home => Place::Home,
            Place::Local(path) => Place::Local(path.join(name)),
            Place::Server(url) => Place::Server(format!("{}/{name}", url.trim_end_matches('/'))),
        }
    }

    /// Whether this looks like a document. Only the server or the disk really knows.
    pub fn is_document(&self) -> bool {
        self.name().ends_with(".binc")
    }

    /// What is in this folder. This waits for the disk or the server.
    pub fn list(&self, repo: &Repo, recent: &Recent) -> Result<Vec<Item>, Error> {
        let entries = match self {
            Place::Home => return Ok(home(recent)),
            Place::Server(url) if self.is_trash() => {
                // The newest is the first
                return Ok(repo.trash(url)?.into_iter().map(Item::deleted).collect());
            }
            Place::Server(url) => repo.list_with(url, Details::ALL)?,
            Place::Local(path) => repo.list_with(path, Details::ALL)?,
        };
        let items = entries.into_iter().filter(|e| !e.name.starts_with('.'));
        let items = items.filter(|e| {
            // Other files can't be opened
            e.is_directory || !matches!(e.kind, Some(Kind::Unknown) | None) || {
                matches!(self, Place::Server(_)) || e.name.ends_with(".binc")
            }
        });
        let mut items: Vec<Item> = items
            .map(|entry| Item {
                place: self.join(&entry.name),
                id: match entry.kind {
                    Some(Kind::Document { id, .. }) => id,
                    _ => None,
                },
                about: match entry.kind {
                    Some(Kind::Document { document_type, .. }) => document_type.unwrap_or_default(),
                    _ => String::new(),
                },
                name: entry.name,
                is_folder: entry.is_directory,
            })
            .collect();
        items.sort_by_cached_key(|i| (!i.is_folder, i.name.to_lowercase(), i.name.clone()));
        Ok(items)
    }
}

/// What was used last, the servers of that, and the folder of the user
fn home(recent: &Recent) -> Vec<Item> {
    let mut folders = vec![];
    let mut documents = vec![];
    for place in recent.load() {
        let mut server = place.clone();
        while let Place::Server(_) = server.parent() {
            server = server.parent();
        }
        if let Place::Server(url) = &server {
            let item = Item {
                name: server.name(),
                about: url.clone(),
                is_folder: true,
                id: None,
                place: server,
            };
            if !folders.contains(&item) {
                folders.push(item);
            }
        }
        if place.is_document() {
            documents.push(Item {
                name: place.name(),
                about: place.parent().to_string(),
                is_folder: false,
                id: None,
                place,
            });
        }
    }
    folders.extend(dirs::home_dir().map(|path| Item {
        name: "Files".to_string(),
        about: path.display().to_string(),
        is_folder: true,
        id: None,
        place: Place::Local(path),
    }));
    folders.extend(documents);
    folders
}

/// Older ones are forgotten
const LARGEST: usize = 50;

/// A file with an address or path in each line, the newest first. The command line has the same one.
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
            lock: Arc::default(),
        }
    }

    pub fn of_user() -> Recent {
        Recent::new(dirs::config_dir().map(|folder| folder.join("binc").join("recent")))
    }

    pub fn load(&self) -> Vec<Place> {
        let text = self.file.as_ref().and_then(|f| fs::read_to_string(f).ok());
        let text = text.unwrap_or_default();
        let is_place = |line: &&str| {
            !line.chars().any(char::is_control)
                && (line.contains("://") || Path::new(line).is_absolute())
        };
        let places = text.lines().filter(is_place);
        places.filter_map(|line| Place::parse(line).ok()).collect()
    }

    /// Put a place at the start
    pub fn add(&self, place: &Place) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if *place == Place::Home || place.to_string().chars().any(char::is_control) {
            return Ok(());
        }
        self.change(file, |places| {
            places.retain(|p| p != place);
            places.insert(0, place.clone());
            places.truncate(LARGEST);
        })
    }

    pub fn remove(&self, place: &Place) -> io::Result<()> {
        match &self.file {
            Some(file) => self.change(file, |places| places.retain(|p| p != place)),
            None => Ok(()),
        }
    }

    fn change(&self, file: &Path, change: impl FnOnce(&mut Vec<Place>)) -> io::Result<()> {
        let _lock = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut places = self.load();
        change(&mut places);
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Another program that writes at the same time can win, but never leaves half a file
        let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
        let lines = places.iter().map(|place| format!("{place}\n"));
        fs::write(&temporary, lines.collect::<String>())?;
        fs::rename(temporary, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places() {
        let server = Place::parse("nas.local").unwrap();
        assert_eq!(server.name(), "nas.local");
        let document = Place::parse("binc://nas.local/a/b.binc/").unwrap();
        assert_eq!(document.name(), "b.binc");
        assert_eq!(document.parent().name(), "a");
        assert_eq!(document.parent().parent(), server);
        assert_eq!(server.parent(), Place::Home);
        assert_eq!(server.join("a").join("b.binc"), document);
        let deleted = Place::parse("nas.local/.trash/20270102T030405Z/a/b.binc").unwrap();
        assert_eq!(deleted.parent().parent(), server.trash().unwrap());
        assert_eq!(document.parent().trash().unwrap().parent(), server);
        assert!(Place::parse("binc://").is_err());
        let path = Place::parse("/a/b c.binc").unwrap();
        assert_eq!(path.parent().parent().parent(), Place::Home);
    }

    #[test]
    fn newest_first() {
        let folder = std::env::temp_dir().join(format!("explorer-recent-{}", std::process::id()));
        let recent = Recent::new(Some(folder.join("a/recent")));
        assert_eq!(recent.load(), []);
        let document = Place::parse("binc://nas.local/tasks.binc").unwrap();
        let file = Place::Local(folder.join("a b.binc"));
        for place in [&document, &file, &document] {
            recent.add(place).unwrap();
        }
        assert_eq!(recent.load(), [document.clone(), file]);
        let names: Vec<_> = home(&recent).into_iter().map(|i| i.name).collect();
        assert_eq!(names[0], "nas.local");
        assert_eq!(names[names.len() - 2..], ["tasks.binc", "a b.binc"]);
        recent.remove(&document).unwrap();
        assert_eq!(recent.load().len(), 1);
        fs::remove_dir_all(folder).unwrap();
    }
}
