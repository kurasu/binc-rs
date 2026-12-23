//! The other documents to which a document refers (SP17)

use super::{Context, PATIENCE};
use crate::address::Address;
use crate::json;
use crate::output::{Failure, Kind, Result};
use crate::text::safe;
use crate::tui::storage;
use binc::node_id::NodeId;
use binc::source::Source;
use binc_repo::{Location, View, document_id, source_address};
use binc_view::references::find_source;
use serde_json::json;
use std::path::Path;

impl Context {
    /// Read a source of the document at this place, and ask first if it is elsewhere
    pub fn view_source(&self, from: &Location, source: &Source) -> Result<View> {
        let at = |e: binc_repo::Error| Failure::from(e).at(format!("the source {}", source.name));
        let opened = match self.repo.open_source(from, source) {
            Err(binc_repo::Error::SourceElsewhere {
                address,
                was_refused: false,
            }) if self.out.can_ask() => {
                let question = format!(
                    "The source {} is somewhere else, at {}. Whoever has it can see that you read it. Open it?",
                    safe(&source.name),
                    safe(&address)
                );
                let answer = self.out.ask(&question);
                self.remember_answer(&address, answer.is_ok())?;
                answer?;
                self.repo.open_source(from, source)
            }
            Err(e @ binc_repo::Error::SourceElsewhere { .. }) => {
                let text = format!("{e}: binc source <document> --allow <source>");
                return Err(Failure::new(Kind::NeedsYes, text));
            }
            result => result,
        };
        let opened = opened.map_err(at)?;
        opened.wait(PATIENCE).map_err(at)?;
        opened.view().map_err(at)
    }

    /// The full-screen program has the same answers
    fn remember_answer(&self, address: &str, is_allowed: bool) -> Result<()> {
        // Only this user can read that folder
        storage();
        Ok(self.repo.allow_source(address, is_allowed)?)
    }

    pub fn list_sources(&self, document: &str) -> Result<()> {
        let document = Address::parse_document(document)?;
        let doc = self.open(&document)?;
        let view = doc.view();
        for (id, source) in view.nodes().sources() {
            let place = doc.source_place(id);
            if self.out.is_json {
                let mut json = json::source(id, source);
                if let Ok(place) = &place {
                    json["place"] = place.target.to_string().into();
                    json["elsewhere"] = place.is_elsewhere.into();
                }
                self.out.json(json)?;
                continue;
            }
            let name = self.out.bold(&source.name);
            let place = match place {
                Ok(place) => self.out.dim(&place.target.to_string()),
                Err(_) if source.address.is_empty() => self.out.dim("(no address)"),
                Err(e) => format!(
                    "{}  {}",
                    safe(&source.address),
                    self.out.dim(&e.to_string())
                ),
            };
            self.out.line(format!("{id}  {name}  {place}"))?;
        }
        Ok(())
    }

    pub fn add_source(
        &self,
        document: &str,
        other: &str,
        name: Option<&str>,
        message: Option<&str>,
    ) -> Result<()> {
        let document = Address::parse_document(document)?;
        let other_document = Address::parse_document(other)?;
        let (place, id, own_name) = {
            let doc = self.open(&other_document)?;
            let view = doc.view();
            let no_id = || Failure::from(binc_repo::Error::NoId).at(&other_document);
            let name = view.get(NodeId::ROOT_NODE).and_then(|n| n.get_name());
            let name = name.map(str::to_string);
            let place = doc.location().target().ok_or("it has no place")?;
            (place, view.id().ok_or_else(no_id)?, name)
        };
        let file_name = Path::new(&other_document).file_stem();
        let file_name = file_name.map(|n| n.to_string_lossy().into_owned());
        let new_name = own_name.or(file_name).unwrap_or_default();
        let (doc, _) = self.change(&document, message, |editing| {
            if document_id(editing.tx.nodes()) == Some(id) {
                return Err(Failure::usage("a document can't be a source of itself"));
            }
            let address = source_address(&editing.location, &place)?;
            let nodes = editing.tx.nodes();
            let old = nodes.find_source(id);
            let old = old.and_then(|id| Some((id, nodes.source(id)?.name.clone())));
            match old {
                Some((id, old_name)) => {
                    let name = name.unwrap_or(&old_name).to_string();
                    editing.tx.set_source(id, &name, &address)?;
                }
                None => {
                    let name = name.unwrap_or(&new_name);
                    editing.tx.add_source(id, name, &address)?;
                }
            }
            Ok(())
        })?;
        // The server may have given it another id than it had at first
        let source = doc.view().nodes().find_source(id);
        let source = source.ok_or("the source is gone")?;
        // Whoever writes the address wants to open it
        let place = doc.source_place(source)?;
        if place.is_elsewhere {
            self.remember_answer(&place.target.to_string(), true)?;
        }
        match self.out.is_json {
            true => self.out.json(json!({"source": source})),
            false => self.out.line(source),
        }
    }

    pub fn allow_source(&self, document: &str, source: &str) -> Result<()> {
        let document = Address::parse_document(document)?;
        let doc = self.open(&document)?;
        let id = find_source(doc.view().nodes(), source);
        let missing = || Failure::new(Kind::NotFound, format!("there is no source “{source}”"));
        let place = doc.source_place(id.ok_or_else(missing)?)?;
        self.remember_answer(&place.target.to_string(), true)
    }
}
