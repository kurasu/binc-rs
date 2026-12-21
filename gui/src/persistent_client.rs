use binc::client::Client;
use binc::document::Document;
use binc::network_protocol::{NetworkRequest, NetworkResponse};
use std::io;

pub struct PersistentClient {
    pub client: Client,
    current_pos: u64,
    path: String,
}

impl PersistentClient {
    pub fn connect_to_document(url: &str) -> io::Result<(PersistentClient, Document)> {
        if let Some((host, path)) = url.split_once('/') {
            if let Ok(mut client) = Client::new(host) {
                if let Ok(repo) = client
                    .request(NetworkRequest::GetFileData {
                        from: 0,
                        path: path.to_string(),
                    })?
                    .as_journal()
                {
                    let mut document = Document::new(repo)?;
                    document.mark_synced();
                    Ok((
                        PersistentClient {
                            client,
                            current_pos: document.num_operations() as u64,
                            path: path.to_string(),
                        },
                        document,
                    ))
                } else {
                    Err(io::Error::other("Failed to get file data"))
                }
            } else {
                Err(io::Error::other("Failed to connect to host"))
            }
        } else {
            Err(io::Error::other("Invalid URL"))
        }
    }

    /// Send the changes that were made here, or get those that others made
    pub fn sync(&mut self, document: &mut Document) -> io::Result<()> {
        if document.num_operations() as u64 > self.current_pos {
            self.commit_changes(document)
        } else {
            self.check_for_updates(document)
        }
    }

    fn check_for_updates(&mut self, document: &mut Document) -> io::Result<()> {
        if let Ok(response) = self.client.request(NetworkRequest::GetFileData {
            path: self.path.clone(),
            from: self.current_pos,
        }) {
            match response {
                NetworkResponse::GetFileData { from, to, data } => {
                    if from != self.current_pos {
                        return Err(io::Error::other("Revision mismatch"));
                    }
                    if to > from {
                        document.append_operations(&data)?;
                        self.current_pos = to;
                    }

                    Ok(())
                }
                _ => Err(io::Error::other("Invalid response")),
            }
        } else {
            Err(io::Error::other("Failed to get file data"))
        }
    }

    fn commit_changes(&mut self, document: &mut Document) -> io::Result<()> {
        let from = self.current_pos;
        let to = document.num_operations() as u64;

        if to > from {
            // Later edits must not replace what is sent now
            document.mark_synced();
            let mut data = vec![];
            document
                .journal
                .write_operations(from as usize..to as usize, &mut data)?;
            let response = self.client.request(NetworkRequest::AppendFile {
                from,
                to,
                path: self.path.clone(),
                data,
            })?;
            match response {
                NetworkResponse::AppendFile { result } => match result {
                    Ok(()) => {
                        self.current_pos = to;
                    }
                    Err(e) => return Err(io::Error::other(e)),
                },
                _ => return Err(io::Error::other("Invalid response")),
            }
        }

        Ok(())
    }
}
