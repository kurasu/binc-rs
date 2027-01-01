//! Changing documents. Every command is one transaction, and ends when it is saved, or when the server has it.

use super::{Context, PATIENCE};
use crate::address::{Address, NodeRef, is_url};
use crate::json::{comment, parse_value};
use crate::output::{Failure, Kind, Result};
use crate::references::{ReferenceLine, SourceLine, find_reference, reference_line};
use crate::text::safe;
use crate::values::{now, read_value};
use binc::attributes::AttributeValue;
use binc::comments::CommentId;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc::operation::TransactionInfo;
use binc::source::{Reference, Source};
use binc::transaction::Transaction;
use binc::unit::Unit;
use binc_repo::{DocHandle, Event, Location, SourceTarget, source_address};
use binc_view::changes::format_time;
use binc_view::input::{self, Known, Typed, parse_attribute, type_of};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long to try to get the connection back when it is lost in the middle of an edit
const RETRY: Duration = Duration::from_secs(15);

/// One edit, as commands make it, or as it is read from JSON
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Add {
        parent: Option<NodeRef>,
        after: Option<NodeRef>,
        before: Option<NodeRef>,
        #[serde(default)]
        first: bool,
        /// What later edits call it, as `$label`
        #[serde(rename = "as")]
        label: Option<String>,
        #[serde(rename = "type")]
        kind: Option<String>,
        name: Option<String>,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        attributes: Map<String, Value>,
        /// Those that are written as `minutes=40`
        #[serde(skip)]
        typed: Vec<String>,
        /// Those that are written as `weight=kg`
        #[serde(skip)]
        units: Vec<String>,
    },
    Set {
        node: NodeRef,
        #[serde(rename = "type")]
        kind: Option<String>,
        name: Option<String>,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        attributes: Map<String, Value>,
        #[serde(skip)]
        typed: Vec<String>,
        #[serde(skip)]
        units: Vec<String>,
    },
    Unset {
        node: NodeRef,
        #[serde(default)]
        attributes: Vec<String>,
        #[serde(default)]
        tags: Vec<String>,
    },
    Move {
        node: NodeRef,
        parent: Option<NodeRef>,
        after: Option<NodeRef>,
        before: Option<NodeRef>,
        #[serde(default)]
        first: bool,
    },
    Remove {
        node: NodeRef,
    },
    Comment {
        #[serde(default)]
        node: NodeRef,
        /// The id of the comment that this one answers, which also tells the node
        answers: Option<usize>,
        text: String,
    },
    Resolve {
        comment: usize,
    },
    Reopen {
        comment: usize,
    },
}

/// Where a node goes
struct Position<'a> {
    parent: &'a Option<NodeRef>,
    after: &'a Option<NodeRef>,
    before: &'a Option<NodeRef>,
    first: bool,
}

/// Makes edits in one transaction
pub struct Editing<'a, 'b> {
    pub tx: &'a mut Transaction<'b>,
    labels: HashMap<String, NodeId>,
    /// The type that an attribute has elsewhere, or `None` if there is no such attribute
    known: HashMap<String, Option<Known>>,
    author: String,
    context: &'a Context,
    pub location: Location,
    /// Those that were there before. Only they are read, or JSON from anywhere could name a file to read.
    sources: HashSet<Uuid>,
    pub added: Added,
}

/// What is new, in the order of the edits
#[derive(Default)]
pub struct Added {
    pub nodes: Vec<(NodeId, Option<String>)>,
    pub comments: Vec<CommentId>,
}

/// The unit in the JSON of a value (SP21), if it says anything about that
pub fn unit_in<'a>(attributes: &'a Map<String, Value>, name: &str) -> Result<Option<&'a str>> {
    match attributes.get(name).and_then(|value| value.get("unit")) {
        None => Ok(None),
        Some(Value::String(unit)) => Ok(Some(unit)),
        Some(_) => Err(Failure::usage("the unit has to be a text").at(name)),
    }
}

