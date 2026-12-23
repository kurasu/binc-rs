//! Folders and documents, here or on a server, and what is in a folder

use super::recent::Recent;
use binc_login::Logins;
use binc_repo::{
    Deleted, Details, DocumentUrl, Entry, Error, Kind, Repo, TRASH, Trashed, is_in_trash,
};
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

const PATIENCE: Duration = Duration::from_secs(20);

/// Where a folder or a document is
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The servers and documents that were used last
    Home,
    /// An absolute path
    Local(PathBuf),
    /// The path has no slashes at the ends
    Server(DocumentUrl),
}

/// Something in a folder
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub is_directory: bool,
    /// Where it is, if that isn't its name in the folder
    pub target: Option<Place>,
    /// Says more about a shortcut
    pub about: String,
    /// In bytes. Old servers don't tell, and neither these.
    pub size: Option<u64>,
    pub time: Option<SystemTime>,
    pub kind: Kind,
}

impl Item {
    fn new(entry: Entry) -> Item {
        let file = entry.file.filter(|_| !entry.is_directory);
        let time = file.filter(|f| f.time > 0).and_then(|f| {
            // The server can send anything
            SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(f.time))
        });
        Item {
            name: entry.name,
            is_directory: entry.is_directory,
            target: None,
            about: String::new(),
            size: file.map(|f| f.size),
            time,
            kind: entry.kind.unwrap_or_default(),
        }
    }

    /// Something in the trash, with the name and the time when it was deleted
    fn deleted(trashed: Trashed) -> Item {
        let time = trashed.time.map(Duration::from_millis);
        Item {
            name: trashed.url.without_trash().path,
            target: Some(Place::Server(trashed.url)),
            time: time.and_then(|time| SystemTime::UNIX_EPOCH.checked_add(time)),
            ..Item::new(trashed.entry)
        }
    }

    fn shortcut(target: Place, is_directory: bool, about: &str) -> Item {
        Item {
            name: target.name(),
            is_directory,
            target: Some(target),
            about: about.to_string(),
            size: None,
            time: None,
            kind: Kind::Unknown,
        }
    }

    /// The `binc.id` of a document
    pub fn id(&self) -> Option<Uuid> {
        match self.kind {
            Kind::Document { id, .. } => id,
            _ => None,
        }
    }

    pub fn document_type(&self) -> Option<&str> {
        match &self.kind {
            Kind::Document { document_type, .. } => document_type.as_deref(),
            _ => None,
        }
    }
}

impl Display for Place {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Place::Home => write!(f, "home"),
            Place::Local(path) => write!(f, "{}", path.display()),
            Place::Server(url) => write!(f, "{url}"),
        }
    }
}

impl Place {
    pub fn parse(text: &str) -> Result<Place, Error> {
        if !text.contains("://") {
            return Ok(Place::Local(std::path::absolute(text)?.canonicalize()?));
        }
        let mut url = DocumentUrl::parse(text).map_err(|e| Error::Address(e.to_string()))?;
        url.path = url.path.trim_matches('/').to_string();
        Ok(Place::Server(url))
    }

    /// An address or a path that somebody types. A name alone is that of a server.
    pub fn parse_typed(text: &str) -> Result<Place, Error> {
        let text = text.trim();
        let is_path = text.starts_with(['/', '.', '~']) || Path::new(text).is_absolute();
        if let Some(rest) = text.strip_prefix('~')
            && let Some(home) = dirs::home_dir()
        {
            let path = home.join(rest.trim_start_matches('/'));
            return Ok(Place::Local(path.canonicalize()?));
        }
        match is_path || text.contains("://") {
            true => Place::parse(text),
            false => Place::parse(&format!("binc://{text}")),
        }
    }

    /// Read what `Display` wrote. That is not for people, so there are no relative paths.
    pub fn parse_stored(text: &str) -> Option<Place> {
        if text.chars().any(char::is_control) {
            return None;
        }
        match text.contains("://") {
            true => Place::parse(text).ok(),
            false => Path::new(text)
                .is_absolute()
                .then(|| Place::Local(text.into())),
        }
    }

    /// Whether this is a server, and not something on it
    pub fn is_top(&self) -> bool {
        matches!(self, Place::Server(url) if url.path.is_empty())
    }

    /// The trash of the server that this is on
    pub fn trash(&self) -> Option<Place> {
        match self {
            Place::Server(url) => Some(Place::Server(DocumentUrl {
                path: TRASH.to_string(),
                ..url.clone()
            })),
            _ => None,
        }
    }

    /// Whether this is the trash of a server
    pub fn is_trash(&self) -> bool {
        matches!(self, Place::Server(url) if url.path == TRASH)
    }

    /// Whether this is something that was deleted
    pub fn is_deleted(&self) -> bool {
        matches!(self, Place::Server(url) if Deleted::read(&url.path).is_some())
    }

