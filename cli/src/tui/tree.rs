//! A document as a tree, with the details of the selected node. Changes by others appear at once, and glow for a moment.

use super::Event;
use super::picture::Picture;
use super::style::{self, accent, dim, panel, scroll, short};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::{DocHandle, Location, LoginInfo, Presence, ServerStatus, View};
use binc_view::search::{self, Query};
use binc_view::tree::{Row, ancestors, title, visible_rows};
use binc_view::values::{Table, is_picture, table};
use ratatui::layout::Size;
use ratatui::prelude::*;
use ratatui::widgets::{Paragraph, Wrap};
use ratatui_image::picker::Picker;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

const ROOT: NodeId = NodeId::ROOT_NODE;
/// A small document is shown completely at first
const SMALL: usize = 200;
/// More characters than a row has
const NAME: usize = 300;
/// Where the name is in the spans of a row
const NAME_SPAN: usize = 2;
/// How much of a long text is shown in the details
const TEXT: usize = 4000;
/// How many comments are shown on a node
const COMMENTS: usize = 200;

/// What a node is called: its name, or the first text in it, or its id
fn name(node: &Node) -> String {
    match title(node) {
        Some(text) => short(text, NAME),
        None => format!("#{}", node.id),
    }
}

/// The part of a row that is the same whether it is selected or not
fn row_spans(
    view: &View,
    row: Row,
    title: &str,
    is_expanded: bool,
    width: usize,
) -> Vec<Span<'static>> {
    let Some(node) = view.get(row.id) else {
        // It was removed just now
        return vec![];
    };
    // A very deep tree would leave no space for the names
    let widest = width / 2;
    let indent = match row.depth * 2 {
        indent if indent <= widest => " ".repeat(indent),
        _ => {
            let depth = format!("…{} ", row.depth);
            format!("{}{depth}", " ".repeat(widest.saturating_sub(depth.len())))
        }
    };
    let icon = match (node.children.is_empty(), is_expanded) {
        (true, _) => "• ",
        (false, true) => "▾ ",
        (false, false) => "▸ ",
    };
    let is_untitled_root = node.id.is_root() && node.get_name().is_none();
    let name = if is_untitled_root {
        title.to_string()
    } else {
        name(node)
    };
    let mut spans = vec![
        Span::raw(indent),
        Span::styled(icon, dim()),
        Span::raw(name),
    ];
    if node.type_id.is_some() {
        let kind = short(&view.type_name(node.type_id), 40);
        spans.push(Span::styled(format!("  {kind}"), accent().patch(dim())));
    }
    if !is_expanded && !node.children.is_empty() {
        spans.push(Span::styled(format!("  {}", node.children.len()), dim()));
    }
    spans
}

/// The first nodes of a document
pub fn outline(view: &View, title: &str) -> Vec<Line<'static>> {
    let is_expanded = |row: Row| row.depth < 2;
    let rows = visible_rows(view, is_expanded, 100).into_iter();
    rows.map(|row| row_spans(view, row, title, is_expanded(row), 60).into())
        .collect()
}

