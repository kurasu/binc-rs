//! Going to the node that a reference means, and choosing one (SP17)

use super::details::Field;
use super::editing::{Question, Wish, value};
use super::{ROOT, Tree};
use crate::commands::PATIENCE;
use crate::output::Failure;
use crate::references::find_reference;
use crate::tui::Event;
use crate::tui::place::Place;
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::source::{Reference, Source};
use binc_repo::{DocHandle, Location, ServerStatus, SourceTarget, View};
use binc_view::references::split_reference;
use std::collections::HashMap;
use std::thread;
use uuid::Uuid;

/// Where to go in a document that is opened for that
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Which document it has to be, if that is known
    pub document: Option<Uuid>,
    pub node: NodeId,
}

/// Where the source of a document is, and the node in it that somebody wants to see
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Following {
    pub place: Place,
    pub wanted: Wanted,
    /// As it is remembered whether it may be opened
    pub(super) address: String,
}

fn read(doc: &DocHandle, source: &Source) -> Result<View, Failure> {
    let opened = doc.repo().open_source(&doc.location(), source)?;
    opened.wait(PATIENCE)?;
    Ok(opened.view()?)
}

impl Tree {
    /// The reference that is selected in the details
    pub(super) fn selected_reference(&self) -> Option<Reference> {
        match (&self.field, self.selected_id()) {
            (Some(Field::Attribute(name)), Some(id)) => match value(&self.view(), id, name)? {
                AttributeValue::Reference(reference) => Some(reference),
                _ => None,
            },
            // The whole document
            (Some(Field::Source(id)), _) => Some(Reference::to(*id, ROOT, "")),
            _ => None,
        }
    }

    /// Go to the node that is meant, which can be in another document. `None` if no reference is selected.
    pub(super) fn follow(&mut self) -> Option<Wish> {
        let reference = self.selected_reference()?;
        let Some(id) = reference.source else {
            if self.view().get(reference.node).is_none() {
                self.info = Some("This node isn't there any more".to_string());
            } else {
                self.set_in_details(false);
                self.go_to(reference.node);
            }
            return Some(Wish::Nothing);
        };
        let place = match self.doc.source_place(id) {
            Ok(place) => place,
            Err(e) => {
                self.message = Some(e.to_string());
                return Some(Wish::Nothing);
            }
        };
        let document = self.view().nodes().source(id).map(|s| s.document);
        let address = place.target.to_string();
        let following = Following {
            place: match place.target {
                SourceTarget::File(path) => Place::Local(path),
                SourceTarget::Server(url) => Place::Server(url),
            },
            wanted: Wanted {
                document,
                node: reference.node,
            },
            address,
        };
        let is_allowed = self.doc.repo().is_source_allowed(&following.address);
        if place.is_elsewhere && is_allowed != Some(true) {
            self.question = Some(Question::Follow);
            self.following = Some(following);
            return Some(Wish::Nothing);
        }
        Some(Wish::Follow(following))
    }

    /// Somebody has said that the source may be opened
    pub(super) fn allow_following(&mut self) -> Wish {
        self.question = None;
        let Some(following) = self.following.take() else {
            return Wish::Nothing;
        };
        let (repo, address) = (self.doc.repo().clone(), following.address.clone());
        let sender = self.sender.clone();
        thread::spawn(move || {
            if let Err(e) = repo.allow_source(&address, true) {
                _ = sender.send(Event::Failed(e.to_string()));
            }
        });
        Wish::Follow(following)
    }

    /// Go to a node as soon as it is there
    pub fn want(&mut self, wanted: Wanted) {
        self.wanted = Some(wanted);
        self.go_to_wanted();
    }

    /// Where somebody can come back to
    pub fn here(&self) -> Wanted {
        Wanted {
            document: None,
            node: self.selected_id().unwrap_or(ROOT),
        }
    }

    pub(super) fn go_to_wanted(&mut self) {
        let Some(Wanted { document, node }) = self.wanted.clone() else {
            return;
        };
        let is_complete = match self.doc.location() {
            Location::Server { status, .. } => status == ServerStatus::Live,
            _ => true,
        };
        let (id, is_there) = {
            let view = self.view();
            (view.id(), view.get(node).is_some())
        };
        let is_right = document.is_none() || id == document;
        if is_right && is_there && (self.is_received || is_complete) {
            self.wanted = None;
            self.go_to(node);
        } else if is_complete {
            self.wanted = None;
            let text = match is_right {
                true => "The node isn't in this document any more",
                false => "The source was another document, which isn't here any more",
            };
            self.message = Some(text.to_string());
        }
    }

    /// Set an attribute to the node that a text means. A node of a source is found in another thread.
    pub(super) fn set_reference(
        &mut self,
        id: NodeId,
        name: &str,
        text: &str,
    ) -> Result<(), String> {
        let none = HashMap::new();
        let here = {
            let view = self.view();
            let (source, _) = split_reference(view.nodes(), text.trim())?;
            let find = || {
                let nobody = |_: &Source| Err("it is in this document".into());
                find_reference(view.nodes(), &none, text, nobody)
            };
            let found = source.is_none().then(find).transpose();
            found.map_err(|e| e.message)?
        };
        if let Some(reference) = here {
            return self.edit(|tx| tx.set_attribute(id, name, reference));
        }
        let (doc, sender) = (self.doc.clone(), self.sender.clone());
        let (name, text) = (name.to_string(), text.to_string());
        thread::spawn(move || {
            let find = || -> Result<(), Failure> {
                let nodes = doc.view().nodes().clone();
                let found =
                    find_reference(&nodes, &HashMap::new(), &text, |source| read(&doc, source))?;
                Ok(doc.transact(|tx| tx.set_attribute(id, &name, found))?)
            };
            if let Err(e) = find() {
                _ = sender.send(Event::Failed(e.message));
            }
        });
        Ok(())
    }
}
