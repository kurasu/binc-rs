use binc::document::Document;
use binc::error::Problem;
use binc::network_protocol::RemotePath;
use std::fs::OpenOptions;
use std::io::Write;
use std::{fs, io};

pub struct Store {
    root_dir: String,
}

impl Store {
    pub fn new(root: &str) -> Store {
        Store {
            root_dir: root.to_string(),
        }
    }

    fn translate_path(&self, path: &str) -> String {
        self.root_dir.clone() + "/" + path
    }

    pub fn list_files(&self, path: String) -> io::Result<Vec<RemotePath>> {
        let entries = fs::read_dir(self.translate_path(&path))?;

        let filenames: Vec<RemotePath> = entries
            .filter_map(|entry| {
                entry.ok().and_then(|e| {
                    let name = e.file_name().into_string().ok();
                    if name.clone().unwrap().starts_with(".") {
                        None
                    } else if e.metadata().expect("must have metadata").is_dir() {
                        Some(RemotePath::Directory(name.unwrap()))
                    } else {
                        Some(RemotePath::File(name.unwrap()))
                    }
                })
            })
            .collect();

        Ok(filenames)
    }

    pub fn create_file(&self, path: String) -> io::Result<()> {
        let path = self.translate_path(&path);

        match OpenOptions::new().create_new(true).write(true).open(path) {
            Ok(mut f) => {
                let mut document = Document::default();
                document.get_or_assign_id()?;
                document.write(&mut f)
            }
            Err(e) => Err(e),
        }
    }

    /// Open a document. An incomplete change at the end of the file is left out, but any other problem
    /// is an error.
    fn open(&self, path: &str) -> io::Result<(Document, Option<Problem>)> {
        let loaded = Document::load(&mut fs::File::open(path)?)?;
        match loaded.problem {
            None | Some(Problem::Torn) => Ok((loaded.document, loaded.problem)),
            Some(problem) => Err(binc::error::Error::from(problem).into()),
        }
    }

    pub fn get_file_data(&self, from: u64, path: String) -> io::Result<(u64, u64, Vec<u8>)> {
        let (document, _) = self.open(&self.translate_path(&path))?;
        let to = document.num_operations() as u64;

        if from > to || !document.journal.is_boundary(from as usize) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Revision out of range",
            ));
        }

        let mut data = vec![];
        document
            .journal
            .write_operations(from as usize..to as usize, &mut data)?;
        Ok((from, to, data))
    }

    pub(crate) fn append_file(
        &self,
        from: u64,
        to: u64,
        path: &str,
        data: Vec<u8>,
    ) -> io::Result<()> {
        let invalid = |message: &str| Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        if from >= to {
            return invalid(&format!("No changes to append. {}..{}", from, to));
        }

        let fs_path = self.translate_path(path);
        let (mut document, problem) = self.open(&fs_path)?;
        if document.num_operations() as u64 != from {
            return invalid("Revision mismatch");
        }

        // Only store operations that are valid. Unknown ones can't be checked, and are stored as they are.
        let length = document.journal.file_length() as u64;
        document.append_operations(&data)?;
        if document.num_operations() as u64 != to {
            return invalid("Wrong number of operations");
        }

        let mut file = OpenOptions::new().append(true).open(fs_path)?;
        // The new server and applications lock the files that they write to
        file.try_lock()?;
        if problem.is_some() {
            file.set_len(length)?;
        }
        file.write_all(&data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::node_id::NodeId;
    use binc::operation::Operation;

    fn add_node(id: usize, index_in_parent: usize) -> Vec<u8> {
        let mut data = vec![];
        Operation::AddNode {
            id: NodeId::new(id),
            node_type: 0,
            parent: NodeId::ROOT_NODE,
            index_in_parent,
        }
        .write(&mut data)
        .unwrap();
        data
    }

    #[test]
    fn append_only_stores_valid_operations() {
        let dir = std::env::temp_dir().join(format!("binc-store-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.to_str().unwrap());
        store.create_file("a.binc".to_string()).unwrap();
        let size = |store: &Store| {
            let (_, to, data) = store.get_file_data(0, "a.binc".to_string()).unwrap();
            (to, data.len())
        };
        let (start, length) = size(&store);

        // An invalid index, the wrong count, and the wrong start
        for (from, to, data) in [
            (start, start + 1, add_node(1, 5)),
            (start, start + 2, add_node(1, 0)),
            (start + 1, start + 2, add_node(1, 0)),
        ] {
            assert!(store.append_file(from, to, "a.binc", data).is_err());
        }
        assert_eq!(size(&store), (start, length));

        // An operation that the server doesn't know (id 0x9f) is stored unchanged
        let unknown = [0x60, 2, 0xaa, 0xbb];
        store
            .append_file(start, start + 1, "a.binc", unknown.to_vec())
            .unwrap();
        let (_, _, data) = store.get_file_data(start, "a.binc".to_string()).unwrap();
        assert_eq!(data, unknown);
        let (start, length) = size(&store);

        // An incomplete operation is removed before more is added
        let path = dir.join("a.binc");
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&[0xfe, 4, 1]).unwrap();
        let node = add_node(1, 0);
        store
            .append_file(start, start + 1, "a.binc", node.clone())
            .unwrap();
        assert_eq!(size(&store), (start + 1, length + node.len()));

        fs::remove_dir_all(&dir).unwrap();
    }
}
