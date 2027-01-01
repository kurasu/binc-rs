//! The documents of a server, as files in a directory

use crate::Input;
use binc::summary::Summaries;
use binc_protocol::directory;
use binc_protocol::message::{Details, Entry};
use binc_protocol::moves::{Moves, TRASH, after_move, is_below, is_in_trash};
use binc_protocol::people::People;
use binc_protocol::rights::RIGHTS;
use binc_protocol::server::{ListRequest, Storage};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::runtime::Handle;
use tokio::sync::mpsc::WeakSender;

const LOCK_FILE: &str = ".binc-server.lock";
const TEMPORARY_FILE: &str = ".binc-server.tmp";
/// Has the moves in their order. In each line, there are the old path, a tab, and the new one.
const MOVES_FILE: &str = ".binc-server.moves";
/// Has the names of people who have logged in, in the order in which they got them. In each line, there are the name, a tab,
/// and the id that the person has at the provider.
const PEOPLE_FILE: &str = ".binc-server.people";
/// Is there if anybody has ever used rights on this server. It is empty.
const RIGHTS_USED_FILE: &str = ".binc-server.rights";
/// What was removed for good, until that is done
const REMOVED_DIRECTORY: &str = ".binc-server.removed";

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
    moves: Moves,
    moves_file: File,
    people: People,
    people_file: File,
    /// Until the server has asked for them
    rights: Vec<String>,
    /// How many moves there were when those that lead to nothing were forgotten
    checked_moves: usize,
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

/// The moves are only checked if there are more than twice this many
const MIN_MOVES: usize = 500;

