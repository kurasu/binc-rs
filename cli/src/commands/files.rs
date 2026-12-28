//! Making, copying and looking after documents

use super::Context;
use super::read::file_name;
use crate::address::{Address, is_url};
use crate::output::{Failure, Kind, Result};
use crate::text::safe;
use crate::values::now;
use binc::document::Document;
use binc::error::Problem;
use binc::node_id::NodeId;
use binc::repair::{repair, rescue};
use binc_repo::{DocHandle, DocumentUrl, Keep};
use serde_json::json;
use std::fs::{File, OpenOptions};
use std::path::Path;

fn size(bytes: usize) -> String {
    match bytes {
        0..10_000 => format!("{bytes} bytes"),
        10_000..10_000_000 => format!("{} kB", bytes / 1000),
        _ => format!("{} MB", bytes / 1_000_000),
    }
}

/// Give a new document an id, by which it can be found when it is moved
pub fn set_new_id(doc: &DocHandle) -> std::result::Result<(), binc_repo::Error> {
    let id = Document::default().get_or_assign_id()?.to_string();
    doc.transact(|tx| tx.set_string(NodeId::ROOT_NODE, Document::ID_ATTRIBUTE, &id))
}

/// How much history stays
pub enum KeepOption {
    /// In milliseconds
    Age(u64),
    /// Since the snapshot with this name
    Since(String),
}

impl Context {
    /// Put a document in a new file or on a server. It is never written over something else.
    fn store(&self, doc: &DocHandle, to: &str) -> Result<()> {
        if is_url(to) {
            doc.upload(to).map_err(|e| Failure::from(e).at(to))?;
        } else if Path::new(to).exists() {
            let text = "there is already something with this name";
            return Err(Failure::new(Kind::Exists, text).at(to));
        } else {
            doc.save_as(to).map_err(|e| Failure::from(e).at(to))?;
        }
        if self.out.is_json {
            self.out.json(json!({"document": to}))?;
        }
        Ok(())
    }

    pub fn create(&self, document: &str, document_type: Option<&str>) -> Result<()> {
        let doc = self.repo.create();
        set_new_id(&doc)?;
        if let Some(kind) = document_type {
            doc.transact(|tx| tx.set_string(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE, kind))?;
        }
        self.store(&doc, document)
    }

    pub fn copy(&self, from: &str, to: &str) -> Result<()> {
        let from = Address::parse_document(from)?;
        let is_folder = to.ends_with('/') || (!is_url(to) && Path::new(to).is_dir());
        let to = match file_name(&from).filter(|_| is_folder) {
            Some(name) if is_url(to) && !is_url(&from) => {
                // The name of a file can have characters that an address can't
                let mut url = DocumentUrl::parse(to).map_err(Failure::usage)?;
                url.path = format!("{}{name}", url.path);
                url.to_string()
            }
            Some(name) if !is_url(to) && is_url(&from) => {
                let url = DocumentUrl::parse(&from).map_err(Failure::usage)?;
                let name = url.path.rsplit('/').next().map_or(name, str::to_string);
                format!("{}/{name}", to.trim_end_matches('/'))
            }
            Some(name) => format!("{}/{name}", to.trim_end_matches('/')),
            None => to.to_string(),
        };
        self.store(&self.open(&from)?, &to)
    }

