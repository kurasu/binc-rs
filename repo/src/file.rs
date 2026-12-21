//! Reading and writing document files

use crate::{Error, Notice};
use binc::document::Document;
use binc::error::Problem;
use binc::repair::repair;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// A file that a document was read from or saved to. It stays locked, so that only one program writes to it.
pub(crate) struct OpenFile {
    pub path: PathBuf,
    /// `None` if the file must not be written
    file: Option<File>,
    /// What the file contained when this program last read or wrote it
    contents: Contents,
}

#[derive(PartialEq, Eq)]
struct Contents {
    length: usize,
    hash: [u8; 32],
}

impl Contents {
    fn of(bytes: &[u8]) -> Contents {
        Contents {
            length: bytes.len(),
            hash: Sha256::digest(bytes).into(),
        }
    }
}

/// The path without links and `..`, also if the file doesn't exist yet
pub(crate) fn canonical(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            let folder = match path.parent() {
                Some(folder) if !folder.as_os_str().is_empty() => folder,
                _ => Path::new("."),
            };
            Ok(fs::canonicalize(folder)?.join(name))
        }
        result => result,
    }
}

pub(crate) fn lock(file: &File) -> Result<(), Error> {
    match file.try_lock() {
        Err(TryLockError::WouldBlock) => Err(Error::InUse),
        // Not every file system has locks
        Err(TryLockError::Error(_)) | Ok(()) => Ok(()),
    }
}

/// Read a document, and as much as possible of a damaged one
pub(crate) fn read(bytes: &[u8]) -> Result<(Document, Option<Notice>), Error> {
    let loaded = Document::load(&mut &bytes[..])?;
    let notice = match loaded.problem {
        None => None,
        Some(Problem::Torn) => Some(Notice::Torn),
        Some(problem) => {
            if matches!(problem, Problem::Invalid { .. })
                && let Ok(repaired) = repair(&mut &bytes[..])
            {
                return Ok((repaired.document, Some(Notice::Converted)));
            }
            Some(Notice::Damaged(problem))
        }
    };
    Ok((loaded.document, notice))
}

impl OpenFile {
    /// Read a file. The path must be canonical.
    pub fn open(path: PathBuf) -> Result<(OpenFile, Document, Option<Notice>), Error> {
        let mut access = None;
        let mut file = match OpenOptions::new().read(true).write(true).open(&path) {
            Ok(file) => match lock(&file) {
                Ok(()) => Some(file),
                Err(_) => {
                    access = Some(Notice::InUse);
                    None
                }
            },
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
                ) =>
            {
                access = Some(Notice::ReadOnly);
                None
            }
            Err(e) => return Err(e.into()),
        };
        // After locking, so that nobody is writing at the same time
        let bytes = match &mut file {
            Some(file) => read_contents(&path, file)?,
            None => fs::read(&path)?,
        };
        let (document, problem) = read(&bytes)?;
        // A file that can't be overwritten because of its contents is not kept from others
        let problem = problem.filter(|p| access.is_none() || *p != Notice::Torn);
        let notice = problem.or(access);
        let can_write = notice.as_ref().is_none_or(Notice::can_overwrite);
        let open = OpenFile {
            path,
            file: file.filter(|_| can_write),
            contents: Contents::of(&bytes),
        };
        Ok((open, document, notice))
    }

    /// Replace a file, or make a new one. The path must be canonical.
    pub fn create(path: PathBuf, bytes: &[u8]) -> Result<OpenFile, Error> {
        let old = match File::open(&path) {
            Ok(old) => {
                lock(&old)?;
                if old.metadata()?.permissions().readonly() {
                    return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
                }
                Some(old)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let file = replace(&path, bytes, old)?;
        Ok(OpenFile {
            path,
            file: Some(file),
            contents: Contents::of(bytes),
        })
    }

    pub fn can_write(&self) -> bool {
        self.file.is_some()
    }

    /// Save new contents. Usually they are the old ones with something added, and only that is written.
    pub fn save(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.file.is_none() {
            return Err(Error::NeedsPath);
        }
        self.lock_again()?;
        let file = self.file.as_mut().ok_or(Error::NeedsPath)?;
        let old = match read_contents(&self.path, file) {
            // It was deleted or moved. Keep the work.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return self.overwrite(bytes),
            result => result?,
        };
        if Contents::of(&old) != self.contents {
            return Err(Error::ChangedOnDisk);
        }
        if !bytes.starts_with(&old) {
            return self.overwrite(bytes);
        }
        if bytes.len() > old.len() {
            file.seek(SeekFrom::End(0))?;
            let result = file
                .write_all(&bytes[old.len()..])
                .and_then(|()| file.sync_data());
            if let Err(e) = result {
                // The disk may be full. Leave the file as it was.
                let _ = file.set_len(old.len() as u64);
                return Err(e.into());
            }
            self.contents = Contents::of(bytes);
        }
        Ok(())
    }

    /// Save new contents, whatever is in the file now
    pub fn overwrite(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.lock_again()?;
        let old = self.file.take();
        match replace(&self.path, bytes, old) {
            Ok(file) => {
                self.file = Some(file);
                self.contents = Contents::of(bytes);
                Ok(())
            }
            Err(e) => {
                // Nothing has changed, so go on with the old file
                let file = OpenOptions::new().read(true).write(true).open(&self.path);
                self.file = file.ok().filter(|f| lock(f).is_ok());
                Err(e.into())
            }
        }
    }

    /// If another program has replaced the file, then the lock is for the old one
    fn lock_again(&mut self) -> Result<(), Error> {
        #[cfg(unix)]
        if let Some(file) = &self.file {
            use std::os::unix::fs::MetadataExt;
            let id = |m: fs::Metadata| (m.dev(), m.ino());
            let current = match fs::metadata(&self.path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                result => id(result?),
            };
            if id(file.metadata()?) != current {
                let new = OpenOptions::new().read(true).write(true).open(&self.path)?;
                lock(&new)?;
                self.file = Some(new);
            }
        }
        Ok(())
    }
}

/// Read the file at the path, which is open. On Windows, only the one who locked it can read it.
fn read_contents(path: &Path, file: &mut File) -> io::Result<Vec<u8>> {
    if cfg!(windows) {
        let mut bytes = vec![];
        file.rewind()?;
        file.read_to_end(&mut bytes)?;
        return Ok(bytes);
    }
    fs::read(path)
}

/// Write a file next to the old one and then exchange them, so that there is a complete one at any time.
/// Returns the new file, which is locked.
pub(crate) fn replace(path: &Path, bytes: &[u8], old: Option<File>) -> io::Result<File> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let mut temporary = std::ffi::OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(temporary);

    // From an earlier process with the same id, which crashed
    let _ = fs::remove_file(&temporary);
    let write = || {
        let mut options = OpenOptions::new();
        let mut file = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        if let Some(old) = &old {
            file.set_permissions(old.metadata()?.permissions())?;
        }
        file.sync_all()?;
        let _ = file.try_lock();
        Ok(file)
    };
    let result = write().and_then(|file| {
        // Windows doesn't replace a file that is locked
        #[cfg_attr(target_arch = "wasm32", allow(clippy::drop_non_drop))]
        drop(old);
        fs::rename(&temporary, path)?;
        Ok(file)
    });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
