//! What an application uses to work with binc documents. It gets a [`DocHandle`] from a [`Repo`], reads with
//! [`DocHandle::view`], and edits with [`DocHandle::transact`], whether the document is a file or on a server.
//!
//! ```
//! # fn main() -> Result<(), binc_repo::Error> {
//! use binc_repo::prelude::*;
//!
//! let repo = Repo::new();
//! let doc = repo.create();
//! let note = doc.transact(|tx| tx.add(ROOT, NewNode::new("note").set("title", "Buy milk")))?;
//! assert_eq!(doc.view().node(note).unwrap().get("title"), Some("Buy milk"));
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

mod cache;
mod events;
mod file;
mod folder;
mod handle;
#[cfg(not(target_arch = "wasm32"))]
mod lists;
pub mod prelude;
mod remote;
#[cfg(not(target_arch = "wasm32"))]
mod rights;
mod sources;
#[cfg(target_arch = "wasm32")]
mod time;
mod timeline;
mod tokens;
#[cfg(not(target_arch = "wasm32"))]
mod trash;
mod view;

pub use binc_protocol::message::{Details, Entry, FileInfo, Kind, LoginInfo, Presence};
pub use binc_protocol::moves::{Deleted, TRASH, is_in_trash};
pub use binc_protocol::rights::{RIGHTS, RIGHTS_TYPE, Right, Rights, Who};
pub use binc_protocol::url::DocumentUrl;
pub use events::Event;
pub use folder::{Entries, FollowedFolder};
pub use handle::{DocHandle, History, Keep, Location, Relocated, Removed, Repo, Shown};
pub use remote::ServerStatus;
pub use sources::{SourceHandle, SourcePlace, SourceTarget, source_address};
pub use timeline::{LogEntry, Timeline};
pub use tokens::{Token, TokenFuture, Tokens};
#[cfg(not(target_arch = "wasm32"))]
pub use trash::Trashed;
pub use view::View;

use binc::error::Problem;
use std::fmt::{Display, Formatter};
use std::io;
use std::path::PathBuf;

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
    /// The address of a document on a server is invalid
    Address(String),
    /// The server refused something, for this reason
    Server(String),
    /// This person may read it, but not do that with it. See `DocHandle::right`.
    NoRight(String),
    /// There is no such document or directory on the server, or this person may not read it. This is what it said.
    NotFound(String),
    /// It is at this address on the server now, because somebody has moved or deleted it
    Moved(String),
    /// The server can't be reached, for this reason
    NoConnection(String),
    /// The server only lets people in who have logged in here
    LoginNeeded(Box<LoginInfo>),
    /// The document has not been received from the server yet, so it can't be edited or copied
    NotReceived,
    /// The user has to decide about changes first, see `DocHandle::unclear`
    Unclear,
    /// Only the server can remove the history of a document that it has
    OnlyServer,
    /// The user has to allow that this source is opened, because it is on another server, or outside of the folder of the
    /// document. See `Repo::allow_source`.
    SourceElsewhere {
        address: String,
        /// Then don't ask again
        was_refused: bool,
    },
    /// There is another document at the address of a source
    OtherDocument,
    /// The document can't be a source, because nothing tells which one it is
    NoId,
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
            Error::Address(text)
            | Error::Server(text)
            | Error::NoRight(text)
            | Error::NotFound(text)
            | Error::NoConnection(text) => write!(f, "{text}"),
            Error::Moved(url) => write!(f, "somebody has moved it, and it is {url} now"),
            Error::LoginNeeded(_) => write!(f, "you have to log in to use this server"),
            Error::NotReceived => {
                write!(f, "the document has not been received from the server yet")
            }
            Error::Unclear => write!(
                f,
                "nobody can tell whether the server has some changes that were made here"
            ),
            Error::SourceElsewhere {
                address,
                was_refused,
            } => match was_refused {
                true => write!(f, "{address} may not be opened from other documents"),
                false => write!(
                    f,
                    "{address} is somewhere else, so you have to allow opening it"
                ),
            },
            Error::OtherDocument => write!(f, "there is another document at the address now"),
            Error::NoId => write!(
                f,
                "the document has no binc.id, so others can't refer to it"
            ),
            Error::OnlyServer => {
                write!(f, "only the server can remove the history of this document")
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
    /// Only a part of the file could be read, or a checkpoint (SP12) does not match
    Damaged(Problem),
    /// The file is from an earlier version, and has been converted
    Converted,
    /// The file is open in another program
    InUse,
    /// The file can't be written
    ReadOnly,
    /// Changes that the server didn't have yet can't be read any more. The file with them is here now.
    DamagedChanges(PathBuf),
    /// Another program has the same document of a server open. Changes are only stored on this computer by that
    /// one, so those that are made here without a connection get lost at the end of this program.
    NotStored,
    /// Changes can't be stored on this computer, for this reason
    CantStore(String),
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
            Notice::DamagedChanges(path) => write!(
                f,
                "Changes that were made without a connection can't be read any more. The damaged file is {}.",
                path.display()
            ),
            Notice::NotStored => write!(
                f,
                "This document is open in another program. Changes that are made here without a connection are \
                 lost when this program is closed."
            ),
            Notice::CantStore(reason) => write!(
                f,
                "Changes can't be stored on this computer: {reason}. Keep the program open until they are on \
                 the server."
            ),
            Notice::ReadOnly => {
                write!(f, "This file can't be written. Saving asks for a new file.")
            }
        }
    }
}