    pub fn compact(&self, path: &str, keep: KeepOption, yes: bool) -> Result<()> {
        if is_url(path) {
            let text = format!("{}, see binc-server --help", binc_repo::Error::OnlyServer);
            return Err(Failure::new(Kind::Refused, text));
        }
        let doc = self.open_to_edit(path)?;
        let keep = match keep {
            KeepOption::Since(name) => {
                let snapshots = doc.snapshots();
                let snapshot = snapshots.iter().rfind(|s| s.info.message == name);
                let range = snapshot.and_then(|s| s.range.as_ref());
                let missing = || {
                    let text = format!("there is no snapshot with the name “{name}”");
                    Failure::new(Kind::NotFound, text)
                };
                Keep::After(range.ok_or_else(missing)?.end)
            }
            KeepOption::Age(0) => Keep::Nothing,
            KeepOption::Age(age) => Keep::Since(now().saturating_sub(age)),
        };
        let Some(result) = doc.compact(keep)? else {
            return match self.out.is_json {
                true => self.out.json(json!({"removed": 0})),
                false => self.out.line("There is nothing to remove"),
            };
        };
        let text = format!(
            "This removes {} of {} changes and versions from the history. The file has {} now, and will have {}.",
            result.removed,
            result.removed + result.kept,
            size(result.old_size),
            size(result.new_size)
        );
        match self.out.is_json {
            true => self.out.note(&text),
            false => self.out.line(text)?,
        }
        if !yes {
            self.out.ask("Nobody can undo this. Go on?")?;
        }
        doc.save()?;
        match self.out.is_json {
            true => self.out.json(json!({
                "removed": result.removed,
                "kept": result.kept,
                "old_size": result.old_size,
                "new_size": result.new_size,
            })),
            false => self.out.line("Done"),
        }
    }

    pub fn repair(&self, path: &str, output: &str) -> Result<()> {
        let at = |path: &str, e| Failure::from(e).at(path);
        let mut file = File::open(path).map_err(|e| at(path, e))?;
        let repaired = rescue(&mut file).map_err(|e| Failure::from(e).at(path))?;
        // Never overwrites a file
        let file = OpenOptions::new().write(true).create_new(true).open(output);
        repaired
            .document
            .write(&mut file.map_err(|e| at(output, e))?)?;
        let changes: Vec<_> = repaired.changes.iter().map(ToString::to_string).collect();
        if self.out.is_json {
            return self
                .out
                .json(json!({"document": output, "repairs": changes}));
        }
        for change in changes {
            self.out.line(safe(&change))?;
        }
        Ok(())
    }

    /// Look for problems in a file
    pub fn check(&self, path: &str) -> Result<()> {
        if is_url(path) {
            let text = "a server checks its documents itself. Only files can be checked";
            return Err(Failure::usage(text));
        }
        let open = || File::open(path).map_err(|e| Failure::from(e).at(path));
        let loaded = Document::load(&mut open()?).map_err(|e| Failure::from(e).at(path))?;
        let document = loaded.document;
        let id = document.id().map(|id| id.to_string());
        let hash: String = document.hash().iter().map(|b| format!("{b:02x}")).collect();
        let kind = document.string_attribute(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE);
        let is_repairable =
            matches!(loaded.problem, Some(Problem::Invalid { .. })) && repair(&mut open()?).is_ok();
        let problem = loaded.problem.as_ref().map(ToString::to_string);
        let transactions = document.journal.transactions().count();
        if self.out.is_json {
            self.out.json(json!({
                "id": id,
                "type": kind,
                "operations": document.num_operations(),
                "transactions": transactions,
                "nodes": document.node_count(),
                "hash": hash,
                "complete": document.is_complete(),
                "problem": problem,
                "repairable": is_repairable,
            }))?;
        } else {
            let line = |name: &str, value: String| self.out.line(format!("{name:13} {value}"));
            line("Document id:", id.unwrap_or("none".to_string()))?;
            if let Some(kind) = kind {
                line("Type:", safe(kind).into_owned())?;
            }
            line("Operations:", document.num_operations().to_string())?;
            line("Transactions:", transactions.to_string())?;
            line("Nodes:", document.node_count().to_string())?;
            line("Hash:", hash)?;
            if !document.is_complete() {
                let text = "The file has operations that this version doesn't know";
                self.out.line(text)?;
            }
            if is_repairable {
                self.out.line("The repair command can fix this file")?;
            } else if matches!(
                loaded.problem,
                Some(Problem::Invalid { .. } | Problem::Torn)
            ) {
                let text =
                    "The repair command can write what is before the problem to another file";
                self.out.line(text)?;
            }
        }
        match problem {
            Some(problem) => Err(Failure::new(Kind::Damaged, problem).at(path)),
            None if self.out.is_json => Ok(()),
            None => self.out.line("No problems found"),
        }
    }
}
