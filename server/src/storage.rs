//! The documents of a server, as files in a directory

use crate::Input;
use binc::summary::Summaries;
use binc_protocol::directory;
use binc_protocol::message::Entry;
use binc_protocol::server::{ListRequest, Storage};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::runtime::Handle;
use tokio::sync::mpsc::WeakSender;

const LOCK_FILE: &str = ".binc-server.lock";
const TEMPORARY_FILE: &str = ".binc-server.tmp";

/// Only one server at a time can use a directory. Other programs can read the files. If one changes a file
/// while a client has it open, then the next change by a client fails, and the clients get the file again.
pub struct FileStorage {
    root: PathBuf,
    /// Locked as long as this exists
    _lock: File,
    /// The sizes of files when they were last read or written
    sizes: HashMap<String, u64>,
    /// The files that were changed since the last `sync`
    changed: HashMap<String, Changed>,
    /// The directories in which files were replaced since then
    directories: HashSet<PathBuf>,
    lists: Lists,
    /// Makes lists in the background
    background: Option<Background>,
}

/// Finds out what is in directories
#[derive(Clone)]
struct Lists {
    root: PathBuf,
    known: Arc<Summaries>,
}

/// Where lists are made, so that the engine doesn't wait for a large directory
struct Background {
    runtime: Handle,
    /// The engine ends when nobody else can send anything
    inputs: WeakSender<Input>,
    /// The number of lists that are being made
    running: Arc<AtomicUsize>,
}

/// If there are more, the engine makes them itself, and so everybody who asks has to wait
const MAX_LISTS: usize = 8;

impl Lists {
    fn make(&self, list: &ListRequest) -> io::Result<Vec<Entry>> {
        let path = match list.path.as_str() {
            "" => self.root.clone(),
            path => existing(&self.root, path)?,
        };
        // Links can't be opened either
        directory::list(&path, list.details, false, &self.known)
    }
}

/// It stays locked until it is synced
struct Changed {
    file: File,
    /// The size up to which it was synced
    synced: u64,
}

/// How many files are synced at the same time. The disk can often do it for several at once.
const SYNC_THREADS: usize = 16;

fn lock(file: &File, text: &str) -> io::Result<()> {
    match file.try_lock() {
        Err(TryLockError::WouldBlock) => Err(io::Error::new(ErrorKind::ResourceBusy, text)),
        // Not every file system has locks
        Err(TryLockError::Error(_)) | Ok(()) => Ok(()),
    }
}

/// Make sure that new names in a directory survive a crash
fn sync_directory(path: &Path) -> io::Result<()> {
    if cfg!(unix) {
        File::open(path)?.sync_all()?;
    }
    Ok(())
}

fn is_hidden(path: &str) -> bool {
    path.split('/').any(|name| name.starts_with('.'))
}

/// The path of something that exists. The name has to be exactly that on the disk, even if the file system
/// also finds it by others. So there are no two names for one file, which would be two documents for the
/// server. It also means that there are no links, which could lead out of the directory.
fn existing(root: &Path, path: &str) -> io::Result<PathBuf> {
    let full = root.join(path);
    if is_hidden(path) || fs::canonicalize(&full)?.as_os_str() != full.as_os_str() {
        return Err(ErrorKind::NotFound.into());
    }
    Ok(full)
}

impl FileStorage {
    pub fn new(root: &Path) -> io::Result<FileStorage> {
        let root = fs::canonicalize(root)?;
        let file = File::create(root.join(LOCK_FILE))?;
        lock(&file, "another server uses this directory")?;
        // From a server that was stopped while it made a file
        let _ = fs::remove_file(root.join(TEMPORARY_FILE));
        let lists = Lists {
            root: root.clone(),
            known: Arc::default(),
        };
        Ok(FileStorage {
            root,
            _lock: file,
            sizes: HashMap::new(),
            changed: HashMap::new(),
            directories: HashSet::new(),
            lists,
            background: None,
        })
    }

    /// Make lists in the background from now on, and send them to the engine
    pub(crate) fn list_in_background(&mut self, runtime: Handle, inputs: WeakSender<Input>) {
        self.background = Some(Background {
            runtime,
            inputs,
            running: Arc::default(),
        });
    }

    fn existing(&self, path: &str) -> io::Result<PathBuf> {
        existing(&self.root, path)
    }

