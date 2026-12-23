//! Renaming, deleting and restoring documents and folders on a server (SP18)

use binc_repo::DocumentUrl;
#[cfg(not(target_arch = "wasm32"))]
pub use target::Target;

/// Where something goes: an address, or a path that begins at the folder where it is, or with a slash at the top one.
/// A slash at the end means that it keeps its name.
pub fn destination(from: &DocumentUrl, to: &str) -> Result<DocumentUrl, String> {
    let (folder, name) = from.path.rsplit_once('/').unwrap_or(("", &from.path));
    let mut url = match to.contains("://") {
        true => DocumentUrl::parse(to).map_err(|e| e.to_string())?,
        false => DocumentUrl {
            path: match to.starts_with('/') {
                true => to.to_string(),
                false => format!("{folder}/{to}"),
            },
            ..from.clone()
        },
    };
    if url.path.is_empty() || url.path.ends_with('/') {
        url.path += name;
    }
    let mut path: Vec<&str> = vec![];
    for part in url.path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop().ok_or("this is outside of the server")?;
            }
            part => path.push(part),
        }
    }
    url.path = path.join("/");
    Ok(url)
}

/// Web pages can't wait for a server, so they use the async functions of `Repo` and `DocHandle`
#[cfg(not(target_arch = "wasm32"))]
mod target {
    use super::destination;
    use binc_repo::{DocHandle, DocumentUrl, Error, Location, Relocated, Repo, is_in_trash};
    use uuid::Uuid;

    /// What is going to be renamed, deleted or put back
    #[derive(Clone)]
    pub struct Target {
        pub url: DocumentUrl,
        /// The `binc.id`, so that nothing happens to another document that has the address by then
        id: Option<Uuid>,
        /// If it is open. Then it can also be put back if it is gone.
        doc: Option<DocHandle>,
    }

    impl Target {
        pub fn new(url: DocumentUrl, id: Option<Uuid>) -> Target {
            Target { url, id, doc: None }
        }

        /// `None` if it isn't on a server
        pub fn open(doc: &DocHandle) -> Option<Target> {
            let Location::Server { url, .. } = doc.location() else {
                return None;
            };
            Some(Target {
                url: DocumentUrl::parse(&url).ok()?,
                id: doc.view().id(),
                doc: Some(doc.clone()),
            })
        }

        pub fn name(&self) -> String {
            let old = self.url.without_trash().path;
            old.rsplit('/').next().unwrap_or_default().to_string()
        }

        /// Where it is, or was before it was deleted, as `destination` reads it
        pub fn path(&self) -> String {
            format!("/{}", self.url.without_trash().path)
        }

        /// Whether it is in the trash
        pub fn is_deleted(&self) -> bool {
            is_in_trash(&self.url.path)
        }

        /// Whether it was deleted, and can be put back
        pub fn can_restore(&self) -> bool {
            self.is_deleted() || self.doc.as_ref().is_some_and(DocHandle::is_gone)
        }

        /// Where it goes when somebody types this. `None` if it is there already.
        pub fn destination(&self, typed: &str) -> Result<Option<DocumentUrl>, String> {
            let to = destination(&self.url.without_trash(), typed.trim())?;
            Ok(Some(to).filter(|to| *to != self.url || self.can_restore()))
        }

        /// Move it, or put it back. Waits for the server.
        pub fn move_to(&self, repo: &Repo, to: &DocumentUrl) -> Result<Relocated, Error> {
            let (old, new) = (self.url.to_string(), to.to_string());
            match (&self.doc, self.id) {
                (Some(doc), _) if doc.is_gone() => {
                    doc.restore(Some(&new)).map(|()| Relocated::default())
                }
                (_, Some(id)) => repo.move_document(&old, id, &new),
                _ => {
                    let result = repo.move_to(&old, None, &new);
                    result.map(|()| Relocated::default())
                }
            }
        }

        /// Put it into the trash. If it is there already, it is removed for good. Waits for the server.
        pub fn delete(&self, repo: &Repo) -> Result<(), Error> {
            repo.delete(&self.url.to_string(), self.id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations() {
        let from = DocumentUrl::parse("binc://host/a/b.binc").unwrap();
        for (to, expected) in [
            ("c.binc", "a/c.binc"),
            ("c/", "a/c/b.binc"),
            ("../c.binc", "c.binc"),
            ("/", "b.binc"),
            ("/x/./y.binc", "x/y.binc"),
            ("binc://host/z.binc", "z.binc"),
            ("binc://host/z/", "z/b.binc"),
            ("binc://host", "b.binc"),
        ] {
            assert_eq!(destination(&from, to).unwrap().path, expected, "{to}");
        }
        assert!(destination(&from, "../../c.binc").is_err());
        let target = Target::new(from, None);
        assert_eq!(target.destination("b.binc"), Ok(None));
        let url = DocumentUrl::parse("binc://host/.trash/20270102T030405Z/a/b.binc").unwrap();
        let target = Target::new(url, None);
        assert_eq!(
            (target.name(), target.path()),
            ("b.binc".into(), "/a/b.binc".into())
        );
        let to = target.destination(&target.path()).unwrap().unwrap();
        assert_eq!(to.path, "a/b.binc");
    }
}
