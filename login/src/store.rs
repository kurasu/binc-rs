//! Where programs keep refresh tokens: in files that only the user can read.
//!
//! They are encrypted with a key that is in the password store of the system. The key never changes, because macOS asks
//! the user before a program may read something there, and twice more before it may change it, while refresh tokens change
//! every hour. Without a password store, the files are not encrypted.

use crate::{Error, Login};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use binc_repo::LoginInfo;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;
use web_time::SystemTime;

/// What programs are called in the password store
const SERVICE: &str = "binc";
/// The extension of files with the address of a server that has a login
const SERVER: &str = "server";
/// The name of the key in the password store
const KEY: &str = "key for logins";
/// The extensions of files with a login that is encrypted, and one that isn't. There is only one of them.
const ENCRYPTED: &str = "login";
const PLAIN: &str = "json";
const NONCE_SIZE: usize = 24;

type Key = [u8; 32];

pub(crate) struct Store {
    /// Without it, nothing is stored
    folder: Option<PathBuf>,
    use_password_store: bool,
    /// Whether the password store hasn't answered yet. It may be asking the user for permission.
    pub is_waiting: AtomicBool,
    /// Once it is known, so that the user is asked only once
    key: Mutex<Option<Key>>,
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
            key: Mutex::default(),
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

    fn entry(&self, name: &str) -> Option<keyring::Entry> {
        let entry = self
            .use_password_store
            .then(|| keyring::Entry::new(SERVICE, name));
        entry.and_then(Result::ok)
    }

    /// Something from the password store. The error is `None` if it isn't there, or a reason why nobody can tell.
    fn read_entry(&self, name: &str) -> Result<String, Option<String>> {
        let entry = self.entry(name).ok_or(Some("there is none".to_string()))?;
        self.wait_for(|| entry.get_password()).map_err(|e| match e {
            keyring::Error::NoEntry => None,
            e => Some(e.to_string()),
        })
    }

    /// The key for all logins. `None` if there is none, or if the password store can't be used.
    fn key(&self, create: bool) -> Option<Key> {
        let mut known = self.key.lock().unwrap_or_else(|e| e.into_inner());
        if known.is_some() || !self.use_password_store {
            return *known;
        }
        // Two programs must not make different ones
        let _lock = self.lock(KEY);
        *known = match self.read_entry(KEY) {
            Ok(text) => {
                let key = BASE64_STANDARD.decode(text).ok();
                key.and_then(|key| key.try_into().ok())
            }
            Err(None) if create => {
                // Each UUID has 122 random bits
                let random = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
                let key: Key = Sha256::digest(random.map(Uuid::into_bytes).concat()).into();
                let text = BASE64_STANDARD.encode(key);
                let result = self.entry(KEY)?;
                let result = self.wait_for(|| result.set_password(&text));
                let result =
                    result.inspect_err(|e| log::info!("the password store can't be used: {e}"));
                result.ok().map(|()| key)
            }
            Err(None) => None,
            Err(Some(e)) => {
                // Not an error, because most servers can be used without a login
                log::warn!("the password store can't be read: {e}");
                None
            }
        };
        *known
    }

    /// The login, which has no access token
    pub fn load(&self, server: &str) -> Result<Option<Login>, Error> {
        let read = |extension: &str| match self.path(server, extension).map(fs::read) {
            Some(Ok(bytes)) => Ok(Some(bytes)),
            Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(local_error(e)),
            _ => Ok(None),
        };
        let text = if let Some(text) = read(PLAIN)? {
            Some(text)
        } else if let Some(bytes) = read(ENCRYPTED)? {
            self.key(false)
                .and_then(|key| decrypt(&key, server, &bytes))
        } else {
            // Older versions had the login itself there
            self.read_entry(server).ok().map(String::into_bytes)
        };
        let Some(text) = text else {
            return Ok(None);
        };
        // One that can't be read is as good as none
        let stored = serde_json::from_slice::<Stored>(&text).ok();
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
        let text = serde_json::to_vec(&stored).map_err(local_error)?;
        let encrypted = self.key(true).and_then(|key| encrypt(&key, server, &text));
        let (extension, other, bytes) = match encrypted {
            Some(bytes) => (ENCRYPTED, PLAIN, bytes),
            None => (PLAIN, ENCRYPTED, text),
        };
        let Some(path) = self.path(server, extension) else {
            return Ok(());
        };
        let has_file = |e: &str| self.path(server, e).is_some_and(|p| p.exists());
        let is_first = !has_file(extension) && !has_file(other);
        write_private(&path, &bytes).map_err(local_error)?;
        if is_first && let Some(entry) = self.entry(server) {
            // One of an older version, which is not needed any more
            let _ = self.wait_for(|| entry.delete_credential());
        }
        self.remove(server, other)
    }

