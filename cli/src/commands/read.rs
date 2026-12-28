//! Looking at folders and documents

use super::Context;
use crate::address::{Address, is_url, path_of};
use crate::json::{self, Contents};
use crate::output::{Color, Failure, Kind, Result};
use crate::text::{safe, safe_lines};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::{Node, NodeStore};
use binc_repo::{DocHandle, Entry, Timeline, View};
use binc_view::changes::{self, describe_difference, describe_edits, format_time};
use binc_view::references::{describe_value, reference_target};
use binc_view::units::with_unit;
use serde_json::{Value, json};
use std::path::Path;

/// Longer values are cut off in the tree
const LONGEST_VALUE: usize = 60;

fn size(bytes: u64) -> String {
    match bytes {
        0..10_000 => format!("{bytes} B"),
        10_000..10_000_000 => format!("{} kB", bytes / 1000),
        _ => format!("{} MB", bytes / 1_000_000),
    }
}

/// The revision that somebody means: a number, the name of a snapshot, or `now`
fn find_version(timeline: &Timeline, text: &str) -> Result<usize> {
    if text == "now" {
        return Ok(timeline.revision());
    }
    let not_found = |text| Err(Failure::new(Kind::NotFound, text));
    if let Ok(revision) = text.parse::<usize>() {
        return match revision <= timeline.revision() {
            true => Ok(revision),
            false => not_found(format!("the last revision is {}", timeline.revision())),
        };
    }
    let snapshots = timeline.snapshots();
    let snapshot = snapshots.iter().rfind(|s| s.info.message == text);
    match snapshot.and_then(|s| s.range.as_ref()) {
        Some(range) => Ok(range.end),
        None => not_found(format!("there is no snapshot with the name “{text}”")),
    }
}

/// The document as it is now, or as it was
fn view_at(doc: &DocHandle, version: Option<&str>) -> Result<View> {
    Ok(match version {
        None => doc.view(),
        Some(version) => {
            let mut timeline = doc.timeline();
            let revision = find_version(&timeline, version)?;
            timeline.view_at(revision)
        }
    })
}

