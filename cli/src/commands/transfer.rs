//! Documents as JSON, with one node on each line, and from there and from XML

use super::Context;
use super::edit::{Editing, unit_in};
use crate::address::Address;
use crate::json::{self, Contents, parse_value};
use crate::output::{Failure, Result};
use crate::references::{ReferenceLine, SourceLine, reference_line};
use binc::comments::CommentId;
use binc::document::Document;
use binc::node_id::NodeId;
use binc_repo::{DocHandle, View};
use binc_view::xml::add_xml;
use clap::ValueEnum;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Json,
    Xml,
}

/// A line of an export. What else is in it, such as the ids of the children, isn't needed.
#[derive(Deserialize)]
struct Line {
    id: Option<usize>,
    /// Those of the lines before
    parent: Option<usize>,
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    attributes: Map<String, Value>,
    #[serde(default)]
    comments: Vec<CommentLine>,
}

#[derive(Deserialize)]
struct CommentLine {
    id: Option<usize>,
    answers: Option<usize>,
    #[serde(default)]
    author: String,
    #[serde(default)]
    time: u64,
    #[serde(default)]
    text: String,
    #[serde(default)]
    resolved: bool,
    #[serde(default)]
    removed: bool,
}

/// Adds the lines below a node
struct Import<'a, 'b, 'c> {
    editing: &'a mut Editing<'b, 'c>,
    target: NodeId,
    nodes: HashMap<usize, NodeId>,
    comments: HashMap<usize, CommentId>,
    /// Those can be to nodes on later lines
    references: Vec<(NodeId, String, ReferenceLine)>,
    is_first: bool,
}

/// Where the references of an export lead, for a document that is somewhere else
struct Origin<'a> {
    doc: &'a DocHandle,
    view: &'a View,
    top: NodeId,
    /// The document itself, for references to what isn't in the export
    own: Option<Value>,
}

impl Origin<'_> {
    fn complete(&self, attribute: &mut Value) {
        if attribute["type"] != "reference" {
            return;
        }
        let id = |value: &Value| value.as_u64().and_then(|id| usize::try_from(id).ok());
        if let Some(source) = attribute.get_mut("source") {
            // A relative address would mean something else there
            let place = id(&source["id"]).and_then(|id| self.doc.source_place(id).ok());
            if let Some(place) = place {
                source["address"] = place.target.to_string().into();
            }
            return;
        }
        let nodes = self.view.nodes();
        let node = id(&attribute["node"]).and_then(|id| nodes.get(NodeId::new(id)));
        if let Some(node) = node.filter(|n| !nodes.is_in_subtree(n.id, self.top))
            && let Some(own) = &self.own
        {
            attribute["source"] = own.clone();
            attribute["name"] = node.get_name().unwrap_or_default().into();
            attribute["value"] = Value::Null;
        }
    }
}

impl Import<'_, '_, '_> {
    fn add(&mut self, line: Line) -> Result<()> {
        let is_first = std::mem::replace(&mut self.is_first, false);
        // The root of a document can't be added, so what it has goes to the target
        let is_root = line.id == Some(0) && line.parent.is_none();
        let parent = match line.parent {
            None => self.target,
            Some(parent) => match self.nodes.get(&parent) {
                Some(id) => *id,
                // An export of a part of a document begins with a node whose parent isn't in it
                None if is_first || parent == 0 => self.target,
                None => {
                    let text = format!("the parent {parent} has to be on a line before");
                    return Err(Failure::usage(text));
                }
            },
        };
        let tx = &mut *self.editing.tx;
        let kind = line.kind.as_deref().unwrap_or_default();
        let id = match is_root {
            true => {
                if !kind.is_empty() {
                    tx.set_type(self.target, kind)?;
                }
                self.target
            }
            false => tx.add_node(kind, parent)?,
        };
        if let Some(name) = &line.name {
            tx.set_name(id, name)?;
        }
        for tag in &line.tags {
            tx.set_tag(id, tag)?;
        }
        for (name, value) in &line.attributes {
            // The other document is still there, and has this id
            if is_root && name == Document::ID_ATTRIBUTE {
                continue;
            }
            if let Some(line) = reference_line(value, None) {
                let line = line.map_err(|e| e.at(name))?;
                self.references.push((id, name.clone(), line));
                continue;
            }
            let value = parse_value(value, None);
            let (value, digits) = value.map_err(|e| Failure::usage(format!("{name}: {e}")))?;
            let unit = unit_in(&line.attributes, name)?;
            self.editing.set_value(id, name, value, unit, digits)?;
        }
        for comment in &line.comments {
            self.add_comment(id, comment)?;
        }
        if let Some(old) = line.id {
            self.nodes.insert(old, id);
        }
        if !is_root && parent == self.target {
            self.editing.added.nodes.push((id, None));
        }
        Ok(())
    }

    /// Once all nodes are there. Returns how many lead nowhere.
    fn add_references(&mut self) -> Result<usize> {
        let mut lost = 0;
        for (id, name, line) in std::mem::take(&mut self.references) {
            let line = match line {
                // Ids are those of the export
                ReferenceLine::Whole {
                    source: None,
                    node,
                    name,
                } => match self.nodes.get(&node) {
                    Some(node) => ReferenceLine::Whole {
                        source: None,
                        node: node.index(),
                        name,
                    },
                    None => {
                        lost += 1;
                        continue;
                    }
                },
                // Not one of an address, which could mean anything here
                ReferenceLine::Whole {
                    source: Some(SourceLine::Id(_)),
                    ..
                }
                | ReferenceLine::Text(_) => {
                    let text =
                        "a reference in an import needs the node, and the source with its document";
                    return Err(Failure::usage(text).at(name));
                }
                line => line,
            };
            let value = self.editing.reference(line)?;
            self.editing.set_value(id, &name, value, None, None)?;
        }
        Ok(lost)
    }

    fn add_comment(&mut self, node: NodeId, comment: &CommentLine) -> Result<()> {
        let parent = match comment.answers {
            None => None,
            Some(old) => match self.comments.get(&old) {
                Some(id) => Some(*id),
                None => return Err(Failure::usage(format!("there is no comment {old} before"))),
            },
        };
        let tx = &mut *self.editing.tx;
        let id = tx.add_comment(node, parent, comment.time, &comment.author, &comment.text)?;
        tx.resolve_comment(id, comment.resolved)?;
        if comment.removed {
            tx.remove_comment(id)?;
        }
        if let Some(old) = comment.id {
            self.comments.insert(old, id);
        }
        Ok(())
    }
}