    /// Write a file completely before it gets its name. Whether the name survives a crash is up to `sync_directory`.
    fn write_new(
        &self,
        full: &Path,
        data: &[u8],
        permissions: Option<Permissions>,
    ) -> io::Result<()> {
        let temporary = self.root.join(TEMPORARY_FILE);
        let result = File::create(&temporary).and_then(|mut file| {
            if let Some(permissions) = permissions {
                file.set_permissions(permissions)?;
            }
            file.write_all(data)?;
            file.sync_all()?;
            fs::rename(&temporary, full)
        });
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    /// A file that is about to be changed, and its size. It is locked until the next `sync`.
    fn changed(&mut self, path: &str) -> io::Result<(&mut File, u64)> {
        if !self.changed.contains_key(path) {
            let file = OpenOptions::new().append(true).open(self.existing(path)?)?;
            lock(&file, "another program uses the file")?;
            let synced = file.metadata()?.len();
            let changed = Changed { file, synced };
            self.changed.insert(path.to_string(), changed);
        }
        let file = &mut self.changed.get_mut(path).expect("just added").file;
        let size = file.metadata()?.len();
        if self.sizes.get(path) != Some(&size) {
            return Err(io::Error::other("another program has changed the file"));
        }
        Ok((file, size))
    }

    fn make_directories(&self, path: &str) -> io::Result<PathBuf> {
        let mut full = self.root.clone();
        let mut names = String::new();
        for name in path.split('/').filter(|name| !name.is_empty()) {
            if !names.is_empty() {
                names.push('/');
            }
            names.push_str(name);
            match fs::create_dir(full.join(name)) {
                Ok(()) => sync_directory(&full)?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            full = self.existing(&names)?;
        }
        Ok(full)
    }
}

impl Storage for FileStorage {
    fn list(&mut self, list: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        if let Some(background) = &self.background
            && background.running.load(Ordering::Relaxed) < MAX_LISTS
        {
            let running = background.running.clone();
            running.fetch_add(1, Ordering::Relaxed);
            let (lists, list) = (self.lists.clone(), list.clone());
            let inputs = background.inputs.clone();
            background.runtime.spawn_blocking(move || {
                let result = lists.make(&list);
                running.fetch_sub(1, Ordering::Relaxed);
                if let Some(inputs) = inputs.upgrade() {
                    let _ = inputs.blocking_send(Input::Listed(list, result));
                }
            });
            return None;
        }
        Some(self.lists.make(list))
    }

    fn create(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        if is_hidden(path) || (cfg!(windows) && path.contains([':', '*', '?', '"', '<', '>', '|']))
        {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "this name is not allowed",
            ));
        }
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        let directory = self.make_directories(directory)?;
        let full = directory.join(name);
        if fs::symlink_metadata(&full).is_ok() {
            return Err(ErrorKind::AlreadyExists.into());
        }

        self.write_new(&full, data, None)?;
        sync_directory(&directory)?;
        self.sizes.insert(path.to_string(), data.len() as u64);
        Ok(())
    }

    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        let full = self.existing(path)?;
        if !fs::metadata(&full)?.is_file() {
            return Err(ErrorKind::NotFound.into());
        }
        let data = fs::read(full)?;
        self.sizes.insert(path.to_string(), data.len() as u64);
        Ok(data)
    }

    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let (file, size) = self.changed(path)?;
        file.write_all(data)?;
        self.sizes
            .insert(path.to_string(), size + data.len() as u64);
        Ok(())
    }

    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let full = self.existing(path)?;
        let permissions = self.changed(path)?.0.metadata()?.permissions();
        self.write_new(&full, data, Some(permissions))?;
        // What was added to the old file is also in the new one, which is on the disk already, but not its name
        self.changed.remove(path);
        let directory = full.parent().expect("it is in the root").to_path_buf();
        self.directories.insert(directory);
        self.sizes.insert(path.to_string(), data.len() as u64);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        // They stay in the list if this fails, because the old files could come back after a crash
        for directory in &self.directories {
            sync_directory(directory)?;
        }
        self.directories.clear();
        let changed: Vec<Changed> = self.changed.drain().map(|(_, c)| c).collect();
        let sync = |part: &[Changed]| {
            let results = part.iter().map(|c| c.file.sync_data());
            results
                .collect::<Vec<_>>()
                .into_iter()
                .collect::<io::Result<()>>()
        };
        let part = changed.len().div_ceil(SYNC_THREADS).max(1);
        let mut parts = changed.chunks(part);
        let first = parts.next().unwrap_or_default();
        let result = std::thread::scope(|scope| {
            let others: Vec<_> = parts.map(|p| scope.spawn(move || sync(p))).collect();
            let first = sync(first);
            let others = others.into_iter().map(|t| {
                let result = t.join();
                result.unwrap_or_else(|_| Err(io::Error::other("a thread has panicked")))
            });
            others.fold(first, |all, one| all.and(one))
        });
        if result.is_err() {
            // Nobody was told about these changes, so it is best if they didn't happen. If this fails as well,
            // the clients find out which are in the file.
            for Changed { file, synced } in &changed {
                let _ = file.set_len(*synced);
            }
        }
        result
    }

    fn truncate(&mut self, path: &str, length: u64) -> io::Result<()> {
        let file = match self.changed.remove(path) {
            Some(changed) => changed.file,
            None => {
                let file = OpenOptions::new().write(true).open(self.existing(path)?)?;
                lock(&file, "another program uses the file")?;
                file
            }
        };
        file.set_len(length)?;
        file.sync_all()?;
        self.sizes.insert(path.to_string(), length);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc_protocol::message::Details;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let name = format!("binc-storage-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn kind<T>(result: io::Result<T>) -> ErrorKind {
        result.map(|_| ()).unwrap_err().kind()
    }

    fn list(storage: &mut FileStorage, path: &str) -> io::Result<Vec<Entry>> {
        let request = ListRequest::new(path, Details::ALL);
        storage.list(&request).expect("not in the background")
    }

    #[test]
    fn files() {
        let folder = Folder::new("files");
        let mut storage = FileStorage::new(&folder.0).unwrap();
        storage.create("a/b/c", b"12").unwrap();
        assert_eq!(kind(storage.create("a/b/c", b"")), ErrorKind::AlreadyExists);
        assert_eq!(kind(storage.create("a/b", b"")), ErrorKind::AlreadyExists);
        storage.append("a/b/c", b"345").unwrap();
        storage.truncate("a/b/c", 4).unwrap();
        storage.append("a/b/c", b"6").unwrap();
        assert_eq!(storage.read("a/b/c").unwrap(), b"12346");
        let names = |storage: &mut FileStorage, path| -> Vec<_> {
            let entries = list(storage, path).unwrap().into_iter();
            entries.map(|e| (e.name, e.is_directory)).collect()
        };
        assert_eq!(names(&mut storage, ""), [("a".to_string(), true)]);
        assert_eq!(names(&mut storage, "a/b"), [("c".to_string(), false)]);
        assert_eq!(kind(storage.read("a/b")), ErrorKind::NotFound);
        assert_eq!(kind(storage.read("a/x")), ErrorKind::NotFound);

        // Someone else writes to the file
        fs::write(folder.0.join("a/b/c"), b"other contents").unwrap();
        assert!(storage.append("a/b/c", b"7").is_err());
        assert_eq!(storage.read("a/b/c").unwrap(), b"other contents");
        storage.append("a/b/c", b"7").unwrap();
        // It is locked until then
        storage.sync().unwrap();
        let file = File::open(folder.0.join("a/b/c")).unwrap();
        file.lock().unwrap();
        assert_eq!(kind(storage.append("a/b/c", b"8")), ErrorKind::ResourceBusy);
    }

    #[test]
    fn replace() {
        let folder = Folder::new("replace");
        let mut storage = FileStorage::new(&folder.0).unwrap();
        storage.create("a/b", b"12").unwrap();
        storage.append("a/b", b"3").unwrap();
        storage.replace("a/b", b"new").unwrap();
        storage.append("a/b", b"4").unwrap();
        storage.sync().unwrap();
        assert!(storage.directories.is_empty() && storage.changed.is_empty());
        assert_eq!(fs::read(folder.0.join("a/b")).unwrap(), b"new4");
        assert_eq!(kind(storage.replace("a/c", b"")), ErrorKind::NotFound);

        // Not if somebody else has changed it, or is about to
        fs::write(folder.0.join("a/b"), b"other contents").unwrap();
        assert!(storage.replace("a/b", b"").is_err());
        storage.read("a/b").unwrap();
        storage.sync().unwrap();
        let file = File::open(folder.0.join("a/b")).unwrap();
        file.lock().unwrap();
        assert_eq!(kind(storage.replace("a/b", b"")), ErrorKind::ResourceBusy);
        assert_eq!(storage.read("a/b").unwrap(), b"other contents");
        assert!(!folder.0.join(TEMPORARY_FILE).exists());
    }

    #[test]
    fn one_server_per_directory() {
        let folder = Folder::new("lock");
        let first = FileStorage::new(&folder.0).unwrap();
        assert_eq!(kind(FileStorage::new(&folder.0)), ErrorKind::ResourceBusy);
        drop(first);
        FileStorage::new(&folder.0).unwrap();
    }

    #[test]
    fn a_file_has_one_name() {
        let folder = Folder::new("names");
        let mut storage = FileStorage::new(&folder.0).unwrap();
        storage.create("Name", b"1").unwrap();
        // On a file system that doesn't distinguish these, they are still not the same
        assert_eq!(kind(storage.read("name")), ErrorKind::NotFound);
        assert_eq!(kind(storage.read(LOCK_FILE)), ErrorKind::NotFound);
        assert!(storage.create(".hidden/a", b"").is_err());
        assert!(list(&mut storage, ".hidden").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let outside = Folder::new("outside");
        fs::write(outside.0.join("secret"), b"1").unwrap();
        let folder = Folder::new("links");
        let mut storage = FileStorage::new(&folder.0).unwrap();
        symlink(&outside.0, folder.0.join("folder")).unwrap();
        symlink(outside.0.join("secret"), folder.0.join("file")).unwrap();
        symlink(outside.0.join("new"), folder.0.join("nowhere")).unwrap();
        assert!(list(&mut storage, "").unwrap().is_empty());
        assert!(list(&mut storage, "folder").is_err());
        assert!(storage.read("folder/secret").is_err());
        assert!(storage.read("file").is_err());
        assert!(storage.append("file", b"2").is_err());
        assert!(storage.create("folder/new", b"").is_err());
        assert!(storage.create("nowhere", b"").is_err());
        assert_eq!(fs::read_dir(&outside.0).unwrap().count(), 1);
        assert_eq!(fs::read(outside.0.join("secret")).unwrap(), b"1");
    }
}