impl Editing<'_, '_> {
    fn find(&self, node: &NodeRef) -> Result<NodeId> {
        node.find(self.tx.nodes(), &self.labels)
    }

    /// The parent, and the index among its children without the node that is moved
    fn place(&self, position: Position, moved: Option<NodeId>) -> Result<(NodeId, usize)> {
        let nodes = self.tx.nodes();
        let wanted = position.parent.as_ref().map(|p| self.find(p)).transpose()?;
        let is_one = [
            position.after.is_some(),
            position.before.is_some(),
            position.first,
        ];
        if is_one.iter().filter(|is| **is).count() > 1 {
            return Err(Failure::usage("use only one of after, before and first"));
        }
        let siblings = |parent| {
            let node = nodes.get(parent);
            let children = node.map(|n| n.children.as_slice()).unwrap_or_default();
            children
                .iter()
                .copied()
                .filter(move |id| Some(*id) != moved)
        };
        let (sibling, offset) = match (position.after, position.before) {
            (Some(after), _) => (after, 1),
            (_, Some(before)) => (before, 0),
            _ => {
                let parent = wanted.unwrap_or(NodeId::ROOT_NODE);
                let index = if position.first {
                    0
                } else {
                    siblings(parent).count()
                };
                return Ok((parent, index));
            }
        };
        let sibling = self.find(sibling)?;
        let parent = nodes.get(sibling).and_then(|n| n.parent);
        let parent = parent.ok_or(Failure::usage("nothing can be next to the root"))?;
        if wanted.is_some_and(|wanted| wanted != parent) {
            return Err(Failure::usage(format!(
                "node {sibling} is not in that parent"
            )));
        }
        let index = siblings(parent).position(|id| id == sibling);
        let index = index.ok_or(Failure::usage("a node can't be next to itself"))?;
        Ok((parent, index + offset))
    }

    fn known(&mut self, id: NodeId, name: &str) -> Option<Known> {
        let nodes = self.tx.nodes();
        if self.value(id, name).is_none()
            && let Some(known) = self.known.get(name)
        {
            return *known;
        }
        let known = input::known(nodes, id, name);
        self.known.insert(name.to_string(), known);
        known
    }

    // What is there already is not set again, so that it isn't in the history

    fn node(&self, id: NodeId) -> Result<&Node> {
        let missing = || Failure::new(Kind::NotFound, format!("there is no node {id}"));
        self.tx.nodes().get(id).ok_or_else(missing)
    }

    fn value(&self, id: NodeId, name: &str) -> Option<&AttributeValue> {
        let nodes = self.tx.nodes();
        let key = nodes.attribute_names.get_index(name)?;
        nodes.get(id)?.get_attribute(key)
    }

    fn has_tag(&self, id: NodeId, tag: &str) -> Result<bool> {
        let nodes = self.tx.nodes();
        Ok(self
            .node(id)?
            .tags
            .iter()
            .any(|t| nodes.tag_name(*t) == tag))
    }

    /// Without a unit, the attribute keeps the one that it has. An empty one is none. The same goes for the digits behind the
    /// point.
    pub fn set_value(
        &mut self,
        id: NodeId,
        name: &str,
        value: AttributeValue,
        unit: Option<&str>,
        digits: Option<u8>,
    ) -> Result<()> {
        if name.is_empty() {
            return Err(Failure::usage("the name of an attribute can't be empty"));
        }
        let kind = type_of(&value);
        let is_same = self.value(id, name).is_some_and(|old| old.is_same(&value));
        let now = self.tx.nodes().node(id).and_then(|n| n.unit(name));
        let now = now.cloned().unwrap_or_default();
        let new = Unit {
            code: unit.map_or(now.code.clone(), Into::into),
            digits: match value.can_have_digits() {
                true => digits.unwrap_or(now.digits),
                false => 0,
            },
        };
        let known = kind.map(|type_name| Known {
            type_name,
            digits: new.digits,
        });
        if unit.is_some_and(|unit| !unit.is_empty()) && !value.can_have_unit() {
            let text = format!("{name} is not a number or an array, so it can't have a unit");
            return Err(Failure::usage(text));
        }
        if is_same && new == now {
            // Nothing is different
        } else if is_same && matches!(value, AttributeValue::Array(_)) {
            // It can be large
            self.tx.set_unit(id, name, new)?;
        } else if new.is_none() && now.is_none() {
            self.tx.set_attribute(id, name, value)?;
        } else {
            self.tx.set_attribute_with_unit(id, name, value, new)?;
        }
        // The next one with this name gets the same type
        let first = self.known.entry(name.to_string()).or_default();
        *first = first.or(known);
        Ok(())
    }

