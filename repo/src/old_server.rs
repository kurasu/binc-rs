//! Documents on a server with the old protocol. To be replaced by the live sync protocol.

use binc::client::Client;
use binc::document::Document;
use binc::network_protocol::{NetworkRequest, NetworkResponse};
use std::io;
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(5);

pub(crate) struct OldServer {
    client: Client,
    pub address: String,
    path: String,
    /// The number of operations that the server and the document have in common
    synced: u64,
    next: Instant,
    pub problem: Option<String>,
}

impl OldServer {
    /// The address has the form `host:port/path`
    pub fn open(address: &str) -> io::Result<(OldServer, Document)> {
        let invalid = || io::Error::other("the address must have the form host:port/path");
        let (host, path) = address.split_once('/').ok_or_else(invalid)?;
        let mut client = Client::new(host)?;
        let request = NetworkRequest::GetFileData {
            from: 0,
            path: path.to_string(),
        };
        let journal = client.request(request)?.as_journal()?;
        let mut document = Document::new(journal)?;
        document.mark_synced();
        let server = OldServer {
            client,
            address: address.to_string(),
            path: path.to_string(),
            synced: document.num_operations() as u64,
            next: Instant::now(),
            problem: None,
        };
        Ok((server, document))
    }

    /// The time until `sync` should be called, or `None` if it is due
    pub fn time_left(&self) -> Option<Duration> {
        self.next
            .checked_duration_since(Instant::now())
            .filter(|t| !t.is_zero())
    }

    pub fn has_unsent(&self, document: &Document) -> bool {
        document.num_operations() as u64 > self.synced
    }

    /// Send the changes that were made here, or get those that others made. Returns whether there were any.
    pub fn sync(&mut self, document: &mut Document) -> bool {
        self.next = Instant::now() + INTERVAL;
        let result = match self.has_unsent(document) {
            true => self.send(document).map(|()| false),
            false => self.receive(document),
        };
        self.problem = result.as_ref().err().map(|e| e.to_string());
        result.unwrap_or(false)
    }

    fn receive(&mut self, document: &mut Document) -> io::Result<bool> {
        let request = NetworkRequest::GetFileData {
            path: self.path.clone(),
            from: self.synced,
        };
        match self.client.request(request)? {
            NetworkResponse::GetFileData { from, .. } if from != self.synced => {
                Err(io::Error::other("the server has another document"))
            }
            NetworkResponse::GetFileData { from, to, data } => {
                if to > from {
                    document.append_operations(&data)?;
                    self.synced = to;
                }
                Ok(to > from)
            }
            _ => Err(io::Error::other("unexpected answer from the server")),
        }
    }

    fn send(&mut self, document: &mut Document) -> io::Result<()> {
        // Later edits must not replace what is sent now
        document.mark_synced();
        let (from, to) = (self.synced, document.num_operations() as u64);
        let mut data = vec![];
        document
            .journal
            .write_operations(from as usize..to as usize, &mut data)?;
        let request = NetworkRequest::AppendFile {
            from,
            to,
            path: self.path.clone(),
            data,
        };
        match self.client.request(request)? {
            NetworkResponse::AppendFile { result } => result.map_err(io::Error::other)?,
            _ => return Err(io::Error::other("unexpected answer from the server")),
        }
        self.synced = to;
        Ok(())
    }
}
