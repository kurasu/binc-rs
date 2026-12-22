//! What is stored on this computer for a document on a server: a copy of the document, and in another file the
//! changes that the server doesn't have yet. Those files belong to this program, and are not part of the format.

use crate::file::{OpenFile, lock, replace};
use binc::document::Document;
use binc::place::Place;
use binc::readwrite::{ReadExt, WriteExt};
use binc::replica::{Draft, Replica};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const MAGIC: &[u8; 8] = b"bincpend";
/// Version 1 had no person
const VERSION: u64 = 3;
const HASH_SIZE: usize = 32;

/// The changes that the server doesn't have yet, and what the client has to remember about its connections
pub(crate) struct Pending {
    pub url: String,
    pub session: Uuid,
    pub connections: u64,
    /// Who made the changes, see `Token::person`
    pub person: String,
    pub drafts: Vec<Draft>,
}

impl Pending {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        let mut write = || {
            let w = &mut bytes;
            w.write_varint(VERSION)?;
            w.write_str(&self.url)?;
            w.write_bytes(self.session.as_bytes())?;
            w.write_varint(self.connections)?;
            w.write_str(&self.person)?;
            w.write_length(self.drafts.len())?;
            for draft in &self.drafts {
                w.write_bytes(&draft.encode())?;
                w.write_length(draft.places.len())?;
                for place in &draft.places {
                    w.write_varint(place.number())?;
                }
                // 0 means that a position in an array is wrong
                w.write_length(draft.known.map_or(0, |known| known + 1))?;
            }
            io::Result::Ok(())
        };
        write().expect("writing to memory can't fail");
        let hash = Sha256::digest(&bytes);
        bytes.extend(hash);
        bytes
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Pending> {
        let invalid = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text);
        let split = bytes.len().checked_sub(HASH_SIZE);
        let (contents, hash) = bytes.split_at(split.ok_or(invalid("too short"))?);
        if Sha256::digest(contents)[..] != *hash {
            return Err(invalid("the file is damaged"));
        }
        let r = &mut contents
            .strip_prefix(MAGIC)
            .ok_or(invalid("another file"))?;
        let version = r.read_varint()?;
        if !(1..=VERSION).contains(&version) {
            return Err(invalid("from another version"));
        }
        let url = r.read_string()?;
        let session = Uuid::from_slice(&r.read_bytes()?).map_err(io::Error::other)?;
        let connections = r.read_varint()?;
        let person = match version {
            1 => String::new(),
            _ => r.read_string()?,
        };
        let mut drafts = vec![];
        for _ in 0..r.read_length()? {
            let transaction = r.read_bytes()?;
            let mut places = vec![];
            for _ in 0..r.read_length()? {
                places.push(Place::from_number(r.read_varint()?));
            }
            let known = match version {
                // There were no arrays
                1 | 2 => Some(0),
                _ => r.read_length()?.checked_sub(1),
            };
            drafts.push(Draft::decode(&transaction, places, known)?);
        }
        Ok(Pending {
            url,
            session,
            connections,
            person,
            drafts,
        })
    }
}

/// The files for one document. No other program uses them at the same time.
pub(crate) struct Cache {
    /// The path without an extension
    path: PathBuf,
    document: Option<OpenFile>,
    saved_revision: usize,
    saved_pending: Vec<u8>,
    _lock: File,
}

/// What was stored
pub(crate) struct Stored {
    pub cache: Cache,
    pub document: Document,
    pub pending: Option<Pending>,
    /// Where the file with the pending changes is now, if it could not be read
    pub damaged: Option<PathBuf>,
}

impl Cache {
    /// Open the files for a document. Fails with `ResourceBusy` if another program has it open.
    pub fn open(folder: &Path, url: &str) -> io::Result<Stored> {
        fs::create_dir_all(folder)?;
        let name = Sha256::digest(url);
        let name: String = name[..16].iter().map(|b| format!("{b:02x}")).collect();
        let path = fs::canonicalize(folder)?.join(name);
        let file = File::create(path.with_extension("lock"))?;
        lock(&file).map_err(|_| io::Error::from(io::ErrorKind::ResourceBusy))?;
        let mut cache = Cache {
            path,
            document: None,
            saved_revision: 0,
            saved_pending: vec![],
            _lock: file,
        };

        let mut damaged = None;
        let path = cache.pending_path();
        let pending = match fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
            Ok(bytes) => match Pending::decode(&bytes) {
                Ok(pending) if pending.url == url => {
                    cache.saved_pending = bytes;
                    Some(pending)
                }
                _ => {
                    // It may have changes that are nowhere else
                    let time = std::time::SystemTime::UNIX_EPOCH.elapsed();
                    let seconds = time.map_or(0, |t| t.as_secs());
                    let new = path.with_extension(format!("damaged-{seconds}"));
                    fs::rename(&path, &new)?;
                    damaged = Some(new);
                    None
                }
            },
        };

