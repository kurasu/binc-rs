//! Documents as JSON, with one node on each line, and from there and from XML

use super::Context;
use super::edit::Editing;
use crate::address::Address;
use crate::json::{self, Contents, parse_value};
use crate::output::{Failure, Result};
use binc::comments::CommentId;
use binc::document::Document;
use binc::node_id::NodeId;
use binc_view::xml::add_xml;
use clap::ValueEnum;
use serde::Deserialize;
use serde_json::{Map, Value};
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
    is_first: bool,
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
            let value = parse_value(value, None);
            let value = value.map_err(|e| Failure::usage(format!("{name}: {e}")))?;
            self.editing.set_value(id, name, value)?;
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
        let (view, top) = self.view(address, version)?;
        self.each_node(&view, top, |node, _| {
            let json = json::node(&view, node, Contents::All)?;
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
                is_first: true,
            };
            for (i, line) in lines.into_iter().enumerate() {
                let result = import.add(line);
                result.map_err(|e| e.at(format!("{source}, node {}", i + 1)))?;
            }
            Ok(())
        })?;
        self.print_added(&doc, added)
    }
}
