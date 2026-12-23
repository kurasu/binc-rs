//! Renaming, deleting and restoring documents and folders on a server (SP18)

use super::Context;
use crate::address::is_url;
use crate::output::{Color, Failure, Kind, Result};
use crate::text::safe;
use binc_repo::{
    Deleted, Details, DocumentUrl, Error, Kind as FileKind, Relocated, TRASH, is_in_trash,
};
use binc_view::changes::format_time;
use serde_json::json;
use uuid::Uuid;

/// The address of something on a server, without a slash at its end
fn parse(address: &str, instead: &str) -> Result<DocumentUrl> {
    if !is_url(address) {
        let text = format!("this is only for documents on a server. For files, use {instead}");
        return Err(Failure::usage(text).at(address));
    }
    let mut url = DocumentUrl::parse(address).map_err(|e| Failure::usage(e).at(address))?;
    url.path = url.path.trim_matches('/').to_string();
    Ok(url)
}

/// Where something goes: an address, or a path that begins at the folder where it is, or with a slash at the top one.
/// A slash at the end means that it keeps its name.
pub fn destination(from: &DocumentUrl, to: &str) -> Result<DocumentUrl> {
    let (folder, name) = from.path.rsplit_once('/').unwrap_or(("", &from.path));
    let mut url = match is_url(to) {
        true => DocumentUrl::parse(to).map_err(|e| Failure::usage(e).at(to))?,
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
                let outside = || Failure::usage("this is outside of the server").at(to);
                path.pop().ok_or_else(outside)?;
            }
            part => path.push(part),
        }
    }
    url.path = path.join("/");
    Ok(url)
}

impl Context {
    /// The id of a document. `None` if it has none, or is something else, or isn't there.
    fn look_up(&self, url: &DocumentUrl) -> Result<Option<Uuid>> {
        let (folder, name) = url.path.rsplit_once('/').unwrap_or(("", &url.path));
        let folder = DocumentUrl {
            path: folder.to_string(),
            ..url.clone()
        };
        let entries = match self.repo.list_with(folder.to_string(), Details::KIND) {
            Ok(entries) => entries,
            Err(Error::NotFound(_) | Error::Moved(_)) => return Ok(None),
            Err(e) => return Err(Failure::from(e).at(url)),
        };
        let entry = entries.into_iter().find(|entry| entry.name == name);
        Ok(entry.and_then(|entry| match entry.kind {
            Some(FileKind::Document { id, .. }) => id,
            _ => None,
        }))
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let from = parse(from, "mv")?;
        let to = destination(&from, to)?;
        self.move_to(&from, &to)
    }

    fn move_to(&self, from: &DocumentUrl, to: &DocumentUrl) -> Result<()> {
        // If it isn't there, the server may know where it is
        let id = self.look_up(from)?;
        let (old, new) = (from.to_string(), to.to_string());
        let result = match id {
            Some(id) => self.repo.move_document(&old, id, &new),
            None => {
                let result = self.repo.move_to(&old, None, &new);
                result.map(|()| Relocated::default())
            }
        };
        let Relocated { corrected, problem } = result.map_err(|e| Failure::from(e).at(from))?;
        if let Some(problem) = problem {
            let text = "Warning: the addresses of other documents in it could not be corrected";
            self.out.note(&format!("{text}: {problem}"));
        }
        if self.out.is_json {
            let json = json!({"address": new, "corrected_sources": corrected});
            return self.out.json(json);
        }
        self.out.line(safe(&new))
    }

    pub fn delete(&self, addresses: &[String], yes: bool) -> Result<()> {
        let urls = addresses.iter().map(|address| parse(address, "rm"));
        let urls = urls.collect::<Result<Vec<_>>>()?;
        if let Some(url) = urls.iter().find(|url| url.path.is_empty()) {
            return Err(Failure::usage("a whole server can't be deleted").at(url));
        }
        let forever: Vec<_> = urls.iter().filter(|url| is_in_trash(&url.path)).collect();
        if !forever.is_empty() && !yes {
            let what = match forever[..] {
                [url] if url.path == TRASH => format!("everything in the trash of {}", url.host),
                [url] => url.path.clone(),
                _ => format!("{} documents or folders in the trash", forever.len()),
            };
            let what = safe(&what);
            self.out
                .ask(&format!("Remove {what} for good? Nobody can undo this."))?;
        }
        for url in &urls {
            let id = match url.path == TRASH {
                true => None,
                false => self.look_up(url)?,
            };
            let result = self.repo.delete(&url.to_string(), id);
            result.map_err(|e| Failure::from(e).at(url))?;
            if self.out.is_json {
                let is_forever = is_in_trash(&url.path);
                let json = json!({"address": url.to_string(), "forever": is_forever});
                self.out.json(json)?;
            }
        }
        if forever.len() < urls.len() && !self.out.is_json {
            self.out
                .note("It is in the trash of the server. See binc trash and binc restore");
        }
        Ok(())
    }

    /// Put something back, which is given by its place in the trash, or by the one that it had
    pub fn restore(&self, address: &str, to: Option<&str>) -> Result<()> {
        let mut url = parse(address, "a backup")?;
        if !is_in_trash(&url.path) {
            let trash = self.repo.trash(&url.to_string());
            let trash = trash.map_err(|e| Failure::from(e).at(&url))?;
            // The newest is the first one. A folder is found by what is in it.
            let rest = |path: &str, folder: &str| {
                let rest = path.strip_prefix(folder)?;
                let is_there = rest.is_empty() || rest.starts_with('/');
                is_there.then(|| rest.to_string())
            };
            let found = trash.iter().find_map(|item| {
                let (old, now) = (item.url.without_trash().path, &item.url.path);
                if let Some(rest) = rest(&old, &url.path) {
                    return now.strip_suffix(&rest).map(str::to_string);
                }
                // Something in a folder that was deleted
                rest(&url.path, &old).map(|rest| format!("{now}{rest}"))
            });
            let missing = || {
                let text = "nothing with this address is in the trash";
                Failure::new(Kind::NotFound, text).at(&url)
            };
            url.path = found.ok_or_else(missing)?;
        }
        if Deleted::read(&url.path).is_none() {
            let text = "write what to put back, as the trash command prints it";
            return Err(Failure::usage(text).at(&url));
        }
        let old = url.without_trash();
        let to = match to {
            Some(to) => destination(&old, to)?,
            None => old,
        };
        self.move_to(&url, &to)
    }

    pub fn trash(&self, server: &str) -> Result<()> {
        let url = parse(server, "the trash of your computer")?;
        let trash = self.repo.trash(&url.to_string());
        for item in trash.map_err(|e| Failure::from(e).at(server))? {
            let old = item.url.without_trash();
            if self.out.is_json {
                let kind = match &item.entry.kind {
                    Some(FileKind::Document { document_type, .. }) => document_type.as_deref(),
                    _ => None,
                };
                self.out.json(json!({
                    "address": item.url.to_string(),
                    "old_address": old.to_string(),
                    "deleted": item.time,
                    "directory": item.entry.is_directory,
                    "type": kind,
                }))?;
                continue;
            }
            let time = item.time.and_then(format_time).unwrap_or_default();
            let name = match item.entry.is_directory {
                true => format!("{}/", self.out.color(Color::Cyan, &old.path)),
                false => safe(&old.path).into_owned(),
            };
            let place = self.out.dim(&item.url.to_string());
            self.out.line(format!("{time:20}  {name}  {place}"))?;
        }
        Ok(())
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
        assert!(parse("a.binc", "mv").is_err());
    }
}