    fn remove(&self, server: &str, extension: &str) -> Result<(), Error> {
        match self.path(server, extension).map(fs::remove_file) {
            Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(local_error(e)),
            _ => Ok(()),
        }
    }

    /// The key stays, because other logins need it
    pub fn delete(&self, server: &str) -> Result<(), Error> {
        for extension in [PLAIN, ENCRYPTED, SERVER] {
            self.remove(server, extension)?;
        }
        // From older versions
        match self.entry(server).map(|e| e.delete_credential()) {
            None | Some(Ok(()) | Err(keyring::Error::NoEntry)) => Ok(()),
            Some(Err(e)) => Err(local_error(e)),
        }
    }
}

/// The server is a part of it, so that nobody can give a login to another server by renaming a file
fn encrypt(key: &Key, server: &str, text: &[u8]) -> Option<Vec<u8>> {
    let random = [Uuid::new_v4(), Uuid::new_v4()].map(Uuid::into_bytes);
    let random = Sha256::digest(random.concat());
    let nonce: [u8; NONCE_SIZE] = random[..NONCE_SIZE].try_into().ok()?;
    let payload = Payload {
        msg: text,
        aad: server.as_bytes(),
    };
    let cipher = XChaCha20Poly1305::new(&(*key).into());
    let encrypted = cipher.encrypt(&XNonce::from(nonce), payload).ok()?;
    Some([&nonce[..], &encrypted].concat())
}

fn decrypt(key: &Key, server: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let (nonce, encrypted) = bytes.split_first_chunk::<NONCE_SIZE>()?;
    let payload = Payload {
        msg: encrypted,
        aad: server.as_bytes(),
    };
    let cipher = XChaCha20Poly1305::new(&(*key).into());
    cipher.decrypt(&XNonce::from(*nonce), payload).ok()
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

    #[test]
    fn encrypted_files() {
        let folder = std::env::temp_dir().join(format!("binc-encrypted-{}", std::process::id()));
        let store = Store::new(Some(folder.clone()), false);
        // As if it came from the password store
        *store.key.lock().unwrap() = Some([7; 32]);
        check(&store, "server");
        store.save("server", &login(Some("token-one"))).unwrap();
        let path = store.path("server", ENCRYPTED).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!store.path("server", PLAIN).unwrap().exists());
        let find = |text: &[u8]| bytes.windows(text.len()).any(|w| w == text);
        assert!(!find(b"token-one") && !find(b"example.com"));
        // For another server, with another key, or when it is damaged, it is as good as none
        assert!(decrypt(&[7; 32], "server", &bytes).is_some());
        assert!(decrypt(&[7; 32], "other", &bytes).is_none());
        assert!(decrypt(&[8; 32], "server", &bytes).is_none());
        fs::write(path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(store.load("server").unwrap().is_none());
        for length in [0, 10, NONCE_SIZE] {
            assert!(decrypt(&[7; 32], "server", &bytes[..length]).is_none());
        }
        // Without the password store, it takes the place of the other one
        *store.key.lock().unwrap() = None;
        store.save("server", &login(Some("x"))).unwrap();
        assert!(!store.path("server", ENCRYPTED).unwrap().exists());
        assert!(store.load("server").unwrap().is_some());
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
        fs::remove_dir_all(folder).unwrap();
    }
}