    /// The folder that this is in
    pub fn parent(&self) -> Option<Place> {
        match self {
            Place::Home => None,
            Place::Local(path) => Some(match path.parent() {
                Some(parent) => Place::Local(parent.to_path_buf()),
                None => Place::Home,
            }),
            Place::Server(url) if url.path.is_empty() => Some(Place::Home),
            Place::Server(url) => {
                let parent = url.path.rsplit_once('/').map_or("", |(parent, _)| parent);
                // The folders with the time are only there for the trash itself
                let is_inside = is_in_trash(parent) && Deleted::read(parent).is_none();
                let parent = if is_inside { TRASH } else { parent };
                Some(Place::Server(DocumentUrl {
                    path: parent.to_string(),
                    ..url.clone()
                }))
            }
        }
    }

    pub fn join(&self, name: &str) -> Place {
        match self {
            // Everything there has a target
            Place::Home => Place::Home,
            Place::Local(path) => Place::Local(path.join(name)),
            Place::Server(url) => {
                let path = match url.path.as_str() {
                    "" => name.to_string(),
                    path => format!("{path}/{name}"),
                };
                let url = url.clone();
                Place::Server(DocumentUrl { path, ..url })
            }
        }
    }

    /// The last part of the path, or the server
    pub fn name(&self) -> String {
        if let Place::Local(path) = self
            && let Some(name) = path.file_name()
        {
            return name.to_string_lossy().into_owned();
        }
        self.parts().pop().unwrap_or_default()
    }

    /// The server and the folders on the way, for the title
    pub fn parts(&self) -> Vec<String> {
        match self {
            Place::Home => vec!["Places".to_string()],
            Place::Local(path) => {
                let home = dirs::home_dir();
                let in_home = home.and_then(|home| Some(path.strip_prefix(home).ok()?.to_owned()));
                let start = in_home.is_some().then(|| "~".to_string());
                let path = in_home.as_ref().unwrap_or(path);
                let names = path.iter().map(|p| p.to_string_lossy().into_owned());
                let names = names.filter(|p| p != "/");
                let parts: Vec<_> = start.into_iter().chain(names).collect();
                match parts.is_empty() {
                    true => vec!["/".to_string()],
                    false => parts,
                }
            }
            Place::Server(url) => {
                let mut parts = vec![url.host.clone()];
                // Several servers can be on one computer. These are what the addresses mean without a port.
                if !matches!(url.port, 2525 | 443) {
                    parts[0] += &format!(":{}", url.port);
                }
                let path = match is_in_trash(&url.path) {
                    true => {
                        parts.push("trash".to_string());
                        Deleted::read(&url.path).map_or("", |deleted| deleted.path)
                    }
                    false => &url.path,
                };
                parts.extend(path.split('/').filter(|p| !p.is_empty()).map(Into::into));
                parts
            }
        }
    }

    /// What is in this folder. This waits for the server.
    pub fn list(&self, sources: &Sources) -> Result<Vec<Item>, Error> {
        let entries = match self {
            Place::Home => return Ok(sources.home()),
            Place::Server(url) if self.is_trash() => {
                let trash = sources.repo.trash(&url.to_string())?;
                // The newest is the first
                return Ok(trash.into_iter().map(Item::deleted).collect());
            }
            Place::Server(url) => sources.repo.list_with(url.to_string(), Details::ALL)?,
            Place::Local(path) => sources.repo.list_with(path, Details::ALL)?,
        };
        let mut items: Vec<Item> = entries.into_iter().map(Item::new).collect();
        items.sort_by_cached_key(|i| (!i.is_directory, i.name.to_lowercase(), i.name.clone()));
        Ok(items)
    }

    /// Whether this is a folder. This waits for the server.
    pub fn is_folder(&self, sources: &Sources) -> Result<bool, Error> {
        let url = match self {
            Place::Home => return Ok(true),
            Place::Local(path) => return Ok(std::fs::metadata(path)?.is_dir()),
            Place::Server(url) if url.path.is_empty() => return Ok(true),
            Place::Server(url) => url,
        };
        let (parent, name) = url.path.rsplit_once('/').unwrap_or(("", &url.path));
        let parent = DocumentUrl {
            path: parent.to_string(),
            ..url.clone()
        };
        if self.is_trash() {
            return Ok(true);
        }
        // Also without a connection, and if it is gone, because the copy can have changes that are nowhere else
        if sources.documents.has_copy(&url.to_string()) {
            return Ok(false);
        }
        // No details, because those of a large folder can take long
        let entries = match sources.repo.list(&parent.to_string()) {
            Err(Error::NotFound(_)) => vec![],
            result => result?,
        };
        if let Some(entry) = entries.into_iter().find(|e| e.name == name) {
            return Ok(entry.is_directory);
        }
        // The server may know where it is now. A folder is known by `Error::Moved`.
        let doc = sources.repo.open(url.to_string())?;
        match doc.wait(PATIENCE) {
            Err(Error::NotFound(_)) => {}
            result => return result.map(|()| false),
        }
        sources.repo.list(&url.to_string()).map(|_| true)
    }
}