/// Large directories take long. If this doesn't finish, the next start of the server goes on with it.
fn remove_in_background(path: PathBuf) {
    if fs::symlink_metadata(&path).is_ok() {
        std::thread::spawn(move || {
            if let Err(e) = fs::remove_dir_all(&path) {
                log::warn!("can't remove {}: {e}", path.display());
            }
        });
    }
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
        match list.below {
            true => directory::list_below(&path, list.details, &self.known),
            false => directory::list(&path, list.details, false, &self.known),
        }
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

/// Names that clients can't use. The trash and documents with rights are the only ones that start with a dot and that they can.
fn is_hidden(path: &str) -> bool {
    let path = match path.strip_suffix(RIGHTS) {
        Some("") => return false,
        Some(folder) => folder.strip_suffix('/').unwrap_or(path),
        None => path,
    };
    let path = match path.strip_prefix(TRASH) {
        Some("") => return false,
        Some(rest) => rest.strip_prefix('/').unwrap_or(path),
        None => path,
    };
    path.split('/').any(|name| name.starts_with('.'))
}

/// Names that mean something else on Windows, such as `a:b`, which is a hidden part of the file `a`, or that other
/// programs can't open there
fn is_special(path: &str) -> bool {
    let is_device = |name: &str| {
        let name = name.split('.').next().unwrap_or_default().trim_end();
        let name = name.to_ascii_uppercase();
        let number = name.strip_prefix("COM").or(name.strip_prefix("LPT"));
        matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || number.is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    path.contains([':', '*', '?', '"', '<', '>', '|'])
        || (path.split('/')).any(|name| name.ends_with(['.', ' ']) || is_device(name))
}

/// Whether somebody can have a file with this name
fn check_new(path: &str) -> io::Result<()> {
    if is_hidden(path) || (cfg!(windows) && is_special(path)) {
        let text = "this name is not allowed";
        return Err(io::Error::new(ErrorKind::PermissionDenied, text));
    }
    Ok(())
}

/// The moves from a file, and how much of it is right. The server may have been stopped while it wrote the last one.
fn read_moves(root: &Path, text: &str) -> (Moves, usize) {
    let mut moves = Moves::default();
    let length = text.rfind('\n').map_or(0, |end| end + 1);
    let mut lines: Vec<_> = text[..length].lines().collect();
    let mut length = length;
    // Or between that and the move itself
    if let Some((old, new)) = lines.last().and_then(|line| line.split_once('\t'))
        && fs::symlink_metadata(root.join(old)).is_ok()
        && fs::symlink_metadata(root.join(new)).is_err()
    {
        length -= lines.pop().map_or(0, str::len) + 1;
    }
    for (old, new) in lines.iter().filter_map(|line| line.split_once('\t')) {
        moves.add(old, new);
    }
    (moves, length)
}

/// The names from a file
fn read_people(text: &str) -> People {
    let mut people = People::default();
    for (name, id) in text.lines().filter_map(|line| line.split_once('\t')) {
        people.add(id, name);
    }
    people
}

/// The path of something that exists. The name has to be exactly that on the disk, even if the file system
/// also finds it by others. So there are no two names for one file, which would be two documents for the
/// server. It also means that there are no links, which could lead out of the directory.
fn existing(root: &Path, path: &str) -> io::Result<PathBuf> {
    let full = root.join(path);
    if is_hidden(path) || (cfg!(windows) && path.contains(':')) {
        return Err(ErrorKind::NotFound.into());
    }
    if fs::canonicalize(&full)?.as_os_str() != full.as_os_str() {
        return Err(ErrorKind::NotFound.into());
    }
    Ok(full)
}

/// All documents with rights below a directory. Links are not followed.
fn find_rights(root: &Path) -> io::Result<Vec<String>> {
    let mut found = vec![];
    let mut directories = vec![String::new()];
    while let Some(directory) = directories.pop() {
        let entries = match fs::read_dir(root.join(&directory)) {
            // Then clients can't look into it either
            Err(e) if !directory.is_empty() && e.kind() == ErrorKind::PermissionDenied => continue,
            result => result?,
        };
        for entry in entries {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let path = match directory.as_str() {
                "" => name,
                directory => format!("{directory}/{name}"),
            };
            if is_hidden(&path) {
                continue;
            }
            if entry.file_type()?.is_dir() {
                directories.push(path);
            } else if path == RIGHTS || path.ends_with(&format!("/{RIGHTS}")) {
                found.push(path);
            }
        }
    }
    Ok(found)
}

impl FileStorage {
    pub fn new(root: &Path) -> io::Result<FileStorage> {
        let root = fs::canonicalize(root)?;
        let file = File::create(root.join(LOCK_FILE))?;
        lock(&file, "another server uses this directory")?;
        // From a server that was stopped while it made a file
        let _ = fs::remove_file(root.join(TEMPORARY_FILE));
        remove_in_background(root.join(REMOVED_DIRECTORY));

        let mut options = OpenOptions::new();
        // Not `append`, because Windows doesn't let those who can only add shorten or lock a file
        let options = options.write(true).create(true).truncate(false);
        let people_file = options.open(root.join(PEOPLE_FILE))?;
        // The last name may not have been written completely. If others can't be read, the server doesn't start, or somebody
        // could get the name of somebody else.
        let mut names = fs::read(root.join(PEOPLE_FILE))?;
        names.truncate(
            names
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |end| end + 1),
        );
        let length = names.len();
        let people = read_people(&String::from_utf8(names).map_err(io::Error::other)?);
        people_file.set_len(length as u64)?;
        let moves_file = options.open(root.join(MOVES_FILE))?;
        let text = String::from_utf8_lossy(&fs::read(root.join(MOVES_FILE))?).into_owned();
        let (moves, length) = read_moves(&root, &text);
        moves_file.set_len(length as u64)?;
        let lists = Lists {
            root: root.clone(),
            known: Arc::default(),
        };
        let mut storage = FileStorage {
            root,
            _lock: file,
            sizes: HashMap::new(),
            changed: HashMap::new(),
            directories: HashSet::new(),
            moves,
            moves_file,
            people,
            people_file,
            rights: vec![],
            checked_moves: 0,
            lists,
            background: None,
        };
        storage.forget_moves()?;
        // Without them, everybody could read everything, so the server doesn't start
        storage.rights = find_rights(&storage.root)?;
        // The files that were made above keep their names after a crash
        sync_directory(&storage.root)?;
        Ok(storage)
    }

    /// Forget moves that lead to nothing any more, if there may be many of them
    fn forget_moves(&mut self) -> io::Result<()> {
        if self.moves.len() <= self.checked_moves * 2 {
            return Ok(());
        }
        let count = self.moves.len();
        let root = &self.root;
        self.moves
            .forget(|path| fs::symlink_metadata(root.join(path)).is_ok());
        self.checked_moves = self.moves.len().max(MIN_MOVES);
        if self.moves.len() == count {
            return Ok(());
        }
        let lines = self
            .moves
            .iter()
            .map(|(old, new)| format!("{old}\t{new}\n"));
        let text: String = lines.collect();
        self.write_new(&self.root.join(MOVES_FILE), text.as_bytes(), None)?;
        sync_directory(&self.root)?;
        let mut options = OpenOptions::new();
        self.moves_file = options.write(true).open(self.root.join(MOVES_FILE))?;
        Ok(())
    }

    /// Give a file or directory another name on the disk, and make sure that it keeps it after a crash
    fn rename_on_disk(&self, old: &Path, new: &Path) -> io::Result<()> {
        let parent = |path: &Path| path.parent().expect("it is in the root").to_path_buf();
        fs::rename(old, new)?;
        let result = sync_directory(&parent(new)).and_then(|()| sync_directory(&parent(old)));
        if result.is_err() {
            // Nobody knows which one it would have then
            let _ = fs::rename(new, old);
        }
        result
    }

    /// Remove directories of the trash that are empty, beginning with this one
    fn clean_trash(&self, directory: &Path) {
        let trash = self.root.join(TRASH);
        let mut directories = directory.ancestors();
        // This fails if there is something
        while let Some(directory) = directories.next().filter(|d| d.starts_with(&trash))
            && fs::remove_dir(directory).is_ok()
        {}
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
            // Not `append`, see `new`
            let mut options = OpenOptions::new();
            let options = options.read(true).write(true);
            let file = options.open(self.existing(path)?)?;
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

    /// Windows doesn't replace a file that is locked, or move a directory with an open one. So sync those that were
    /// changed there now, and close them.
    fn close(&mut self, path: &str) -> io::Result<()> {
        if cfg!(windows) {
            for (_, changed) in self.changed.iter().filter(|(p, _)| is_below(p, path)) {
                changed.file.sync_data()?;
            }
            self.changed.retain(|p, _| !is_below(p, path));
        }
        Ok(())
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
        check_new(path)?;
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
        let data = match self.changed.get_mut(path) {
            // On Windows, nothing else can read it while it is locked
            Some(Changed { file, .. }) if cfg!(windows) => {
                let mut data = vec![];
                file.rewind()?;
                file.read_to_end(&mut data)?;
                data
            }
            _ => fs::read(full)?,
        };
        self.sizes.insert(path.to_string(), data.len() as u64);
        Ok(data)
    }

    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let (file, size) = self.changed(path)?;
        file.seek(SeekFrom::End(0))?;
        file.write_all(data)?;
        self.sizes
            .insert(path.to_string(), size + data.len() as u64);
        Ok(())
    }

    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let full = self.existing(path)?;
        let permissions = self.changed(path)?.0.metadata()?.permissions();
        self.close(path)?;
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

    fn find(&mut self, path: &str, details: Details) -> io::Result<Option<Entry>> {
        let full = match self.existing(path) {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Ok(None);
            }
            result => result?,
        };
        let metadata = fs::metadata(&full)?;
        Ok(Some(directory::describe(
            full,
            metadata,
            details,
            &self.lists.known,
        )))
    }

    fn rename(&mut self, path: &str, new: &str) -> io::Result<()> {
        check_new(new)?;
        let old_full = self.existing(path)?;
        let (directory, name) = new.rsplit_once('/').unwrap_or(("", new));
        let new_full = self.make_directories(directory)?.join(name);
        // On a file system that doesn't distinguish them, only the case of the letters may be different
        if fs::symlink_metadata(&new_full).is_ok()
            && !fs::canonicalize(&new_full).is_ok_and(|found| found == old_full)
        {
            return Err(ErrorKind::AlreadyExists.into());
        }
        self.close(path)?;

        // If the server is stopped in between, `read_moves` finds out
        let length = self.moves_file.metadata()?.len();
        let line = format!("{path}\t{new}\n");
        let result = (self.moves_file.seek(SeekFrom::End(0)))
            .and_then(|_| self.moves_file.write_all(line.as_bytes()))
            .and_then(|()| self.moves_file.sync_data())
            .and_then(|()| self.rename_on_disk(&old_full, &new_full));
        if result.is_err() {
            let _ = self.moves_file.set_len(length);
            return result;
        }
        self.moves.add(path, new);
        if is_in_trash(path) {
            self.clean_trash(old_full.parent().expect("it is in the root"));
        }
        // Those that have not been synced are still open
        let below = |p: &String| after_move(p, path, new);
        let sizes = std::mem::take(&mut self.sizes).into_iter();
        self.sizes = sizes.map(|(p, s)| (below(&p).unwrap_or(p), s)).collect();
        let changed = std::mem::take(&mut self.changed).into_iter();
        self.changed = changed.map(|(p, c)| (below(&p).unwrap_or(p), c)).collect();
        // Files may have been replaced in one that has another name now, and that name has been synced
        let old_directories = std::mem::take(&mut self.directories).into_iter();
        let moved = |d: PathBuf| match d.strip_prefix(&old_full) {
            Ok(rest) if rest.as_os_str().is_empty() => new_full.clone(),
            Ok(rest) => new_full.join(rest),
            Err(_) => d,
        };
        self.directories = old_directories.map(moved).collect();
        self.forget_moves()
            .unwrap_or_else(|e| log::warn!("can't write the list of moves again: {e}"));
        Ok(())
    }

    fn remove(&mut self, path: &str) -> io::Result<()> {
        let full = self.existing(path)?;
        self.close(path)?;
        // Out of the way first, which is fast also for a large directory
        let removed = self.root.join(REMOVED_DIRECTORY);
        fs::create_dir_all(&removed)?;
        let mut names = (0..).map(|n: u64| removed.join(n.to_string()));
        let target = names.find(|name| fs::symlink_metadata(name).is_err());
        let target = target.expect("there is always another number");
        self.rename_on_disk(&full, &target)?;
        remove_in_background(target);
        self.clean_trash(full.parent().expect("it is in the root"));
        self.sizes.retain(|p, _| !is_below(p, path));
        self.changed.retain(|p, _| !is_below(p, path));
        self.directories.retain(|d| !d.starts_with(&full));
        Ok(())
    }

    fn moves(&self) -> &Moves {
        &self.moves
    }

    fn trash(&mut self) -> io::Result<Vec<String>> {
        let request = ListRequest::new(TRASH, Details::NONE);
        match self.lists.make(&request) {
            Ok(entries) => Ok(entries.into_iter().map(|e| e.name).collect()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    fn people(&self) -> &People {
        &self.people
    }

    fn add_name(&mut self, id: &str, name: &str) -> io::Result<()> {
        if [id, name].iter().any(|t| t.contains(char::is_control)) {
            let text = "a name or an id with control characters";
            return Err(io::Error::new(ErrorKind::InvalidInput, text));
        }
        let length = self.people_file.metadata()?.len();
        let result = (self.people_file.seek(SeekFrom::End(0)))
            .and_then(|_| (self.people_file).write_all(format!("{name}\t{id}\n").as_bytes()))
            .and_then(|()| self.people_file.sync_data());
        match result {
            Ok(()) => self.people.add(id, name),
            Err(_) => _ = self.people_file.set_len(length),
        }
        result
    }

    fn rights(&mut self) -> Vec<String> {
        std::mem::take(&mut self.rights)
    }

    fn had_rights(&self) -> bool {
        self.root.join(RIGHTS_USED_FILE).exists()
    }

    fn note_rights(&mut self) -> io::Result<()> {
        File::create(self.root.join(RIGHTS_USED_FILE))?;
        sync_directory(&self.root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn names() {
        let folder = Folder::new("people");
        let mut storage = FileStorage::new(&folder.0).unwrap();
        storage.add_name("id 1", "Ann").unwrap();
        storage.add_name("id 2", "Ben").unwrap();
        assert!(storage.add_name("id\n3", "Cem").is_err());
        assert!(storage.add_name("id 3", "Cem\tid 1").is_err());
        drop(storage);
        // The server was stopped while it wrote a name
        let path = folder.0.join(PEOPLE_FILE);
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, "Ann\tid 1\nBen\tid 2\n");
        fs::write(&path, format!("{text}Ce")).unwrap();
        let mut storage = FileStorage::new(&folder.0).unwrap();
        storage.add_name("id 3", "Cem").unwrap();
        drop(storage);
        let storage = FileStorage::new(&folder.0).unwrap();
        let owners = ["Ann", "Ben", "Cem", "Ce"].map(|name| storage.people().owner(name));
        assert_eq!(owners, [Some("id 1"), Some("id 2"), Some("id 3"), None]);
        drop(storage);

        // A letter that was not written completely
        fs::write(&path, b"Ann\tid 1\nZo\xc3").unwrap();
        let storage = FileStorage::new(&folder.0).unwrap();
        assert_eq!(storage.people().owner("Ann"), Some("id 1"));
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

        storage.sync().unwrap();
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
        drop(file);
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

    #[test]
    fn names_on_windows() {
        for name in ["a:b", "a/b?", "nul", "a/CON.binc", "com1", "a.", "a /b"] {
            assert!(is_special(name), "{name}");
        }
        for name in ["a/b", "null.binc", "console", "com.binc", "com10", "a.b c"] {
            assert!(!is_special(name), "{name}");
        }
    }

    #[test]
    fn moves() {
        let folder = Folder::new("moves");
        let mut storage = FileStorage::new(&folder.0).unwrap();
        storage.create("a/b", b"12").unwrap();
        storage.create("other", b"1").unwrap();
        storage.append("a/b", b"3").unwrap();
        storage.rename("a/b", "a/c/d").unwrap();
        // It can still be changed before and after that is synced
        storage.append("a/c/d", b"4").unwrap();
        storage.sync().unwrap();
        storage.replace("a/c/d", b"new").unwrap();
        storage.rename("a", "x/y").unwrap();
        storage.append("x/y/c/d", b"5").unwrap();
        storage.sync().unwrap();
        assert_eq!(storage.read("x/y/c/d").unwrap(), b"new5");
        assert!(storage.moves().find("a/b").contains(&"x/y/c/d".to_string()));

        let renamed = |storage: &mut FileStorage, old, new| kind(storage.rename(old, new));
        let s = &mut storage;
        assert_eq!(renamed(s, "x/y/c/d", "other"), ErrorKind::AlreadyExists);
        assert_eq!(renamed(s, "x", "other"), ErrorKind::AlreadyExists);
        assert_eq!(renamed(s, "a", "b"), ErrorKind::NotFound);
        assert_eq!(renamed(s, "other", ".b"), ErrorKind::PermissionDenied);
        assert_eq!(renamed(s, LOCK_FILE, "b"), ErrorKind::NotFound);
        // Also where these are the same name
        storage.rename("other", "Other").unwrap();
        assert_eq!(kind(storage.read("other")), ErrorKind::NotFound);
        assert_eq!(storage.read("Other").unwrap(), b"1");

        storage.rename("Other", ".trash/1/Other").unwrap();
        assert_eq!(storage.trash().unwrap(), ["1"]);
        assert!(
            !list(&mut storage, "")
                .unwrap()
                .iter()
                .any(|e| e.name == TRASH)
        );
        assert_eq!(list(&mut storage, ".trash/1").unwrap()[0].name, "Other");
        assert!(matches!(storage.find(".trash/1", Details::KIND), Ok(Some(e)) if e.is_directory));
        assert!(matches!(
            storage.find(".trash/1/Other", Details::KIND),
            Ok(Some(e)) if e.kind == Some(binc_protocol::message::Kind::Other)
        ));
        assert!(matches!(storage.find("Other/x", Details::KIND), Ok(None)));

        // They are still known after the server was stopped, also while it wrote another one
        let file = folder.0.join(MOVES_FILE);
        let text = fs::read_to_string(&file).unwrap();
        for end in ["", "x\tz\n", "x\tz", "\u{1F600}"] {
            drop(storage);
            fs::write(&file, format!("{text}{end}")).unwrap();
            storage = FileStorage::new(&folder.0).unwrap();
            assert_eq!(storage.moves().find("other"), [".trash/1/Other"]);
            assert!(storage.moves().find("a/b").contains(&"x/y/c/d".to_string()));
            assert!(storage.moves().find("x").is_empty());
            storage.rename("x", "z").unwrap();
            assert!(storage.moves().find("a/b").contains(&"z/y/c/d".to_string()));
            storage.rename("z", "x").unwrap();
        }

        storage.rename(".trash/1/Other", "Other").unwrap();
        assert!(!folder.0.join(TRASH).exists());
        storage.rename("x", ".trash/2/x").unwrap();
        storage.read(".trash/2/x/y/c/d").unwrap();
        storage.append(".trash/2/x/y/c/d", b"6").unwrap();
        storage.remove(".trash/2/x").unwrap();
        assert!(!folder.0.join(TRASH).exists());
        assert!(storage.trash().unwrap().is_empty());
        storage.sync().unwrap();
        // Moves of what is gone are not kept for ever
        drop(storage);
        let storage = FileStorage::new(&folder.0).unwrap();
        assert!(storage.moves().find("a/b").is_empty());
        assert_eq!(storage.moves().find("other"), ["Other"]);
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
