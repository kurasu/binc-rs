//! What each command does. `main.rs` has their arguments.

pub mod edit;
pub mod files;
pub mod login;
pub mod moving;
pub mod read;
pub mod sources;
pub mod transfer;
pub mod watch;

use crate::address::is_url;
use crate::output::{Failure, Kind, Output, Result};
use binc_login::Logins;
use binc_repo::{DocHandle, Notice, Repo};
use std::time::{Duration, Instant};

/// How long to wait for a server
pub const PATIENCE: Duration = Duration::from_secs(30);
/// How long to wait for another program that has the file open, which can be the same command in a script
const FILE_PATIENCE: Duration = Duration::from_secs(3);
const STEP: Duration = Duration::from_millis(20);

/// What all commands need
pub struct Context {
    pub repo: Repo,
    pub logins: Logins,
    pub out: Output,
}

impl Context {
    /// Open a document as far as possible, and print a warning if there is a problem with it
    pub fn open(&self, document: &str) -> Result<DocHandle> {
        let at = |e: binc_repo::Error| Failure::from(e).at(document);
        let doc = self.repo.open(document).map_err(at)?;
        doc.wait(PATIENCE).map_err(at)?;
        if let Some(notice) = doc.notice()
            // Whether it can be written doesn't matter here
            && !matches!(notice, Notice::InUse | Notice::ReadOnly)
        {
            self.out.note(&format!("Warning: {notice}"));
        }
        Ok(doc)
    }

    /// Open a document that is going to be changed
    pub fn open_to_edit(&self, document: &str) -> Result<DocHandle> {
        if is_url(document) {
            return self.open(document);
        }
        let end = Instant::now() + FILE_PATIENCE;
        loop {
            let doc = self.repo.open(document);
            let doc = doc.map_err(|e| Failure::from(e).at(document))?;
            let notice = doc.notice();
            if notice.is_none() && doc.can_save() {
                return Ok(doc);
            }
            let (kind, reason) = match notice {
                // Saving would drop everything from there on. That is usually only what a crash has left, but with a
                // damaged length it can be much more, and nobody looks at it here.
                Some(Notice::Torn) => {
                    let text = "the end of it is incomplete or damaged. The repair command makes a file without that";
                    (Kind::Damaged, text.to_string())
                }
                Some(Notice::InUse) if Instant::now() < end => {
                    drop(doc);
                    std::thread::sleep(STEP);
                    continue;
                }
                Some(Notice::InUse) => (Kind::InUse, "it is open in another program".to_string()),
                Some(Notice::Damaged(problem)) => (Kind::Damaged, problem.to_string()),
                Some(Notice::Converted) => {
                    let text = "it is from an earlier version. The repair command makes a file that can be changed";
                    (Kind::Damaged, text.to_string())
                }
                _ => (Kind::Failed, "it can't be written".to_string()),
            };
            return Err(Failure::new(kind, reason).at(document));
        }
    }

    /// Who the changes are from
    pub fn user(&self, document: &str) -> String {
        let name = is_url(document).then(|| self.logins.name(document));
        name.flatten().unwrap_or_else(whoami::username)
    }
}