    pub fn set_attributes(&mut self, id: NodeId, attributes: &Map<String, Value>) -> Result<()> {
        for (name, value) in attributes {
            let known = self.known(id, name);
            let unit = unit_in(attributes, name)?;
            let value = match reference_line(value, known.map(|known| known.type_name)) {
                Some(line) => line.and_then(|line| Ok((self.reference(line)?, Some(0)))),
                None => parse_value(value, known).map_err(Failure::usage),
            };
            let (value, digits) = value.map_err(|e| e.at(name))?;
            self.set_value(id, name, value, unit, digits)?;
        }
        Ok(())
    }

    fn set_all(
        &mut self,
        id: NodeId,
        name: &Option<String>,
        tags: &[String],
        attributes: &Map<String, Value>,
        typed: &[String],
        units: &[String],
    ) -> Result<()> {
        if let Some(name) = name
            && self.node(id)?.get_name().unwrap_or_default() != name
        {
            self.tx.set_name(id, name)?;
        }
        for tag in tags {
            if tag.is_empty() {
                return Err(Failure::usage("a tag can't be empty"));
            }
            if !self.has_tag(id, tag)? {
                self.tx.set_tag(id, tag)?;
            }
        }
        self.set_attributes(id, attributes)?;
        let mut unit_of = HashMap::new();
        for text in units {
            let (name, unit) = text
                .rsplit_once('=')
                .ok_or_else(|| Failure::usage(format!("write “{text}” as weight=kg")))?;
            unit_of.insert(name, unit);
        }
        for text in typed {
            let nodes = self.tx.nodes();
            let parsed = parse_attribute(text, |name| input::known(nodes, id, name));
            let (name, typed) = parsed.map_err(Failure::usage)?;
            let (value, digits) = match typed {
                Typed::Reference(text) => (self.find_reference(&text).map_err(|e| e.at(&name))?, 0),
                typed => read_value(typed).map_err(Failure::usage)?,
            };
            let unit = unit_of.remove(name.as_str());
            self.set_value(id, &name, value, unit, Some(digits))?;
        }
        // Those of attributes that are there already
        for (name, unit) in unit_of {
            let missing = || Failure::new(Kind::NotFound, format!("there is no {name}"));
            let value = self.value(id, name).cloned().ok_or_else(missing)?;
            self.set_value(id, name, value, Some(unit), None)?;
        }
        Ok(())
    }

