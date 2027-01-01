//! Who may do what in a folder on a server (SP27)

use crate::handle::{DocHandle, Repo, parse_url};
use crate::{Error, Event};
use binc_protocol::rights::{RIGHTS, Right, Rights};
use std::time::{Duration, Instant};

/// How long to wait for the server
const PATIENCE: Duration = Duration::from_secs(20);

impl Repo {
    /// The document with the rights of a folder. It doesn't have to exist. An application can also show and edit it like any other.
    pub fn rights_address(&self, folder: &str) -> Result<String, Error> {
        let mut url = parse_url(folder)?;
        url.path = match url.path.trim_end_matches('/') {
            "" => RIGHTS.to_string(),
            path => format!("{path}/{RIGHTS}"),
        };
        Ok(url.to_string())
    }

    fn open_rights(&self, folder: &str) -> Result<Option<DocHandle>, Error> {
        let doc = self.open(self.rights_address(folder)?)?;
        match doc.wait(PATIENCE) {
            Ok(()) => Ok(Some(doc)),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The rights of a folder on a server, or `None` if it has none of its own, or if this person may not see it. Then those of
    /// the folder above count.
    pub fn rights(&self, folder: &str) -> Result<Option<Rights>, Error> {
        let doc = self.open_rights(folder)?;
        Ok(doc.map(|doc| Rights::read(doc.view().nodes())))
    }

    /// Change who may do what in a folder on a server. If it isn't there yet, it is made, and then nobody else can look into it
    /// before.
    ///
    /// Fails with `NoRight` if this person may not decide that, and with `Server` if the server doesn't accept it, such as when
    /// nobody could change the rights any more.
    pub fn set_rights(&self, folder: &str, rights: &Rights) -> Result<(), Error> {
        let Some(doc) = self.open_rights(folder)? else {
            let document = rights.to_document()?;
            let mut bytes = vec![];
            document.write(&mut bytes)?;
            return self
                .open_bytes(&bytes)?
                .upload(&self.rights_address(folder)?);
        };
        // The server tells this right after it has opened the document. Older ones don't open it.
        let start = Instant::now();
        while doc.right().is_none() && start.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(5));
        }
        if doc.right() != Some(Right::Manage) {
            let text = "you may not decide who can use this folder";
            return Err(Error::NoRight(text.to_string()));
        }
        let events = doc.subscribe();
        doc.transact(|tx| rights.write(tx))?;
        doc.wait(PATIENCE)?;
        let mut rejected = events.try_iter().filter_map(|event| match event {
            Event::Rejected { reason } => Some(reason),
            _ => None,
        });
        rejected
            .next()
            .map_or(Ok(()), |reason| Err(Error::Server(reason)))
    }
}
