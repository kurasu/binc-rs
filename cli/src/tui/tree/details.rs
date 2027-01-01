//! What is next to the tree: the attributes and the comments of the selected node

use crate::tui::style::{self, accent, dim, short, wrap};
use binc::attributes::AttributeValue;
use binc::comments::CommentId;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::View;
use binc_view::units::{describe_attribute, digits_of};
use binc_view::values::{Table, is_picture, table};
use ratatui::prelude::*;
use std::ops::Range;
use std::time::{Duration, SystemTime};

/// More characters than a row has
const NAME: usize = 300;
/// How much of a long text is shown
const TEXT: usize = 4000;
/// How many comments are shown on a node
const COMMENTS: usize = 200;

/// Something that can be selected and changed
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Field {
    Type,
    Tags,
    /// With its name
    Attribute(String),
    Comment(CommentId),
    /// Another document to which this one refers. The root has them.
    Source(usize),
}

pub struct Details {
    pub lines: Vec<Line<'static>>,
    /// With the lines that belong to it
    pub fields: Vec<(Field, Range<usize>)>,
    /// The first image, or array that looks like one
    pub image: Option<AttributeValue>,
}

/// The start of an array, with the columns below each other
fn table_text(array: &Table) -> String {
    let [more_rows, more_columns] = array.more;
    let count = array.rows.first().map_or(0, Vec::len);
    let widths: Vec<usize> = (0..count)
        .map(|i| array.rows.iter().map(|row| row[i].len()).max())
        .map(Option::unwrap_or_default)
        .collect();
    let mut lines = vec![];
    for row in &array.rows {
        let cells = row.iter().zip(&widths).map(|(c, w)| format!("{c:>w$}"));
        let mut line = cells.collect::<Vec<_>>().join("  ");
        if more_columns {
            line += "  …";
        }
        lines.push(line);
    }
    if more_rows {
        lines.push("…".to_string());
    }
    lines.join("\n")
}

/// The name and the kind, the attributes, and the first image, or array that looks like one
pub fn details(view: &View, node: &Node, width: usize) -> Details {
    let mut lines: Vec<Line> = vec![];
    let mut fields = vec![];
    let mut values = vec![("id".to_string(), node.id.to_string(), None)];
    if node.type_id.is_some() {
        values.push((
            "type".to_string(),
            short(&view.type_name(node.type_id), NAME),
            Some(Field::Type),
        ));
    }
    if !node.children.is_empty() {
        values.push((
            "children".to_string(),
            node.children.len().to_string(),
            None,
        ));
    }
    if !node.tags.is_empty() {
        let tags = node.tags.iter().map(|t| short(&view.tag_name(*t), 40));
        values.push((
            "tags".to_string(),
            tags.collect::<Vec<_>>().join(", "),
            Some(Field::Tags),
        ));
    }
    if node.id.is_root() {
        for (id, source) in view.nodes().sources() {
            let text = match source.name.as_str() {
                "" => &source.address,
                name => name,
            };
            let name = format!("source {id}");
            values.push((name, short(text, NAME), Some(Field::Source(id))));
        }
    }
    let own = values.len();
    let mut image = None;
    for attribute in node.attributes.iter() {
        let text = match &attribute.value {
            AttributeValue::String(text) => short_lines(text),
            AttributeValue::Text(text) => short_lines(&text.to_string()),
            AttributeValue::Bool(true) => "✔ true".to_string(),
            AttributeValue::Bool(false) => "✘ false".to_string(),
            value => {
                let text = describe_attribute(view.nodes(), node, attribute.key);
                let text = short(&text, TEXT);
                if is_picture(value) {
                    image.get_or_insert_with(|| value.clone());
                    text
                } else if let AttributeValue::Array(array) = value {
                    format!(
                        "{text}\n{}",
                        table_text(&table(array, digits_of(node, attribute.key)))
                    )
                } else {
                    text
                }
            }
        };
        let name = view.attribute_name(attribute.key);
        values.push((short(&name, 40), text, Some(Field::Attribute(name))));
    }
    let keys = values.iter().map(|(key, ..)| key.chars().count());
    let column = keys.max().unwrap_or(0).min(16) + 2;
    for (i, (key, text, field)) in values.into_iter().enumerate() {
        let start = lines.len();
        let style = if i < own { dim() } else { accent() };
        if text.contains('\n') || text.chars().count() + column > width {
            lines.push(Span::styled(key, style).into());
            for line in text
                .split('\n')
                .flat_map(|line| wrap(line, width.saturating_sub(2)))
            {
                lines.push(format!("  {line}").into());
            }
        } else {
            let key = Span::styled(format!("{key:<column$}"), style);
            lines.push(vec![key, Span::raw(text)].into());
        }
        fields.extend(field.map(|field| (field, start..lines.len())));
    }
    let mut details = Details {
        lines,
        fields,
        image,
    };
    comment_lines(view, node.id, width, &mut details);
    details
}

/// The comments on a node, with the answers below them
fn comment_lines(view: &View, node: NodeId, width: usize, details: &mut Details) {
    let lines = &mut details.lines;
    let comments = view.nodes().discussions(node);
    if comments.is_empty() {
        return;
    }
    lines.push(Line::default());
    lines.push(Line::styled("comments", dim()));
    for (depth, comment) in comments.into_iter().take(COMMENTS) {
        // Deeper ones would have no space
        let indent = " ".repeat(2 + 2 * depth.min(4));
        if comment.is_removed {
            lines.push(Line::styled(
                format!("{indent}This comment was removed"),
                dim(),
            ));
            continue;
        }
        let start = lines.len();
        let author = match comment.author.as_str() {
            "" => "Someone".to_string(),
            name => short(name, 30),
        };
        let mut about = String::new();
        if comment.time > 0 {
            let time = Duration::from_millis(comment.time);
            let time = SystemTime::UNIX_EPOCH.checked_add(time);
            about += &time.map_or(String::new(), |t| format!("  {}", style::age(t)));
        }
        if comment.edited > 0 {
            about += "  edited";
        }
        if comment.is_resolved {
            about += "  resolved";
        }
        let author = Span::styled(format!("{indent}{author}"), accent());
        lines.push(vec![author, Span::styled(about, dim())].into());
        let text = short_lines(&comment.text);
        let space = width.saturating_sub(indent.len());
        for line in text.split('\n').flat_map(|line| wrap(line, space)) {
            lines.push(format!("{indent}{line}").into());
        }
        let field = Field::Comment(comment.id);
        details.fields.push((field, start..lines.len()));
    }
}

/// A text that can have many lines, but not too much of it
fn short_lines(text: &str) -> String {
    let lines = text.split('\n').take(TEXT).map(|line| short(line, TEXT));
    let mut length = 0;
    let lines = lines.take_while(|line| {
        length += line.len();
        length < 2 * TEXT
    });
    lines.collect::<Vec<_>>().join("\n")
}