    pub fn apply(&mut self, edit: &Edit) -> Result<()> {
        match edit {
            Edit::Add {
                parent,
                after,
                before,
                first,
                label,
                kind,
                name,
                tags,
                attributes,
                typed,
                units,
            } => {
                let position = Position {
                    parent,
                    after,
                    before,
                    first: *first,
                };
                let (parent, index) = self.place(position, None)?;
                let kind = kind.as_deref().unwrap_or_default();
                let id = self.tx.insert_node(kind, parent, index)?;
                self.set_all(id, name, tags, attributes, typed, units)?;
                if let Some(label) = label {
                    self.labels.insert(label.clone(), id);
                }
                self.added.nodes.push((id, label.clone()));
            }
            Edit::Set {
                node,
                kind,
                name,
                tags,
                attributes,
                typed,
                units,
            } => {
                let id = self.find(node)?;
                if let Some(kind) = kind {
                    let now = self.node(id)?.type_id;
                    let now = now.map(|now| self.tx.nodes().type_name(Some(now)));
                    if now.unwrap_or_default() != *kind {
                        self.tx.set_type(id, kind)?;
                    }
                }
                self.set_all(id, name, tags, attributes, typed, units)?;
            }
            Edit::Unset {
                node,
                attributes,
                tags,
            } => {
                let id = self.find(node)?;
                for name in attributes {
                    if self.value(id, name).is_some() {
                        self.tx.remove_attribute(id, name)?;
                    }
                }
                for tag in tags {
                    if self.has_tag(id, tag)? {
                        self.tx.remove_tag(id, tag)?;
                    }
                }
            }
            Edit::Move {
                node,
                parent,
                after,
                before,
                first,
            } => {
                let id = self.find(node)?;
                if parent.is_none() && after.is_none() && before.is_none() && !first {
                    return Err(Failure::usage("write where the node should go"));
                }
                // Without another one, it stays in its parent
                let own = self.tx.nodes().get(id).and_then(|n| n.parent);
                let position = Position {
                    parent,
                    after,
                    before,
                    first: *first,
                };
                let (mut to, index) = self.place(position, Some(id))?;
                if parent.is_none() && *first {
                    to = own.unwrap_or(to);
                }
                let siblings = &self.node(to)?.children;
                if siblings.get(index) != Some(&id) {
                    self.tx.move_node(id, to, index)?;
                }
            }
            Edit::Remove { node } => {
                let id = self.find(node)?;
                self.tx.remove_node(id)?;
            }
            Edit::Comment {
                node,
                answers,
                text,
            } => {
                if text.trim().is_empty() {
                    return Err(Failure::usage("a comment needs a text"));
                }
                let parent = answers.map(CommentId::new);
                let id = match parent {
                    Some(parent) => self.comment_node(parent)?,
                    None => self.find(node)?,
                };
                let id = self.tx.add_comment(id, parent, now(), &self.author, text)?;
                self.added.comments.push(id);
            }
            Edit::Resolve { comment } => self.resolve(*comment, true)?,
            Edit::Reopen { comment } => self.resolve(*comment, false)?,
        }
        Ok(())
    }

    /// The node that somebody means with a text such as `#/Soups/Tomato` or `People#2`
    fn find_reference(&self, text: &str) -> Result<AttributeValue> {
        let find = |source: &Source| {
            if !self.sources.contains(&source.document) {
                let text = "a source that is new can only be used with the ids of its nodes";
                return Err(Failure::usage(text));
            }
            self.context.view_source(&self.location, source)
        };
        Ok(find_reference(self.tx.nodes(), &self.labels, text, find)?.into())
    }

    /// A reference from JSON, whose source may not be in this document yet
    pub fn reference(&mut self, line: ReferenceLine) -> Result<AttributeValue> {
        let (source, node, name) = match line {
            ReferenceLine::Text(text) => return self.find_reference(&text),
            ReferenceLine::Whole { source, node, name } => (source, node, name),
        };
        let source = match source {
            None => None,
            Some(SourceLine::Id(id)) => Some(id),
            // This document itself
            Some(SourceLine::New { document, .. })
                if self.tx.nodes().document_id() == Some(document) =>
            {
                None
            }
            Some(SourceLine::New {
                document,
                name,
                address,
            }) => {
                let address = match SourceTarget::parse(&address) {
                    // Without an address, at least the names are there
                    Some(target) => source_address(&self.location, &target).unwrap_or_default(),
                    None => address,
                };
                Some(self.tx.add_source(document, &name, &address)?)
            }
        };
        let node = NodeId::new(node);
        Ok(Reference { source, node, name }.into())
    }

    fn comment_node(&self, id: CommentId) -> Result<NodeId> {
        let nodes = self.tx.nodes();
        let comment = nodes.comment(id).filter(|c| nodes.exists(c.node));
        let error = || Failure::new(Kind::NotFound, format!("there is no comment {id}"));
        Ok(comment.ok_or_else(error)?.node)
    }