/// Break a text into lines that are not wider than this, between words if possible
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    let mut line_width = 0;
    for c in text.chars() {
        let char_width = Span::raw(c.to_string()).width();
        if line_width + char_width > width && !line.is_empty() {
            let rest = match line.rfind(' ') {
                Some(space) if c != ' ' => line.split_off(space + 1),
                _ => String::new(),
            };
            line_width = Span::raw(rest.as_str()).width();
            lines.push(std::mem::replace(&mut line, rest));
            // The space between two words is where the line ends
            if c == ' ' {
                continue;
            }
        }
        line.push(c);
        line_width += char_width;
    }
    lines.push(line);
    lines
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
fn details(view: &View, node: &Node, width: usize) -> (Vec<Line<'static>>, Option<AttributeValue>) {
    let mut lines: Vec<Line> = vec![];
    let mut values = vec![("id".to_string(), node.id.to_string())];
    if node.type_id.is_some() {
        values.push((
            "type".to_string(),
            short(&view.type_name(node.type_id), NAME),
        ));
    }
    if !node.children.is_empty() {
        values.push(("children".to_string(), node.children.len().to_string()));
    }
    if !node.tags.is_empty() {
        let tags = node.tags.iter().map(|t| short(&view.tag_name(*t), 40));
        values.push(("tags".to_string(), tags.collect::<Vec<_>>().join(", ")));
    }
    let own = values.len();
    let mut image = None;
    for attribute in node.attributes.iter() {
        let text = match &attribute.value {
            AttributeValue::String(text) => short_lines(text),
            AttributeValue::Bool(true) => "✔ true".to_string(),
            AttributeValue::Bool(false) => "✘ false".to_string(),
            value => {
                let text = short(&value.to_string(), TEXT);
                if is_picture(value) {
                    image.get_or_insert_with(|| value.clone());
                    text
                } else if let AttributeValue::Array(array) = value {
                    format!("{text}\n{}", table_text(&table(array)))
                } else {
                    text
                }
            }
        };
        values.push((short(&view.attribute_name(attribute.key), 40), text));
    }
    let keys = values.iter().map(|(key, _)| key.chars().count());
    let column = keys.max().unwrap_or(0).min(16) + 2;
    for (i, (key, text)) in values.into_iter().enumerate() {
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
    }
    comment_lines(view, node.id, width, &mut lines);
    (lines, image)
}

