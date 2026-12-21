//! What an application uses to work with binc documents. It gets a [`DocHandle`] from a [`Repo`], reads with
//! [`DocHandle::view`], and edits with [`DocHandle::transact`], wherever the document is stored.
//!
//! ```
//! # fn main() -> Result<(), binc_repo::Error> {
//! use binc::node_id::NodeId;
//! use binc_repo::Repo;
//!
//! let repo = Repo::new();
//! let doc = repo.create();
//! let note = doc.transact(|tx| {
//!     let note = tx.add_node("note", NodeId::ROOT_NODE)?;
//!     tx.set_string(note, "title", "Buy milk")?;
//!     Ok(note)
//! })?;
//! assert_eq!(doc.view().string_attribute(note, "title"), Some("Buy milk"));
//!
//! # let folder = std::env::temp_dir().join(format!("binc-doc-{}", std::process::id()));
//! # std::fs::create_dir_all(&folder)?;
//! # let path = folder.join("todo.binc");
//! doc.save_as(&path)?;
//! assert_eq!(repo.open(&path)?.view().nodes().len(), 2);
//! # std::fs::remove_dir_all(&folder)?;
//! # Ok(())
//! # }
//! ```

mod file;
mod handle;
#[cfg(not(target_arch = "wasm32"))]
mod old_server;
mod view;

pub use handle::{DocHandle, Event, Location, Repo};
pub use view::View;

use binc::error::Problem;
use std::fmt::{Display, Formatter};
use std::io;

#[derive(Debug)]
pub enum Error {
    /// The document or the edit is invalid
    Document(binc::error::Error),
    Io(io::Error),
    /// There is no file to save to, or it must not be overwritten. See `DocHandle::notice`.
    NeedsPath,
    /// The file is open in another program or document
    InUse,
    /// Another program has changed the file since it was opened
    ChangedOnDisk,
    /// Documents on a server with the live sync protocol can't be opened yet
    ServerNotSupported,
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Document(e) => write!(f, "{e}"),
            Error::Io(e) => write!(f, "{e}"),
            Error::NeedsPath => write!(f, "the document has to be saved as a new file"),
            Error::InUse => write!(f, "the file is open in another program"),
            Error::ChangedOnDisk => write!(
                f,
                "another program has changed the file, so saving would lose those changes"
            ),
            Error::ServerNotSupported => {
                write!(f, "documents on a server can't be opened by address yet")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<binc::error::Error> for Error {
    fn from(e: binc::error::Error) -> Self {
        match e {
            binc::error::Error::Io(e) => Error::Io(e),
            e => Error::Document(e),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// Something about a file that the user should know after opening it
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// The last change was not completely saved, and has been left out
    Torn,
    /// Only a part of the file could be read, or its checksum is wrong
    Damaged(Problem),
    /// The file is from an earlier version, and has been converted
    Converted,
    /// The file is open in another program
    InUse,
    /// The file can't be written
    ReadOnly,
}

impl Notice {
    /// Whether the document can be saved to the same file. Otherwise something could get lost.
    pub fn can_overwrite(&self) -> bool {
        *self == Notice::Torn
    }
}

impl Display for Notice {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Notice::Torn => write!(
                f,
                "The last change in this file was not completely saved and has been left out."
            ),
            Notice::Damaged(problem) => write!(
                f,
                "This file has a problem: {problem}.\n\nYou see as much of it as could be read. Saving \
                 asks for a new file, so that nothing is lost."
            ),
            Notice::Converted => write!(
                f,
                "This file is from an earlier version and has been converted. Save it as a new file to \
                 keep the conversion."
            ),
            Notice::InUse => write!(
                f,
                "This file is open in another program. Saving asks for a new file."
            ),
            Notice::ReadOnly => {
                write!(f, "This file can't be written. Saving asks for a new file.")
            }
        }
    }
}