impl Context {
    /// Everything about a node and what is below it
    pub fn export(&self, address: &str, version: Option<&str>) -> Result<()> {
        let (doc, view, top) = self.view_with_document(address, version)?;
        let place = doc.location().target().map(|t| t.to_string());
        let name = view.get(NodeId::ROOT_NODE).and_then(|n| n.get_name());
        let own = view.id().map(
            |id| json!({"document": id.to_string(), "name": name.unwrap_or_default(), "address": place}),
        );
        let origin = Origin {
            doc: &doc,
            view: &view,
            top,
            own,
        };
        self.each_node(&view, top, |node, _| {
            let mut json = json::node(&view, node, Contents::All)?;
            if let Some(Value::Object(attributes)) = json.get_mut("attributes") {
                attributes.values_mut().for_each(|a| origin.complete(a));
            }
            self.out.json(json.into())?;
            Ok(true)
        })
    }

    /// Add what is in a file, or in the input, below a node
    pub fn import(
        &self,
        source: &str,
        address: &str,
        format: Option<Format>,
        message: Option<&str>,
    ) -> Result<()> {
        let is_xml = || {
            let extension = Path::new(source).extension();
            extension.is_some_and(|e| e.eq_ignore_ascii_case("xml"))
        };
        let format = format.unwrap_or(if is_xml() { Format::Xml } else { Format::Json });
        let input: Box<dyn Read> = match source {
            "-" => Box::new(io::stdin()),
            path => Box::new(File::open(path).map_err(|e| Failure::from(e).at(path))?),
        };
        let input = BufReader::new(input);
        // Everything is read first, because others can change the document meanwhile, or wait for the file
        let mut lines = vec![];
        let mut xml = vec![];
        match format {
            Format::Xml => _ = { input }.read_to_end(&mut xml)?,
            Format::Json => {
                for line in serde_json::Deserializer::from_reader(input).into_iter::<Line>() {
                    let number = lines.len() + 1;
                    let wrong = |e| Failure::usage(format!("{source}, node {number}: {e}"));
                    lines.push(line.map_err(wrong)?);
                }
            }
        }
        let address = Address::parse(address)?;
        let mut lost = 0;
        let (doc, added) = self.change(&address.document, message, |editing| {
            let target = address.find(editing.tx.nodes())?;
            if format == Format::Xml {
                let result = add_xml(editing.tx, &xml[..], target);
                return result.map_err(|e| Failure::usage(e).at(source));
            }
            let mut import = Import {
                editing,
                target,
                nodes: HashMap::new(),
                comments: HashMap::new(),
                references: vec![],
                is_first: true,
            };
            for (i, line) in lines.into_iter().enumerate() {
                let result = import.add(line);
                result.map_err(|e| e.at(format!("{source}, node {}", i + 1)))?;
            }
            lost = import.add_references().map_err(|e| e.at(source))?;
            Ok(())
        })?;
        if lost > 0 {
            let text = "Warning: references to nodes that are not in the import were left out";
            self.out.note(&format!("{text}: {lost}"));
        }
        self.print_added(&doc, added)
    }
}