    fn resolve(&mut self, comment: usize, is_resolved: bool) -> Result<()> {
        let id = CommentId::new(comment);
        self.comment_node(id)?;
        Ok(self.tx.resolve_comment(id, is_resolved)?)
    }
}

/// Wait until the server has everything, and find out whether it refused something
fn wait_for_server(doc: &DocHandle, events: &Receiver<Event>) -> Result<()> {
    let end = Instant::now() + RETRY;
    let result = loop {
        match doc.wait(PATIENCE) {
            Err(binc_repo::Error::NoConnection(_)) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(200));
                doc.retry();
            }
            result => break result,
        }
    };
    let rejected = events.try_iter().find_map(|event| match event {
        Event::Rejected { reason } => Some(reason),
        _ => None,
    });
    if let Some(reason) = rejected {
        let text = format!("the server didn't accept the change: {reason}");
        return Err(Failure::new(Kind::Refused, text));
    }
    result.map_err(|e| {
        let text = format!("nobody can tell whether the server has made the change: {e}");
        Failure::new(Kind::Unclear, text)
    })
}

impl Context {
    pub fn info(&self, document: &str, message: Option<&str>) -> TransactionInfo {
        TransactionInfo {
            author: self.user(document),
            message: message.unwrap_or_default().to_string(),
            time: now(),
            id: None,
        }
    }

    /// Save a document, or wait until the server has the change
    pub fn finish(&self, doc: &DocHandle, document: &str, events: &Receiver<Event>) -> Result<()> {
        match is_url(document) {
            true => wait_for_server(doc, events),
            false => doc.save().map_err(Failure::from),
        }
        .map_err(|e| e.at(document))
    }

    /// Make edits as one transaction. If nothing changes, there is none.
    pub fn change(
        &self,
        document: &str,
        message: Option<&str>,
        edit: impl FnOnce(&mut Editing) -> Result<()>,
    ) -> Result<(DocHandle, Added)> {
        let doc = self.open_to_edit(document)?;
        let events = doc.subscribe();
        let location = doc.location();
        // The transaction only knows the errors of documents
        let mut result = Ok(Added::default());
        let mut is_same = false;
        let stop = || binc::error::Error::Io(std::io::ErrorKind::Other.into());
        let done = doc.transact_with(self.info(document, message), |tx| {
            let sources = tx.nodes().sources().map(|(_, s)| s.document).collect();
            let mut editing = Editing {
                tx,
                sources,
                labels: HashMap::new(),
                known: HashMap::new(),
                author: self.user(document),
                context: self,
                location,
                added: Added::default(),
            };
            let edited = edit(&mut editing);
            is_same = editing.tx.is_empty();
            result = edited.map(|()| editing.added);
            match result.is_err() || is_same {
                true => Err(stop()),
                false => Ok(()),
            }
        });
        let added = result?;
        match done {
            Ok(()) => self.finish(&doc, document, &events)?,
            Err(_) if is_same => {}
            Err(e) => return Err(Failure::from(e).at(document)),
        }
        Ok((doc, added))
    }

    /// Print the ids of what is new. The server may have given them other ones than they had at first.
    pub fn print_added(&self, doc: &DocHandle, added: Added) -> Result<()> {
        let view = doc.view();
        let nodes = added.nodes.into_iter();
        let nodes: Vec<_> = nodes.map(|(id, label)| (view.resolve(id), label)).collect();
        let comments = added.comments.into_iter();
        let comments = comments.map(|id| view.nodes().resolve_comment(id));
        let comments: Vec<_> = comments.map(|id| id.index()).collect();
        if self.out.is_json {
            let nodes = nodes.into_iter().map(|(id, label)| {
                let mut node = json!({"id": id.index()});
                if let Some(label) = label {
                    node["as"] = label.into();
                }
                node
            });
            let nodes: Vec<_> = nodes.collect();
            return self.out.json(json!({"nodes": nodes, "comments": comments}));
        }
        for (id, _) in nodes {
            self.out.line(format!("#{id}"))?;
        }
        for id in comments {
            self.out.line(id)?;
        }
        Ok(())
    }