        // If this can't be used, the document comes from the server again
        let mut document = Document::default();
        if let Ok((file, stored, None)) = OpenFile::open(cache.document_path()) {
            cache.saved_revision = stored.num_operations();
            cache.document = Some(file);
            document = stored;
        }
        Ok(Stored {
            cache,
            document,
            pending,
            damaged,
        })
    }

    fn pending_path(&self) -> PathBuf {
        self.path.with_extension("pending")
    }

    fn document_path(&self) -> PathBuf {
        self.path.with_extension("binc")
    }

    /// The pending changes have to be saved before a document that has some of them. Otherwise those would be
    /// sent again after a crash, and be stored twice.
    pub fn save_pending(&mut self, pending: &Pending) -> io::Result<()> {
        let bytes = pending.encode();
        if bytes != self.saved_pending {
            replace(&self.pending_path(), &bytes, None)?;
            self.saved_pending = bytes;
        }
        Ok(())
    }

    pub fn needs_document(&self, replica: &Replica) -> bool {
        replica.revision() != self.saved_revision
    }

    /// Call `save_pending` before, with what is pending at the same time or later
    pub fn save_document(&mut self, bytes: &[u8], revision: usize) -> io::Result<()> {
        let saved = match &mut self.document {
            Some(file) => file.save(bytes).is_ok(),
            None => false,
        };
        if !saved {
            self.document = None;
            let file = OpenFile::create(self.document_path(), bytes);
            self.document = Some(file.map_err(io::Error::other)?);
        }
        self.saved_revision = revision;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::node_id::NodeId;

    #[test]
    fn pending_changes_survive() {
        let mut replica = Replica::new(Uuid::from_u128(1));
        replica
            .transact(|tx| {
                let first = tx.add_node("a", NodeId::ROOT_NODE)?;
                tx.add_node("b", NodeId::ROOT_NODE)?;
                tx.set_string(first, "c", "text")
            })
            .unwrap();
        replica
            .transact(|tx| tx.insert_node("a", NodeId::ROOT_NODE, 1))
            .unwrap();
        let pending = Pending {
            url: "binc://host/a".to_string(),
            session: Uuid::from_u128(2),
            connections: 3,
            person: "id".to_string(),
            drafts: replica.drafts().cloned().collect(),
        };
        let bytes = pending.encode();
        let decoded = Pending::decode(&bytes).unwrap();
        assert_eq!(decoded.encode(), bytes);
        assert_eq!((decoded.connections, decoded.person.as_str()), (3, "id"));

        // The first version had no person, and no revision after each transaction
        let mut old = bytes[..bytes.len() - HASH_SIZE].to_vec();
        old.pop();
        let last = pending.drafts[1].encode();
        let position = old.windows(last.len()).position(|w| w == last);
        // The size of the transaction is before it
        old.remove(position.unwrap() - 2);
        old[MAGIC.len()] = 1;
        let position = old.windows(3).position(|w| w == b"\x02id").unwrap();
        old.drain(position..position + 3);
        old.extend(Sha256::digest(&old));
        let old = Pending::decode(&old).unwrap();
        assert_eq!((old.person.as_str(), old.drafts.len()), ("", 2));

        let mut resumed = Replica::resume(Uuid::from_u128(4), Document::default(), decoded.drafts);
        let names = |r: &Replica| format!("{:?}", r.nodes().nodes().collect::<Vec<_>>());
        assert_eq!(names(&resumed), names(&replica));
        // New aliases are different from the old ones
        let add = |r: &mut Replica| {
            r.transact(|tx| tx.add_node("d", NodeId::ROOT_NODE))
                .unwrap()
        };
        assert_eq!(add(&mut resumed), add(&mut replica));

        for i in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[i] ^= 1;
            assert!(Pending::decode(&damaged).is_err());
            assert!(Pending::decode(&bytes[..i]).is_err());
        }
    }
}