/// The comments on a node, with the answers below them
fn comment_lines(view: &View, node: NodeId, width: usize, lines: &mut Vec<Line<'static>>) {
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

pub struct Tree {
    doc: DocHandle,
    events: Receiver<binc_repo::Event>,
    sender: Sender<Event>,
    /// The name of the document
    title: String,
    /// What the others see as the name of this user
    user: String,
    /// False until something of the document is there
    is_received: bool,
    rows: Vec<Row>,
    expanded: HashSet<NodeId>,
    selected: usize,
    top: usize,
    /// Where the rows are, for the mouse
    area: Rect,
    /// The rows as they were drawn last, to find out what others have changed
    drawn: HashMap<NodeId, String>,
    glowing: HashMap<NodeId, Instant>,
    people: Vec<Presence>,
    /// The node that the others know as selected
    told: Option<NodeId>,
    message: Option<String>,
    /// Instead of the tree, if there is only space for one of them
    show_details: bool,
    details_top: u16,
    picture: Option<Picture>,
    opened: Instant,
    query: Query,
    /// The nodes that match, in the order of the tree
    found: Vec<NodeId>,
    /// The same, for drawing
    is_found: HashSet<NodeId>,
    /// The selection and the nodes that were expanded before somebody began to search
    before_search: Option<(Option<NodeId>, HashSet<NodeId>)>,
}

impl Tree {
    pub fn new(doc: DocHandle, title: &str, user: &str, sender: Sender<Event>) -> Tree {
        let events = doc.subscribe();
        let wake_up = sender.clone();
        doc.on_event(move || _ = wake_up.send(Event::Document));
        let mut tree = Tree {
            message: doc.notice().map(|n| n.to_string()),
            doc,
            events,
            sender,
            title: short(title, 100),
            user: user.to_string(),
            is_received: false,
            rows: vec![],
            expanded: HashSet::from([ROOT]),
            selected: 0,
            top: 0,
            area: Rect::ZERO,
            drawn: HashMap::new(),
            glowing: HashMap::new(),
            people: vec![],
            told: None,
            show_details: false,
            details_top: 0,
            picture: None,
            opened: Instant::now(),
            query: Query::default(),
            found: vec![],
            is_found: HashSet::new(),
            before_search: None,
        };
        tree.refresh();
        tree
    }

    /// Look at what happened to the document
    pub fn update(&mut self) {
        let mut has_changed = false;
        while let Ok(event) = self.events.try_recv() {
            match event {
                binc_repo::Event::Changed => has_changed = true,
                binc_repo::Event::People => self.people = self.doc.people(),
                binc_repo::Event::Rejected { reason } => {
                    self.message = Some(format!("The server didn't accept a change: {reason}"));
                }
                _ => {}
            }
        }
        if !has_changed {
            return;
        }
        let was_received = self.is_received;
        let old_rows = self.refresh();
        if was_received {
            self.find_changes(&old_rows);
        }
    }

    /// Let those rows on the screen glow that others have changed. The rest of the document can be large.
    fn find_changes(&mut self, old_rows: &[Row]) {
        let view = self.doc.view();
        let now = Instant::now();
        let (start, height) = (self.top, usize::from(self.area.height));
        for row in self.rows.iter().skip(start).take(height) {
            let has_changed = match self.drawn.get(&row.id) {
                Some(old) => *old != self.text(&view, *row),
                None => !old_rows.iter().any(|old| old.id == row.id),
            };
            if has_changed {
                self.glowing.insert(row.id, now);
            }
        }
    }

    fn text(&self, view: &View, row: Row) -> String {
        let expanded = self.expanded.contains(&row.id);
        let width = self.area.width.into();
        let spans = row_spans(view, row, &self.title, expanded, width);
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    /// Find out which rows there are. Returns the ones before.
    fn refresh(&mut self) -> Vec<Row> {
        // Views are never kept, or every change would have to copy the document
        let view = self.doc.view();
        if !self.is_received && view.nodes().len() > 1 {
            self.is_received = true;
            if view.nodes().len() <= SMALL {
                self.expanded.extend(view.nodes().nodes().map(|n| n.id));
            }
        }
        let selected = self.selected_id();
        let rows = visible_rows(&view, |row| self.expanded.contains(&row.id), usize::MAX);
        let old_rows = std::mem::replace(&mut self.rows, rows);
        // Without the node, the selection stays where it is
        let same = selected.and_then(|id| self.rows.iter().position(|r| r.id == id));
        self.selected = same.unwrap_or(self.selected).min(self.rows.len() - 1);
        old_rows
    }

    fn selected_id(&self) -> Option<NodeId> {
        self.rows.get(self.selected).map(|row| row.id)
    }

    /// Select a node, and expand everything above it
    fn go_to(&mut self, id: NodeId) {
        let view = self.doc.view();
        self.expanded.extend(ancestors(&view, id));
        drop(view);
        self.refresh();
        if let Some(index) = self.rows.iter().position(|row| row.id == id) {
            self.select(index);
        }
    }

    /// Somebody begins to type what to search for
    pub fn start_search(&mut self) {
        self.before_search = Some((self.selected_id(), self.expanded.clone()));
    }

    /// Go to the first node that matches, from where the search began
    pub fn search(&mut self, query: Query) {
        let Some((selected, expanded)) = self.before_search.clone() else {
            return;
        };
        self.expanded = expanded;
        self.query = query;
        let index = self.find(selected.unwrap_or(ROOT));
        // From the start again, if there is nothing after it
        let next = self.found.get(index).or(self.found.first());
        self.go_to(next.copied().or(selected).unwrap_or(ROOT));
    }

    /// Search, and return the number of matches before a node
    fn find(&mut self, at: NodeId) -> usize {
        let (found, before) = search::find(&self.doc.view(), &self.query, at);
        self.is_found = found.iter().copied().collect();
        self.found = found;
        before
    }

    /// Go to another match. The document may have changed, so this searches again.
    pub fn next_match(&mut self, is_forward: bool) {
        let selected = self.selected_id().unwrap_or(ROOT);
        let before = self.find(selected);
        let count = self.found.len();
        if count == 0 {
            return;
        }
        let is_match = self.found.get(before) == Some(&selected);
        let next = match is_forward {
            true => before + usize::from(is_match),
            false => before + count - 1,
        };
        self.go_to(self.found[next % count]);
    }

    /// The typing is over. Without `keep`, everything is as it was before.
    pub fn end_search(&mut self, keep: bool) {
        if let Some((selected, expanded)) = self.before_search.take()
            && !keep
        {
            self.forget_search();
            self.expanded = expanded;
            self.go_to(selected.unwrap_or(ROOT));
        }
    }

    /// Stop showing what was found. Returns whether something was.
    pub fn forget_search(&mut self) -> bool {
        self.found.clear();
        self.is_found.clear();
        !std::mem::take(&mut self.query).is_empty()
    }

    /// Which match is selected, and how many there are
    pub fn found(&self) -> Option<(Option<usize>, usize)> {
        let selected = self.selected_id();
        let index = self.found.iter().position(|id| Some(*id) == selected);
        (!self.query.is_empty()).then_some((index, self.found.len()))
    }

    /// What the server needs, if nobody is logged in there any more
    pub fn login_needed(&self) -> Option<Box<LoginInfo>> {
        match self.doc.location() {
            Location::Server {
                status: ServerStatus::LoginNeeded(info),
                ..
            } => Some(info),
            _ => None,
        }
    }

    fn select(&mut self, index: usize) {
        self.selected = index.min(self.rows.len() - 1);
        self.details_top = 0;
    }

    /// Move the selection by a number of rows
    pub fn go(&mut self, distance: isize) {
        self.select(self.selected.saturating_add_signed(distance));
    }

    pub fn page(&self) -> isize {
        isize::from(self.area.height.max(2) as i16) - 1
    }

    pub fn go_to_start(&mut self) {
        self.select(0);
    }

    pub fn go_to_end(&mut self) {
        self.select(usize::MAX);
    }

    fn has_children(&self, id: NodeId) -> bool {
        let view = self.doc.view();
        view.get(id).is_some_and(|node| !node.children.is_empty())
    }

    pub fn toggle(&mut self) {
        let Some(id) = self.selected_id() else {
            return;
        };
        if !self.expanded.remove(&id) && self.has_children(id) {
            self.expanded.insert(id);
        }
        self.refresh();
    }

    /// Show the children, or go to the first one
    pub fn right(&mut self) {
        match self.selected_id() {
            Some(id) if self.has_children(id) => match self.expanded.contains(&id) {
                true => self.go(1),
                false => self.toggle(),
            },
            _ => {}
        }
    }

    /// Hide the children, or go to the parent. Returns false if there is none.
    pub fn left(&mut self) -> bool {
        let Some(row) = self.rows.get(self.selected).copied() else {
            return false;
        };
        if row.depth > 0 && self.expanded.contains(&row.id) && self.has_children(row.id) {
            self.toggle();
            return true;
        }
        let mut parent = self.rows[..self.selected].iter();
        let parent = parent.rposition(|r| r.depth < row.depth);
        parent.map(|index| self.select(index)).is_some()
    }

    pub fn expand_all(&mut self) {
        let view = self.doc.view();
        self.expanded = view.nodes().nodes().map(|n| n.id).collect();
        self.refresh();
    }

    pub fn collapse_all(&mut self) {
        // The selection goes to the node next to the root that has it
        let start = self.rows.iter().take(self.selected + 1);
        self.selected = start.clone().rposition(|r| r.depth <= 1).unwrap_or(0);
        self.expanded = HashSet::from([ROOT]);
        self.refresh();
    }

    pub fn toggle_details(&mut self) {
        self.show_details = !self.show_details;
    }

    pub fn scroll_details(&mut self, distance: i16) {
        self.details_top = self.details_top.saturating_add_signed(distance);
    }

    /// A click on the row that is selected already shows or hides its children
    pub fn click(&mut self, position: Position) {
        if !self.area.contains(position) {
            return;
        }
        let index = self.top + usize::from(position.y - self.area.y);
        if index == self.selected {
            self.toggle();
        } else if index < self.rows.len() {
            self.select(index);
        }
    }

    pub fn set_picture(&mut self, picture: Picture) {
        self.picture = Some(picture);
    }

    /// Something that the user should know, for the line at the bottom
    pub fn message(&self) -> Option<String> {
        let status = match self.doc.location() {
            Location::Server { status, .. } => status,
            _ => ServerStatus::Live,
        };
        match status {
            ServerStatus::Offline(reason) => Some(format!("{reason}. Trying again")),
            ServerStatus::Failed(reason) => Some(reason),
            ServerStatus::LoginNeeded(_) => {
                Some("The server wants you to log in. Press L for that".to_string())
            }
            _ => self.message.clone(),
        }
    }

    /// When to draw again, although nothing happens
    pub fn next_frame(&self) -> Option<Duration> {
        let is_waiting = matches!(self.status(), Some((_, _, true)));
        let is_waiting = is_waiting || self.picture.as_ref().is_some_and(|p| p.result.is_none());
        let is_busy = is_waiting || !self.glowing.is_empty();
        is_busy.then_some(Duration::from_millis(80))
    }

    /// A text and a colour, and whether it is still going on
    fn status(&self) -> Option<(String, Color, bool)> {
        let Location::Server {
            status, pending, ..
        } = self.doc.location()
        else {
            return None;
        };
        let waiting = match pending {
            0 => String::new(),
            n => format!(", {n} changes wait"),
        };
        Some(match status {
            ServerStatus::Live => (format!("● live{waiting}"), Color::Green, false),
            ServerStatus::Opening => {
                let spinner = style::spinner(self.opened.elapsed());
                (format!("{spinner} opening"), Color::Yellow, true)
            }
            ServerStatus::Offline(_) => (format!("○ no connection{waiting}"), Color::Yellow, false),
            ServerStatus::Failed(_) => ("○ failed".to_string(), Color::Red, false),
            ServerStatus::LoginNeeded(_) => ("○ login needed".to_string(), Color::Red, false),
        })
    }

    /// The right side of the title
    pub fn status_line(&self, is_narrow: bool) -> Line<'static> {
        let mut spans = vec![];
        let shown = if is_narrow { 1 } else { 5 };
        for person in self.people.iter().take(shown) {
            let name = format!("◆ {}  ", style::person_name(person));
            spans.push(Span::styled(name, style::person_color(person)));
        }
        if self.people.len() > shown {
            let more = format!("+{}  ", self.people.len() - shown);
            spans.push(Span::styled(more, dim()));
        }
        if !is_narrow {
            let count = self.doc.view().nodes().len();
            spans.push(Span::styled(format!("{count} nodes  "), dim()));
        }
        if let Some((text, color, _)) = self.status() {
            spans.push(Span::styled(text, color));
        }
        spans.into()
    }

    fn tell_others(&mut self) {
        let selected = self.selected_id();
        if self.told != selected {
            self.told = selected;
            self.doc.set_presence(&self.user, selected.as_slice());
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, picker: &Picker) {
        self.tell_others();
        self.glowing
            .retain(|_, since| since.elapsed() < style::GLOW);
        let [left, right] = match (style::two_panels(area), self.show_details) {
            (Some(panels), _) => panels,
            (None, false) => [area, Rect::ZERO],
            (None, true) => [Rect::ZERO, area],
        };
        let view = self.doc.view();
        if !left.is_empty() {
            self.draw_rows(frame, left, &view);
        }
        if !right.is_empty() {
            self.draw_details(frame, right, &view, picker);
        }
    }

    fn draw_rows(&mut self, frame: &mut Frame, area: Rect, view: &View) {
        let block = panel("");
        self.area = block.inner(area);
        let height = usize::from(self.area.height);
        self.top = scroll(self.top, self.selected, height, self.rows.len());
        if self.rows.len() > height {
            let position = format!(" {} / {} ", self.selected + 1, self.rows.len());
            let position = Line::styled(position, dim()).right_aligned();
            frame.render_widget(block.title_bottom(position), area);
        } else {
            frame.render_widget(block, area);
        }

        self.drawn.clear();
        let buffer = frame.buffer_mut();
        let rows = self.rows.iter().enumerate().skip(self.top).take(height);
        for (y, (index, row)) in (self.area.y..).zip(rows) {
            let is_expanded = self.expanded.contains(&row.id);
            let width = self.area.width;
            let mut spans = row_spans(view, *row, &self.title, is_expanded, width.into());
            let text = spans.iter().map(|s| s.content.as_ref()).collect();
            self.drawn.insert(row.id, text);
            if self.is_found.contains(&row.id)
                && let Some(name) = spans.get_mut(NAME_SPAN)
            {
                name.style = Color::Yellow.into();
            }
            for person in self.people.iter().filter(|p| p.nodes.contains(&row.id)) {
                let name = format!("  ◆ {}", style::person_name(person));
                spans.push(Span::styled(name, style::person_color(person)));
            }
            buffer.set_line(self.area.x, y, &spans.into(), width);
            let line = Rect::new(self.area.x, y, width, 1);
            if let Some(since) = self.glowing.get(&row.id) {
                buffer.set_style(line, style::glow(since.elapsed()));
            }
            if index == self.selected {
                buffer.set_style(line, style::selected());
            }
        }
    }

    fn draw_details(&mut self, frame: &mut Frame, area: Rect, view: &View, picker: &Picker) {
        let node = self.selected_id().and_then(|id| view.get(id));
        let Some(node) = node else {
            return frame.render_widget(panel(""), area);
        };
        let is_untitled_root = node.id.is_root() && node.get_name().is_none();
        let title = match is_untitled_root {
            true => self.title.clone(),
            false => name(node),
        };
        let title = short(&title, area.width.saturating_sub(6).into());
        let block = panel(&title);
        let inner = block.inner(area).inner(Margin::new(1, 0));

        let (lines, image) = details(view, node, inner.width.into());
        let count = lines.len().min(u16::MAX.into()) as u16;
        // A picture gets what is left, but at least a third
        let text_height = match image {
            Some(_) => count.min(inner.height - (inner.height / 3).max(8).min(inner.height / 2)),
            None => inner.height,
        };
        self.details_top = self.details_top.min(count.saturating_sub(text_height));
        let hidden = count.saturating_sub(text_height) - self.details_top;
        let block = match hidden {
            0 => block,
            _ => {
                let text = Line::styled(format!(" J: {hidden} more lines "), accent());
                block.title_bottom(text.right_aligned())
            }
        };
        frame.render_widget(block, area);
        let [text_area, below] =
            Layout::vertical([Constraint::Length(text_height), Constraint::Fill(1)]).areas(inner);
        let text = Paragraph::new(lines).scroll((self.details_top, 0));
        frame.render_widget(text, text_area);

        let below = below.inner(Margin::new(0, 1));
        if let Some(image) = image.filter(|_| !below.is_empty()) {
            self.draw_picture(frame, below, image, picker);
        }
    }

    fn draw_picture(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        image: AttributeValue,
        picker: &Picker,
    ) {
        // One line below for the size
        let [area, line] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
        let space = Size::new(area.width, area.height);
        if area.is_empty() {
            return;
        }
        if !self.picture.as_ref().is_some_and(|p| p.is(&image, space)) {
            self.picture = Some(Picture::new(image.clone(), space));
            let (picker, sender) = (picker.clone(), self.sender.clone());
            std::thread::spawn(move || {
                _ = sender.send(Event::Picture(Picture::draw(&picker, image, space)));
            });
        }
        match self.picture.as_ref().and_then(|p| p.result.as_ref()) {
            Some(Ok((width, height, protocol))) => {
                frame.render_widget(ratatui_image::Image::new(protocol), area);
                let text = format!("{width} by {height} pixels");
                frame.render_widget(Line::styled(text, dim()), line);
            }
            Some(Err(reason)) => {
                let text = Paragraph::new(short(reason, 200)).style(Color::Red);
                frame.render_widget(text.wrap(Wrap { trim: true }), area);
            }
            None => frame.render_widget(style::spinner(self.opened.elapsed()), line),
        }
    }
}

#[cfg(test)]
mod tests;