    /// One command, one transaction
    pub fn edit(&self, document: &str, message: Option<&str>, edits: &[Edit]) -> Result<()> {
        let (doc, added) = self.change(document, message, |editing| {
            edits.iter().try_for_each(|edit| editing.apply(edit))
        })?;
        self.print_added(&doc, added)
    }

    /// Edits from the input, as objects of JSON one after the other, or as a list of them
    pub fn edit_from(&self, document: &str, message: Option<&str>, input: impl Read) -> Result<()> {
        let document = Address::parse_document(document)?;
        let mut edits = vec![];
        for value in serde_json::Deserializer::from_reader(BufReader::new(input)).into_iter() {
            let wrong =
                |e: serde_json::Error| Failure::usage(format!("edit {}: {e}", edits.len() + 1));
            match value.map_err(wrong)? {
                Value::Array(list) => {
                    for value in list {
                        let number = edits.len() + 1;
                        let edit = serde_json::from_value(value);
                        let wrong = |e| Failure::usage(format!("edit {number}: {e}"));
                        edits.push(edit.map_err(wrong)?);
                    }
                }
                value => edits.push(serde_json::from_value(value).map_err(wrong)?),
            }
        }
        let (doc, added) = self.change(&document, message, |editing| {
            for (i, edit) in edits.iter().enumerate() {
                let result = editing.apply(edit);
                result.map_err(|e| e.at(format!("edit {}", i + 1)))?;
            }
            Ok(())
        })?;
        self.print_added(&doc, added)
    }

    /// The comments on a node and on everything below it
    pub fn list_comments(&self, address: &Address) -> Result<()> {
        let view = self.open(&address.document)?.view();
        let top = address.find(view.nodes())?;
        let nodes = view.nodes().nodes();
        // Most documents have few comments, so this comes first
        let nodes = nodes.filter(|n| view.nodes().comment_count(n.id) > 0);
        for node in nodes.filter(|n| view.nodes().is_in_subtree(n.id, top)) {
            for (depth, c) in view.nodes().discussions(node.id) {
                if self.out.is_json {
                    let mut json = comment(c);
                    json["node"] = node.id.index().into();
                    self.out.json(json)?;
                    continue;
                }
                let name = node.get_name().map(|n| format!("{} ", safe(n)));
                let node = format!(
                    "{}{}",
                    name.unwrap_or_default(),
                    self.out.dim(&format!("#{}", node.id))
                );
                self.out
                    .line(format!("{node}  {}", self.comment_line(depth, c)))?;
            }
        }
        Ok(())
    }

    pub fn comment_line(&self, depth: usize, comment: &binc::comments::Comment) -> String {
        let indent = "  ".repeat(depth.min(20));
        let id = self.out.dim(&format!("[{}]", comment.id));
        let author = self.out.bold(&comment.author);
        let time = format_time(comment.time).map(|t| format!(" {t}"));
        let time = self.out.dim(&time.unwrap_or_default());
        let text = match comment.is_removed {
            true => self.out.dim("(removed)"),
            false => safe(&comment.text).into_owned(),
        };
        let resolved = if comment.is_resolved {
            " (resolved)"
        } else {
            ""
        };
        format!("{indent}{id} {author}{time}{resolved}: {text}")
    }

    pub fn snapshot(&self, document: &str, name: Option<&str>) -> Result<()> {
        let document = Address::parse_document(document)?;
        let doc = self.open_to_edit(&document)?;
        let events = doc.subscribe();
        doc.add_snapshot(self.info(&document, name))
            .map_err(|e| Failure::from(e).at(&document))?;
        self.finish(&doc, &document, &events)?;
        if self.out.is_json {
            let revision = doc
                .snapshots()
                .last()
                .and_then(|s| Some(s.range.as_ref()?.end));
            self.out.json(json!({"revision": revision}))?;
        }
        Ok(())
    }
}
