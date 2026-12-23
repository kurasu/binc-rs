//! Where programs keep refresh tokens: in the password store of the system, or in a file that only the user can read

use crate::{Error, Login};
use binc_repo::LoginInfo;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use web_time::SystemTime;

/// What programs are called in the password store
const SERVICE: &str = "binc";
/// The extension of files with the address of a server that has a login
const SERVER: &str = "server";

pub(crate) struct Store {
    /// For the locks, and for the logins that are not in the password store. Without it, nothing is stored.
    folder: Option<PathBuf>,
    use_password_store: bool,
    /// Whether the password store hasn't answered yet. It may be asking the user for permission.
    pub is_waiting: AtomicBool,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    issuer: String,
    client_id: String,
    scopes: String,
    audience: String,
    person: String,
    name: String,
    refresh_token: String,
}

fn local_error(e: impl std::fmt::Display) -> Error {
    Error::Local(format!("the login can't be stored or read: {e}"))
}

impl Store {
    pub fn new(folder: Option<PathBuf>, use_password_store: bool) -> Store {
        Store {
            folder,
            use_password_store,
            is_waiting: AtomicBool::new(false),
        }
    }

    fn wait_for<T>(&self, answer: impl FnOnce() -> T) -> T {
        self.is_waiting.store(true, Ordering::Relaxed);
        let answer = answer();
        self.is_waiting.store(false, Ordering::Relaxed);
        answer
    }

    fn path(&self, server: &str, extension: &str) -> Option<PathBuf> {
        let name = Sha256::digest(server);
        let name: String = name[..16].iter().map(|b| format!("{b:02x}")).collect();
        Some(self.folder.as_ref()?.join(name).with_extension(extension))
    }

    /// Keep other programs from using the login until this is dropped
    pub fn lock(&self, server: &str) -> Option<File> {
        let path = self.path(server, "lock")?;
        fs::create_dir_all(path.parent()?).ok()?;
        let file = File::create(path).ok()?;
        file.lock().ok()?;
        Some(file)
    }

    fn entry(&self, server: &str) -> Option<keyring::Entry> {
        let entry = self
            .use_password_store
            .then(|| keyring::Entry::new(SERVICE, server));
        entry.and_then(Result::ok)
    }

    /// The login, which has no access token
    pub fn load(&self, server: &str) -> Result<Option<Login>, Error> {
        let path = self.path(server, "json");
        let file = path.map(fs::read_to_string);
        let text = match file {
            // This is newer than what may be in the password store, see `save`
            Some(Ok(text)) => Some(text),
            Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => return Err(local_error(e)),
            _ => match (self.entry(server)).map(|e| self.wait_for(|| e.get_password())) {
                Some(Ok(text)) => Some(text),
                None | Some(Err(keyring::Error::NoEntry)) => None,
                Some(Err(e)) => {
                    // Not an error, because most servers can be used without a login
                    log::warn!("the password store can't be read: {e}");
                    None
                }
            },
        };
        let Some(text) = text else {
            return Ok(None);
        };
        // One that can't be read is as good as none
        let stored = serde_json::from_str::<Stored>(&text).ok();
        Ok(stored.map(|stored| Login {
            info: LoginInfo {
                issuer: stored.issuer,
                client_id: stored.client_id,
                scopes: stored.scopes,
                audience: stored.audience,
            },
            access_token: String::new(),
            expires: SystemTime::UNIX_EPOCH,
            refresh_token: Some(stored.refresh_token),
            person: stored.person,
            name: stored.name,
        }))
    }

    /// The servers that have a login. Those of older versions appear once their login is renewed.
    pub fn servers(&self) -> Vec<String> {
        let files = self.folder.as_ref().and_then(|f| fs::read_dir(f).ok());
        let paths = files.into_iter().flatten().flatten().map(|f| f.path());
        let names = paths.filter(|p| p.extension().is_some_and(|e| e == SERVER));
        let mut servers: Vec<_> = names.flat_map(fs::read_to_string).collect();
        servers.sort();
        servers
    }

    pub fn save(&self, server: &str, login: &Login) -> Result<(), Error> {
        let Some(refresh_token) = login.refresh_token.clone() else {
            // One from before must not come back
            return self.delete(server);
        };
        // The password store can't tell which logins it has
        if let Some(path) = self.path(server, SERVER) {
            write_private(&path, server.as_bytes()).map_err(local_error)?;
        }
        let info = login.info.clone();
        let stored = Stored {
            issuer: info.issuer,
            client_id: info.client_id,
            scopes: info.scopes,
            audience: info.audience,
            person: login.person.clone(),
            name: login.name.clone(),
            refresh_token,
        };
        let text = serde_json::to_string(&stored).map_err(local_error)?;
        let path = self.path(server, "json");
        if let Some(entry) = self.entry(server) {
            match self.wait_for(|| entry.set_password(&text)) {
                Ok(()) => {
                    return match path.map(fs::remove_file) {
                        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(local_error(e)),
                        _ => Ok(()),
                    };
                }
                // Windows only has space for short ones, and on Linux there may be none
                Err(e) => log::info!("the password store can't be used: {e}"),
            }
        }
        match path {
            Some(path) => write_private(&path, text.as_bytes()).map_err(local_error),
            None => Ok(()),
        }
    }

    pub fn delete(&self, server: &str) -> Result<(), Error> {
        for extension in ["json", SERVER] {
            let Some(path) = self.path(server, extension) else {
                break;
            };
            match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(local_error(e)),
                _ => {}
            }
        }
        match self.entry(server).map(|e| e.delete_credential()) {
            None | Some(Ok(()) | Err(keyring::Error::NoEntry)) => Ok(()),
            Some(Err(e)) => Err(local_error(e)),
        }
    }
}

/// Replace a file with one that nobody else can read
fn write_private(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(refresh_token: Option<&str>) -> Login {
        Login {
            info: LoginInfo {
                issuer: "https://auth.example.com".to_string(),
                client_id: "binc".to_string(),
                scopes: "openid".to_string(),
                audience: "audience".to_string(),
            },
            access_token: "secret".to_string(),
            expires: SystemTime::now(),
            refresh_token: refresh_token.map(str::to_string),
            person: "id".to_string(),
            name: "name".to_string(),
        }
    }

    fn check(store: &Store, server: &str) {
        store.delete(server).unwrap();
        assert!(store.load(server).unwrap().is_none());
        for token in ["first", "second"] {
            store.save(server, &login(Some(token))).unwrap();
            let loaded = store.load(server).unwrap().unwrap();
            assert_eq!(loaded.refresh_token.as_deref(), Some(token));
            assert_eq!(
                (loaded.person.as_str(), loaded.name.as_str()),
                ("id", "name")
            );
            assert_eq!(loaded.access_token, "");
        }
        // Not with the next login either, if that has none
        store.save(server, &login(None)).unwrap();
        assert!(store.load(server).unwrap().is_none());
    }

    #[test]
    fn files() {
        let folder = std::env::temp_dir().join(format!("binc-login-{}", std::process::id()));
        let store = Store::new(Some(folder.clone()), false);
        check(&store, "binc://localhost:1/");
        store.save("server", &login(Some("x"))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = store.path("server", "json").unwrap();
            let mode = fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    /// Uses the password store of whoever runs it, so only on request
    #[test]
    #[ignore]
    fn password_store() {
        let folder = std::env::temp_dir().join(format!("binc-store-{}", std::process::id()));
        check(
            &Store::new(Some(folder.clone()), true),
            "test of binc-login",
        );
        // Nothing was written to files
        assert!(!folder.exists());
    }
}
