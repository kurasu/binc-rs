//! Renaming, deleting and restoring documents and folders on a server (SP18), and their rights (SP27)

use super::Context;
use crate::address::is_url;
use crate::output::{Color, Failure, Kind, Result};
use crate::text::safe;
use binc_repo::{
    Deleted, Details, DocumentUrl, Error, Kind as FileKind, Relocated, Right, TRASH, Who,
    is_in_trash,
};
use binc_view::changes::format_time;
use binc_view::moving;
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

fn destination(from: &DocumentUrl, to: &str) -> Result<DocumentUrl> {
    moving::destination(from, to).map_err(|e| Failure::usage(e).at(to))
}

/// Somebody in the rights of a folder, as they are typed and printed
fn who(text: &str) -> Who {
    match text.split_once(':') {
        Some(("person", name)) => Who::Person(name.trim().to_string()),
        Some(("group", name)) => Who::Group(name.trim().to_string()),
        _ if text == "everybody" => Who::Everybody,
        _ => Who::Person(text.to_string()),
    }
}

/// Such as `Ann Berg=write`. `None` takes the right away.
fn parse_right(text: &str) -> Result<(Who, Option<Right>)> {
    let invalid = || {
        let text =
            "write who may do what, such as \"Ann Berg=read\". There is read, write and manage";
        Failure::usage(text)
    };
    let (name, right) = text.rsplit_once('=').ok_or_else(invalid)?;
    let (name, right) = (name.trim(), right.trim());
    let right = match right {
        "" => None,
        right => Some(Right::from_name(right).ok_or_else(|| invalid().at(text))?),
    };
    match who(name) {
        Who::Person(name) | Who::Group(name) if name.is_empty() => Err(invalid().at(text)),
        who => Ok((who, right)),
    }
}

impl Context {
    pub fn rights(&self, folder: &str, changes: &[String]) -> Result<()> {
        let url = parse(folder, "the permissions of your computer")?;
        let changes = changes.iter().map(|text| parse_right(text));
        let changes = changes.collect::<Result<Vec<_>>>()?;
        let address = url.to_string();
        let failed = |e: Error| Failure::from(e).at(&url);
        let mut rights = self.repo.rights(&address).map_err(failed)?;
        if !changes.is_empty() {
            let mut new = rights.unwrap_or_default();
            for (who, right) in changes {
                new.0.retain(|(other, _)| *other != who);
                new.0.extend(right.map(|right| (who, right)));
            }
            self.repo.set_rights(&address, &new).map_err(failed)?;
            rights = Some(new);
        }
        if rights.is_none() {
            self.out
                .note("This folder has no rights of its own, so those of the folder above count");
        }
        for (who, right) in rights.unwrap_or_default().0 {
            let (kind, name) = match &who {
                Who::Person(name) => ("person", name.as_str()),
                Who::Group(name) => ("group", name.as_str()),
                Who::Everybody => ("everybody", ""),
            };
            if self.out.is_json {
                let json = json!({"who": kind, "name": name, "may": right.name()});
                self.out.json(json)?;
                continue;
            }
            let text = match &who {
                Who::Person(name) if self::who(name) == who => name.clone(),
                Who::Everybody => kind.to_string(),
                _ => format!("{kind}:{name}"),
            };
            self.out
                .line(format!("{:8}{}", right.name(), safe(&text)))?;
        }
        Ok(())
    }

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