/// Where that folder is, also if there is none yet
pub fn storage_path() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("binc").join("documents"))
}

/// A folder for copies of documents on servers, which only this user can read. `None` if there can't be one.
pub fn storage() -> Option<PathBuf> {
    let folder = storage_path()?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&folder).ok()?;
    Some(folder)
}

/// What a person needs to get anywhere
#[derive(Clone)]
pub struct Sources {
    /// For lists and previews
    pub repo: Repo,
    /// For the documents that somebody opens. Those on servers are stored on this computer, so that nothing gets lost
    /// without a connection.
    pub documents: Repo,
    /// Whether that is possible
    pub is_stored: bool,
    pub logins: Logins,
    pub recent: Recent,
}

impl Sources {
    /// The servers, what was used last, and where to start on this computer
    fn home(&self) -> Vec<Item> {
        let (servers, recent): (Vec<_>, Vec<_>) =
            self.recent.load().into_iter().partition(Place::is_top);
        let mut items: Vec<Item> = vec![];
        let logins = self.logins.servers().into_iter();
        let logins = logins.filter_map(|server| Place::parse(&server).ok());
        for server in servers.into_iter().chain(logins) {
            if !items.iter().any(|i| i.target.as_ref() == Some(&server)) {
                items.push(Item::shortcut(server, true, "server"));
            }
        }
        for place in recent {
            let parts = place.parts();
            let folder = parts[..parts.len() - 1].join(" › ");
            let is_directory = match &place {
                Place::Local(path) => match std::fs::metadata(path) {
                    Ok(metadata) => metadata.is_dir(),
                    // It is gone, or on a disk that isn't here now
                    Err(_) => continue,
                },
                _ => false,
            };
            items.push(Item::shortcut(place, is_directory, &folder));
        }
        let folders = [
            (std::env::current_dir().ok(), "this folder"),
            (dirs::home_dir(), "your home folder"),
        ];
        for (path, text) in folders {
            let is_new = |path: &PathBuf| {
                let place = Place::Local(path.clone());
                !items.iter().any(|i| i.target.as_ref() == Some(&place))
            };
            if let Some(path) = path.filter(is_new) {
                items.push(Item::shortcut(Place::Local(path), true, text));
            }
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        let top = Place::parse("binc://nas.local/").unwrap();
        assert_eq!(top.parent(), Some(Place::Home));
        assert_eq!(top.name(), "nas.local");
        let soups = top.join("my recipes").join("soups.binc");
        assert_eq!(soups.parts(), ["nas.local", "my recipes", "soups.binc"]);
        assert_eq!(Place::parse(&soups.to_string()).unwrap(), soups);
        assert_eq!(soups.parent().unwrap().parent(), Some(top.clone()));
        assert!(Place::parse("binc://").is_err());
        assert_eq!(Place::parse_typed(" nas.local ").unwrap(), top);
        let other = Place::parse_typed("nas.local:3000/a").unwrap();
        assert_eq!(other.parts(), ["nas.local:3000", "a"]);
    }

    #[test]
    fn local_folders() {
        let folder = std::env::temp_dir().join(format!("binc-place-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Zoo")).unwrap();
        for name in ["b", "A", ".hidden"] {
            std::fs::write(folder.join(name), "12345").unwrap();
        }
        let place = Place::parse(folder.to_str().unwrap()).unwrap();
        let sources = Sources {
            repo: Repo::new(),
            documents: Repo::new(),
            is_stored: false,
            logins: Logins::in_folder(folder.join("logins")),
            recent: Recent::default(),
        };
        let items = place.list(&sources).unwrap();
        let names: Vec<_> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["Zoo", "A", "b"]);
        assert_eq!(items[1].size, Some(5));
        assert_eq!(place.join("Zoo").parent().unwrap(), place);
        assert!(place.is_folder(&sources).unwrap());
        assert!(!place.join("b").is_folder(&sources).unwrap());
        assert!(place.join("c").is_folder(&sources).is_err());
        assert_eq!(Place::Local("/".into()).parts(), ["/"]);
        let home = Place::Local(dirs::home_dir().unwrap());
        assert_eq!(home.join("a").parts(), ["~", "a"]);
        assert_eq!(home.parts(), ["~"]);
        assert_ne!(home.name(), "~");
        assert_eq!(Place::Local("/".into()).parent(), Some(Place::Home));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