/// A value on one line, which is not longer than this
fn short(nodes: &NodeStore, value: &AttributeValue) -> String {
    let text = match value {
        // Without making a copy of all of it
        AttributeValue::String(s) => s.chars().take(LONGEST_VALUE + 1).collect(),
        value => describe_value(nodes, value),
    };
    match text.char_indices().nth(LONGEST_VALUE) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

impl Context {
    pub fn view(&self, text: &str, version: Option<&str>) -> Result<(View, NodeId)> {
        let (_, view, id) = self.view_with_document(text, version)?;
        Ok((view, id))
    }

    pub fn view_with_document(
        &self,
        text: &str,
        version: Option<&str>,
    ) -> Result<(DocHandle, View, NodeId)> {
        let address = Address::parse(text)?;
        let doc = self.open(&address.document)?;
        let view = view_at(&doc, version)?;
        let id = address.find(view.nodes()).map_err(|e| e.at(text))?;
        Ok((doc, view, id))
    }

    pub fn list(&self, place: &str, is_long: bool) -> Result<()> {
        use binc_repo::{Details, Kind as FileKind};
        let details = if is_long { Details::ALL } else { Details::NONE };
        let entries = self.repo.list_with(place, details);
        let mut entries = entries.map_err(|e| Failure::from(e).at(place))?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let kind = |entry: &Entry| match &entry.kind {
            Some(FileKind::Document { document_type, .. }) => {
                Some(document_type.clone().unwrap_or_default())
            }
            _ => None,
        };
        if self.out.is_json {
            for entry in entries {
                let mut json = json!({"name": entry.name, "directory": entry.is_directory});
                if let Some(file) = entry.file.filter(|_| !entry.is_directory) {
                    json["size"] = file.size.into();
                    json["time"] = file.time.into();
                }
                if let Some(FileKind::Document { id, document_type }) = entry.kind {
                    json["document"] = true.into();
                    json["id"] = id.map(|id| id.to_string()).into();
                    json["type"] = document_type.into();
                } else if entry.kind == Some(FileKind::Other) {
                    json["document"] = false.into();
                }
                self.out.json(json)?;
            }
            return Ok(());
        }
        let width = entries.iter().map(|e| e.name.chars().count()).max();
        let width = width.unwrap_or(0).min(40);
        for entry in entries {
            let slash = if entry.is_directory { "/" } else { "" };
            let name = match entry.is_directory {
                true => self.out.color(Color::Cyan, &entry.name),
                false => safe(&entry.name).into_owned(),
            };
            let Some(file) = entry.file.filter(|_| is_long) else {
                self.out.line(format!("{name}{slash}"))?;
                continue;
            };
            let time = format_time(file.time).unwrap_or_default();
            let size = match entry.is_directory {
                true => String::new(),
                false => size(file.size),
            };
            let kind = kind(&entry).unwrap_or_default();
            let padding = " ".repeat(match kind.is_empty() {
                true => 0,
                false => width.saturating_sub(entry.name.chars().count() + slash.len()) + 2,
            });
            let kind = self.out.dim(&kind);
            self.out.line(format!(
                "{size:>9}  {time:20}  {name}{slash}{padding}{kind}"
            ))?;
        }
        Ok(())
    }

    fn node_line(&self, view: &View, node: &Node, depth: usize) -> String {
        let mut parts = vec![];
        if let Some(name) = node.get_name() {
            parts.push(self.out.bold(name));
        }
        if node.type_id.is_some() {
            parts.push(self.out.color(Color::Cyan, &view.type_name(node.type_id)));
        }
        for tag in &node.tags {
            let tag = format!("[{}]", view.tag_name(*tag));
            parts.push(self.out.color(Color::Yellow, &tag));
        }
        for attribute in node.attributes.iter() {
            let name = view.attribute_name(attribute.key);
            let name = self.out.dim(&format!("{name}="));
            parts.push(format!(
                "{name}{}",
                safe(&with_unit(
                    short(view.nodes(), &attribute.value),
                    node,
                    attribute.key
                ))
            ));
        }
        parts.push(self.out.dim(&format!("#{}", node.id)));
        format!("{}{}", "  ".repeat(depth), parts.join("  "))
    }

    /// A node and those below it, each on one line, and before those in it
    pub fn tree(&self, text: &str, version: Option<&str>, depth: Option<usize>) -> Result<()> {
        let (view, top) = self.view(text, version)?;
        self.each_node(&view, top, |node, level| {
            if self.out.is_json {
                self.out
                    .json(json::node(&view, node, Contents::Sizes)?.into())?;
            } else {
                self.out.line(self.node_line(&view, node, level))?;
            }
            Ok(depth.is_none_or(|depth| level < depth))
        })
    }

    /// Those below a node are only visited if the function returns true
    pub fn each_node(
        &self,
        view: &View,
        top: NodeId,
        mut visit: impl FnMut(&Node, usize) -> Result<bool>,
    ) -> Result<()> {
        // Not recursive, since the tree can be deeper than the stack
        let mut nodes = vec![(top, 0)];
        while let Some((id, depth)) = nodes.pop() {
            if let Some(node) = view.get(id)
                && visit(node, depth)?
            {
                nodes.extend(node.children.iter().rev().map(|child| (*child, depth + 1)));
            }
        }
        Ok(())
    }

    /// One node, or one of its attributes
    pub fn cat(&self, text: &str, attribute: Option<&str>, version: Option<&str>) -> Result<()> {
        let (view, id) = self.view(text, version)?;
        let node = view.get(id).expect("it was just found");
        if let Some(name) = attribute {
            let key = view.nodes().attribute_names.get_index(name);
            let value = key.and_then(|key| Some((key, node.get_attribute(key)?)));
            let missing = || Failure::new(Kind::NotFound, format!("there is no {name}"));
            let (key, value) = value.ok_or_else(missing)?;
            if self.out.is_json {
                let json = json::attribute(view.nodes(), node, key, Contents::All)?;
                return self.out.json(json);
            }
            return self.print_value(view.nodes(), value);
        }
        if self.out.is_json {
            let mut json = json::node(&view, node, Contents::Sizes)?;
            json.insert("path".to_string(), path_of(view.nodes(), id).into());
            return self.out.json(json.into());
        }
        let mut lines = vec![("id".to_string(), format!("#{id}"))];
        let mut add = |name: &str, value: String| lines.push((name.to_string(), value));
        if let Some(path) = path_of(view.nodes(), id) {
            add("path", path);
        }
        if let Some(name) = node.get_name() {
            add("name", name.to_string());
        }
        if node.type_id.is_some() {
            add("type", view.type_name(node.type_id));
        }
        if !node.tags.is_empty() {
            let tags: Vec<_> = node.tags.iter().map(|t| view.tag_name(*t)).collect();
            add("tags", tags.join(", "));
        }
        if !node.children.is_empty() {
            add("children", node.children.len().to_string());
        }
        let fields = lines.len();
        for attribute in node.attributes.iter() {
            let name = view.attribute_name(attribute.key);
            let value = describe_value(view.nodes(), &attribute.value);
            lines.push((name, with_unit(value, node, attribute.key)));
        }
        let width = lines
            .iter()
            .map(|(name, _)| safe(name).chars().count())
            .max();
        let width = width.unwrap_or(0).min(20);
        for (i, (name, value)) in lines.iter().enumerate() {
            if i == fields {
                self.out.line("")?;
            }
            let padding = " ".repeat(width.saturating_sub(safe(name).chars().count()));
            let name = match i < fields {
                true => self.out.dim(name),
                false => self.out.color(Color::Cyan, name),
            };
            // The other lines of a text are below the first one
            let value = safe_lines(value).replace('\n', &format!("\n{}", " ".repeat(width + 2)));
            self.out.line(format!("{name}{padding}  {value}"))?;
        }
        let comments = view.nodes().discussions(id);
        if !comments.is_empty() {
            self.out.line("")?;
        }
        for (depth, comment) in comments {
            self.out.line(self.comment_line(depth, comment))?;
        }
        Ok(())
    }

    /// A value as it is, for other programs
    /// Only the value, so that scripts can read it. The unit is in the JSON.
    fn print_value(&self, nodes: &NodeStore, value: &AttributeValue) -> Result<()> {
        let data = match value {
            AttributeValue::Binary(data) => data,
            AttributeValue::Image(image) => &image.data,
            AttributeValue::Array(_) => {
                return Err(Failure::usage("an array can only be printed with --json"));
            }
            value => {
                let text = match value {
                    // As it can be written again
                    AttributeValue::Reference(r) => reference_target(nodes, r),
                    value => value.to_string(),
                };
                return match self.out.is_terminal() {
                    true => self.out.line(safe_lines(&text)),
                    false => self.out.line(text),
                };
            }
        };
        match self.out.is_terminal() {
            true => Err(Failure::usage(
                "this isn't a text. Write it to a file with >",
            )),
            false => self.out.bytes(data),
        }
    }

    pub fn log(&self, document: &str, count: Option<usize>, with_edits: bool) -> Result<()> {
        let document = Address::parse_document(document)?;
        let doc = self.open(&document)?;
        let view = doc.view();
        let timeline = doc.timeline();
        for entry in doc.log(count.unwrap_or(usize::MAX)) {
            let edits = match &entry.range {
                Some(range) if with_edits && !entry.is_beginning => {
                    json::edits(&view, timeline.operations(range.clone()))
                }
                _ => vec![],
            };
            self.print_entry(&view, &entry, with_edits.then_some(edits))?;
        }
        Ok(())
    }

    /// A transaction, and what it did if that is wanted
    pub fn print_entry(
        &self,
        view: &View,
        entry: &binc_repo::LogEntry,
        edits: Option<Vec<(Option<NodeId>, String)>>,
    ) -> Result<()> {
        if self.out.is_json {
            let mut json = json::entry(view, entry);
            if let Some(edits) = edits {
                let edit = |(node, text): (Option<NodeId>, String)| json!({"node": node.map(|id| id.index()), "text": text});
                let edits: Vec<_> = edits.into_iter().map(edit).collect();
                json.insert("changes".to_string(), edits.into());
            }
            return self.out.json(json.into());
        }
        let revision = entry
            .range
            .as_ref()
            .map_or(String::new(), |r| r.end.to_string());
        let mut parts = vec![format!("{revision:>6}")];
        let time = format_time(entry.info.time).unwrap_or_default();
        parts.push(self.out.dim(&format!("{time:20}")));
        if !entry.info.author.is_empty() {
            parts.push(self.out.color(Color::Cyan, &entry.info.author));
        }
        let text = describe_edits(view, entry);
        parts.push(match entry.is_snapshot {
            true => self.out.color(Color::Yellow, &text),
            false => safe(&text).into_owned(),
        });
        self.out.line(parts.join("  "))?;
        for (_, text) in edits.unwrap_or_default() {
            self.out.line(format!("          {}", safe(&text)))?;
        }
        Ok(())
    }

    /// What is different between two versions of a document, or between two documents
    pub fn diff(
        &self,
        document: &str,
        other: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<()> {
        let doc = self.open(&Address::parse_document(document)?)?;
        let (old, new) = match other {
            Some(other) => {
                let other = self.open(&Address::parse_document(other)?)?;
                (view_at(&doc, from)?, view_at(&other, to)?)
            }
            None => {
                let mut timeline = doc.timeline();
                let end = find_version(&timeline, to.unwrap_or("now"))?;
                let from = match from {
                    Some(from) => find_version(&timeline, from)?,
                    None => {
                        // Since the last snapshot, or all of it
                        let ends = timeline.snapshots().into_iter();
                        let mut ends = ends.filter_map(|s| Some(s.range?.end));
                        // For a snapshot, that is since the one before it
                        let is_before = |e: &usize| *e < end || (to.is_none() && *e == end);
                        ends.rfind(is_before).unwrap_or(0)
                    }
                };
                (timeline.view_at(from), timeline.view_at(end))
            }
        };
        for (id, difference) in binc::diff::compare(old.nodes(), new.nodes()) {
            if self.out.is_json {
                let json = json::difference(&old, &new, id, &difference);
                self.out.json(json.into())?;
                continue;
            }
            let (text, kind) = describe_difference(&old, &new, id, &difference);
            let color = match kind {
                changes::Kind::Added => Color::Green,
                changes::Kind::Removed => Color::Red,
                changes::Kind::Changed => Color::Yellow,
            };
            self.out.line(self.out.color(color, &text))?;
        }
        Ok(())
    }

    /// The servers that were used, and as whom
    pub fn servers(&self) -> Result<()> {
        for server in crate::tui::servers(&self.logins) {
            let person = self.logins.name(&server);
            if self.out.is_json {
                let person = person.map_or(Value::Null, Value::from);
                self.out
                    .json(json!({"address": server, "person": person}))?;
                continue;
            }
            let person = person.map_or(String::new(), |p| format!("  {}", self.out.dim(&p)));
            self.out.line(format!("{}{person}", safe(&server)))?;
        }
        Ok(())
    }
}

/// The name for a copy in a folder
pub fn file_name(document: &str) -> Option<String> {
    match is_url(document) {
        true => {
            let name = document.trim_end_matches('/').rsplit('/').next()?;
            (document.matches('/').count() > 2).then_some(name.to_string())
        }
        false => Some(Path::new(document).file_name()?.to_str()?.to_string()),
    }
}
