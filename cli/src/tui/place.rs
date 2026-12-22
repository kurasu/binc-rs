//! Folders and documents, here or on a server, and what is in a folder

use binc_repo::{DocumentUrl, Error, Repo};
use std::fmt::{Display, Formatter};
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

/// Where a folder or a document is
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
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
    /// The size in bytes and the last change, which servers don't tell yet (SP15)
    pub details: Option<(u64, SystemTime)>,
}

impl Display for Place {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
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

    pub fn is_on_server(&self) -> bool {
        matches!(self, Place::Server(_))
    }

    /// The folder that this is in, unless it is the top one
    pub fn parent(&self) -> Option<Place> {
        match self {
            Place::Local(path) => Some(Place::Local(path.parent()?.to_path_buf())),
            Place::Server(url) if url.path.is_empty() => None,
            Place::Server(url) => {
                let parent = url.path.rsplit_once('/').map_or("", |(parent, _)| parent);
                Some(Place::Server(DocumentUrl {
                    path: parent.to_string(),
                    ..url.clone()
                }))
            }
        }
    }

    pub fn join(&self, name: &str) -> Place {
        match self {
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
        self.parts().pop().unwrap_or_default()
    }

    /// The server and the folders on the way, for the title
    pub fn parts(&self) -> Vec<String> {
        match self {
            Place::Local(path) => {
                let parts = path.iter().map(|p| p.to_string_lossy().into_owned());
                let parts: Vec<_> = parts.filter(|p| p != "/").collect();
                match parts.is_empty() {
                    true => vec!["/".to_string()],
                    false => parts,
                }
            }
            Place::Server(url) => {
                let mut parts = vec![url.host.clone()];
                parts.extend(
                    url.path
                        .split('/')
                        .filter(|p| !p.is_empty())
                        .map(Into::into),
                );
                parts
            }
        }
    }

    /// What is in this folder. This waits for the server.
    pub fn list(&self, repo: &Repo) -> Result<Vec<Item>, Error> {
        let mut items = vec![];
        match self {
            Place::Server(url) => {
                let entries = repo.list(&url.to_string())?.into_iter();
                items.extend(entries.map(|e| Item {
                    name: e.name,
                    is_directory: e.is_directory,
                    details: None,
                }));
            }
            Place::Local(path) => {
                for entry in std::fs::read_dir(path)? {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    // Follows links. One that leads nowhere is still in the list.
                    let metadata = std::fs::metadata(entry.path()).ok();
                    if !name.starts_with('.') {
                        items.push(Item {
                            name,
                            is_directory: metadata.as_ref().is_some_and(|m| m.is_dir()),
                            details: metadata
                                .filter(|m| m.is_file())
                                .and_then(|m| Some((m.len(), m.modified().ok()?))),
                        });
                    }
                }
            }
        }
        items.sort_by_cached_key(|i| (!i.is_directory, i.name.to_lowercase(), i.name.clone()));
        Ok(items)
    }

    /// Whether this is a folder. This waits for the server.
    pub fn is_folder(&self, repo: &Repo) -> Result<bool, Error> {
        let Some(parent) = self.parent().filter(|_| self.is_on_server()) else {
            return Ok(match self {
                Place::Local(path) => std::fs::metadata(path)?.is_dir(),
                Place::Server(_) => true,
            });
        };
        let name = self.name();
        let mut items = parent.list(repo)?.into_iter();
        let item = items.find(|i| i.name == name);
        let not_found =
            || io::Error::new(io::ErrorKind::NotFound, "there is nothing with this name");
        Ok(item.ok_or_else(not_found)?.is_directory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        let top = Place::parse("binc://nas.local/").unwrap();
        assert_eq!(top.parent(), None);
        assert_eq!(top.name(), "nas.local");
        let soups = top.join("my recipes").join("soups.binc");
        assert_eq!(soups.parts(), ["nas.local", "my recipes", "soups.binc"]);
        assert_eq!(Place::parse(&soups.to_string()).unwrap(), soups);
        assert_eq!(soups.parent().unwrap().parent(), Some(top));
        assert!(Place::parse("binc://").is_err());
    }

    #[test]
    fn local_folders() {
        let folder = std::env::temp_dir().join(format!("binc-place-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Zoo")).unwrap();
        for name in ["b", "A", ".hidden"] {
            std::fs::write(folder.join(name), "12345").unwrap();
        }
        let place = Place::parse(folder.to_str().unwrap()).unwrap();
        let items = place.list(&Repo::new()).unwrap();
        let names: Vec<_> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["Zoo", "A", "b"]);
        assert_eq!(items[1].details.unwrap().0, 5);
        assert_eq!(place.join("Zoo").parent().unwrap(), place);
        assert!(place.is_folder(&Repo::new()).unwrap());
        assert!(!place.join("b").is_folder(&Repo::new()).unwrap());
        assert!(place.join("c").is_folder(&Repo::new()).is_err());
        assert_eq!(Place::Local("/".into()).parts(), ["/"]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
