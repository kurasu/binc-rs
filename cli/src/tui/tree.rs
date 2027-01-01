//! A document as a tree, with the details of the selected node. Changes by others appear at once, and glow for a moment.

use super::Event;
use super::edit::Editor;
use super::picture::Picture;
use super::place::Place;
use super::style::{self, accent, dim, panel, scroll, short, wrap};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::{DocHandle, Location, LoginInfo, Presence, ServerStatus, View};
use binc_view::search::{self, Query};
use binc_view::tree::{Row, ancestors, title, visible_rows};
use details::{Details, Field, details};
use editing::Question;
use history::History;
use ratatui::layout::Size;
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph, Wrap};
use ratatui_image::picker::Picker;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

mod details;
mod editing;
mod history;
mod references;

pub use editing::{Exit, Wish};
pub use history::Found;
pub use references::{Following, Wanted};

const ROOT: NodeId = NodeId::ROOT_NODE;
/// A small document is shown completely at first
const SMALL: usize = 200;
/// More characters than a row has
const NAME: usize = 300;
/// Where the name is in the spans of a row
const NAME_SPAN: usize = 2;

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
    /// A problem, which stays until somebody has seen it
    message: Option<String>,
    /// What was done, until the next key
    info: Option<String>,
    /// The keys are for the details, which are shown instead of the tree if there is only space for one of them
    in_details: bool,
    /// The selected part of the details
    field: Option<Field>,
    /// The details have to scroll to it
    show_field: bool,
    details_top: u16,
    /// Where the lines of the details are, for the mouse, and which parts they belong to
    details_area: Rect,
    field_lines: Vec<(Field, Range<usize>)>,
    editor: Option<Editor>,
    question: Option<Question>,
    /// The source that the question is about
    following: Option<Following>,
    /// Where to go once that is there
    wanted: Option<Wanted>,
    /// While an earlier state is shown
    history: Option<History>,
    /// The node that was picked up, until somebody puts it down
    moving: Option<NodeId>,
    /// Where to go once the document is saved
    exit: Option<Exit>,
    is_saving: bool,
    /// Whether changes that the server doesn't have are stored on this computer
    pub is_stored: bool,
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
            info: None,
            in_details: false,
            field: None,
            show_field: false,
            details_top: 0,
            details_area: Rect::ZERO,
            field_lines: vec![],
            editor: None,
            question: None,
            following: None,
            wanted: None,
            history: None,
            moving: None,
            exit: None,
            is_saving: false,
            is_stored: false,
            picture: None,
            opened: Instant::now(),
            query: Query::default(),
            found: vec![],
            is_found: HashSet::new(),
            before_search: None,
        };
        tree.refresh();
        // It can be from an earlier run
        tree.ask_about_unclear();
        tree
    }

    pub fn document(&self) -> &DocHandle {
        &self.doc
    }

    /// Where the document is now, if that is not this place any more
    pub fn moved_from(&mut self, place: &Place) -> Option<Place> {
        let Location::Server { url, .. } = self.doc.location() else {
            return None;
        };
        let new = Place::parse(&url).ok().filter(|new| new != place)?;
        self.title = short(&new.name(), 100);
        Some(new)
    }

    /// Look at what happened to the document
    pub fn update(&mut self) {
        self.update_document();
        self.go_to_wanted();
    }

    /// Whether the rows are those of the document as it is now
    #[cfg(test)]
    pub fn is_complete(&self) -> bool {
        self.rows.len() > 1 || self.view().nodes().len() == 1
    }

    fn update_document(&mut self) {
        let mut has_changed = false;
        while let Ok(event) = self.events.try_recv() {
            match event {
                binc_repo::Event::Changed | binc_repo::Event::Right => has_changed = true,
                binc_repo::Event::People => self.people = self.doc.people(),
                binc_repo::Event::Rejected { reason } => {
                    self.message = Some(format!("The server didn't accept a change: {reason}"));
                }
                binc_repo::Event::Unclear => self.ask_about_unclear(),
                binc_repo::Event::Status if self.doc.is_gone() => {
                    self.question = Some(Question::Gone);
                }
                _ => {}
            }
        }
        if !has_changed || self.note_change() {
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
        let view = self.view();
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
        let view = self.view();
        if !self.is_received && view.nodes().len() > 1 {
            self.is_received = true;
            if view.nodes().len() <= SMALL {
                self.expanded.extend(view.nodes().nodes().map(|n| n.id));
            }
        }
        self.use_confirmed_ids(&view);
        let selected = self.selected_id();
        let rows = visible_rows(&view, |row| self.expanded.contains(&row.id), usize::MAX);
        let old_rows = std::mem::replace(&mut self.rows, rows);
        // Without the node, the selection stays where it is
        let same = selected.and_then(|id| self.rows.iter().position(|r| r.id == id));
        self.selected = same.unwrap_or(self.selected).min(self.rows.len() - 1);
        drop(view);
        if self.in_details {
            self.keep_field();
        }
        old_rows
    }

    /// New nodes get other ids once the server has confirmed them
    fn use_confirmed_ids(&mut self, view: &View) {
        let changed = |id: &NodeId| view.resolve(*id) != *id;
        for row in self.rows.iter_mut().filter(|row| changed(&row.id)) {
            let old = row.id;
            row.id = view.resolve(old);
            if self.expanded.remove(&old) {
                self.expanded.insert(row.id);
            }
            if self.drawn.remove(&old).is_some() {
                // Without a name, the id is shown, but nobody has changed anything
                let is_expanded = self.expanded.contains(&row.id);
                let width = self.area.width.into();
                let spans = row_spans(view, *row, &self.title, is_expanded, width);
                let text = spans.iter().map(|s| s.content.as_ref()).collect();
                self.drawn.insert(row.id, text);
            }
            if let Some(since) = self.glowing.remove(&old) {
                self.glowing.insert(row.id, since);
            }
        }
        let resolve = |id: &mut NodeId| *id = view.resolve(*id);
        self.moving.iter_mut().for_each(resolve);
        self.found.iter_mut().for_each(resolve);
        if self.is_found.iter().any(changed) {
            self.is_found = self.found.iter().copied().collect();
        }
        if let Some((selected, expanded)) = &mut self.before_search {
            selected.iter_mut().for_each(resolve);
            if expanded.iter().any(changed) {
                *expanded = expanded.iter().map(|id| view.resolve(*id)).collect();
            }
        }
        if let Some(Field::Comment(id)) = &mut self.field {
            *id = view.nodes().resolve_comment(*id);
        }
        if let Some(editor) = &mut self.editor {
            editor.target.resolve(view);
        }
    }

    /// What is on the screen now doesn't glow, because it was done here
    fn remember_rows(&mut self) {
        let view = self.view();
        let height = self.area.height.into();
        let rows = self.rows.iter().skip(self.top).take(height);
        let rows = rows.map(|row| (row.id, self.text(&view, *row)));
        self.drawn = rows.collect();
    }

    fn selected_id(&self) -> Option<NodeId> {
        self.rows.get(self.selected).map(|row| row.id)
    }

    /// Select a node, and expand everything above it
    fn go_to(&mut self, id: NodeId) {
        let view = self.view();
        self.expanded.extend(ancestors(&view, id));
        drop(view);
        self.refresh();
        if let Some(index) = self.rows.iter().position(|row| row.id == id) {
            self.select(index);
        }
    }

    /// Somebody begins to type what to search for
    pub fn start_search(&mut self) {
        self.set_in_details(false);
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
        let (found, before) = search::find(&self.view(), &self.query, at);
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
        self.keep_field();
    }

    /// Move the selection by a number of rows, or in the details
    pub fn go(&mut self, distance: isize) {
        if self.in_details {
            return self.go_in_details(distance);
        }
        self.select(self.selected.saturating_add_signed(distance));
    }

    pub fn page(&self) -> isize {
        isize::from(self.area.height.max(2) as i16) - 1
    }

    fn has_children(&self, id: NodeId) -> bool {
        let view = self.view();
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
        let view = self.view();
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

    pub fn scroll_details(&mut self, distance: i16) {
        self.details_top = self.details_top.saturating_add_signed(distance);
    }

    /// A click on the row that is selected already shows or hides its children
    pub fn click(&mut self, position: Position) {
        self.info = None;
        if self.click_history(position) {
            return;
        }
        if self.details_area.contains(position) {
            let line = usize::from(self.details_top + position.y - self.details_area.y);
            let field = self.field_lines.iter().find(|(_, l)| l.contains(&line));
            self.field = field.map(|(field, _)| field.clone());
            return self.set_in_details(true);
        }
        if !self.area.contains(position) {
            return;
        }
        self.set_in_details(false);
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

    /// Something that the user should know, for the line at the bottom, and whether it is a problem
    pub fn message(&self) -> Option<(String, bool)> {
        if let Some(info) = &self.info {
            return Some((info.clone(), false));
        }
        let status = match self.doc.location() {
            Location::Server { status, .. } => status,
            _ => ServerStatus::Live,
        };
        let problem = match status {
            // One can work on without a connection, and the title says that there is none
            ServerStatus::Offline(reason) if !self.is_received => {
                Some(format!("{reason}. Trying again"))
            }
            ServerStatus::Failed(_) if self.doc.is_gone() => Some(
                "Somebody has removed this document from the server. Press ! to decide".to_string(),
            ),
            ServerStatus::Failed(reason) => Some(reason),
            ServerStatus::LoginNeeded(_) => {
                Some("The server wants you to log in. Press L for that".to_string())
            }
            // Nothing is sent before that
            _ if self.message.is_none() && self.doc.unclear() > 0 => {
                Some("Some changes wait for your decision. Press ! for that".to_string())
            }
            _ if self.message.is_none() && self.doc.is_in_trash() => Some(
                "Somebody has deleted this document. It is in the trash, and b puts it back"
                    .to_string(),
            ),
            _ => self.message.clone(),
        };
        problem.map(|text| (text, true))
    }

    fn is_offline(&self) -> bool {
        matches!(
            self.doc.location(),
            Location::Server {
                status: ServerStatus::Offline(_),
                ..
            }
        )
    }

    /// The most important keys, and what they do now
    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        // The dialog has its own
        if self.is_modal() {
            return vec![];
        }
        let mut keys = if self.is_in_history() {
            vec![
                ("← →", "earlier, later"),
                ("Esc", "back to now"),
                ("[ ]", "snapshots"),
                ("n", "next difference"),
                ("d", "since then"),
                ("Tab", "values"),
            ]
        } else if self.moving.is_some() {
            vec![
                ("↵", "put it below"),
                ("i", "put it inside"),
                ("Esc", "leave it there"),
            ]
        } else if self.in_details {
            let mut keys = match &self.field {
                Some(Field::Comment(_)) => vec![("↵", "answer"), ("e", "edit"), ("v", "resolve")],
                Some(_) if self.selected_reference().is_some() => {
                    vec![("↵", "go there"), ("e", "edit")]
                }
                Some(_) => vec![("↵", "edit")],
                None => vec![],
            };
            if self.field.is_some() {
                keys.push(("x", "remove"));
            }
            keys.extend([("a", "add"), ("c", "comment"), ("Esc", "to the tree")]);
            keys
        } else if self.found().is_some() {
            vec![("n", "next"), ("N", "previous"), ("Esc", "end search")]
        } else {
            vec![
                ("a", "add"),
                ("e", "rename"),
                ("Tab", "values"),
                ("m", "move"),
                ("x", "remove"),
                ("c", "comment"),
                ("u", "undo"),
                ("H", "history"),
                ("/", "search"),
            ]
        };
        if self.is_offline() {
            keys.insert(0, ("r", "connect now"));
        }
        keys.extend([("?", "help"), ("q", "quit")]);
        keys
    }

    /// When to draw again, although nothing happens
    pub fn next_frame(&self) -> Option<Duration> {
        let is_waiting = matches!(self.status(), Some((_, _, true)));
        let is_waiting = is_waiting || self.history.as_ref().is_some_and(History::is_waiting);
        let is_waiting = is_waiting || self.picture.as_ref().is_some_and(|p| p.result.is_none());
        let is_busy = is_waiting || !self.glowing.is_empty();
        is_busy.then_some(style::frame_delay())
    }

    /// A text and a colour, and whether it is still going on
    fn status(&self) -> Option<(String, Color, bool)> {
        let Location::Server {
            status, pending, ..
        } = self.doc.location()
        else {
            let status = match (self.is_saving, self.doc.has_unsaved_changes()) {
                (true, _) => "saving",
                (false, true) => "● not saved",
                (false, false) => return None,
            };
            return Some((status.to_string(), Color::Yellow, false));
        };
        let waiting = match pending {
            0 => String::new(),
            1 => ", 1 change waits".to_string(),
            n => format!(", {n} changes wait"),
        };
        Some(match status {
            ServerStatus::Live if !self.doc.can_edit() => {
                ("● live, only for reading".to_string(), Color::Green, false)
            }
            ServerStatus::Live => (format!("● live{waiting}"), Color::Green, false),
            ServerStatus::Opening => {
                let spinner = style::spinner(self.opened.elapsed());
                (format!("{spinner} opening"), Color::Yellow, true)
            }
            ServerStatus::Offline(_) => (format!("○ no connection{waiting}"), Color::Yellow, false),
            ServerStatus::Failed(_) if self.doc.is_gone() => {
                (format!("○ gone{waiting}"), Color::Red, false)
            }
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
            let count = self.view().nodes().len();
            spans.push(Span::styled(
                format!("{}  ", style::count(count, "node")),
                dim(),
            ));
        }
        if let Some((text, color, _)) = self.status() {
            spans.push(Span::styled(text, color));
        }
        spans.into()
    }

    fn tell_others(&mut self) {
        let selected = self.selected_id();
        if self.told != selected && !self.is_in_history() {
            self.told = selected;
            self.doc.set_presence(&self.user, selected.as_slice());
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, picker: &Picker) {
        self.tell_others();
        self.glowing
            .retain(|_, since| since.elapsed() < style::GLOW);
        // What is selected stays visible above the editor
        let editor = self.editor.as_ref().map_or(0, |e| e.height(area));
        let whole = area;
        let [area, history] = self.split_for_history(area);
        let above = Rect {
            height: match area.height - editor {
                0..5 => area.height,
                height => height,
            },
            ..area
        };
        let [left, right] = match (style::two_panels(above), self.in_details) {
            (Some(panels), _) => panels,
            (None, false) => [above, Rect::ZERO],
            (None, true) => [Rect::ZERO, above],
        };
        let view = self.view();
        self.area = Rect::ZERO;
        self.details_area = Rect::ZERO;
        if !left.is_empty() {
            self.draw_rows(frame, left, &view);
        }
        if !right.is_empty() {
            self.draw_details(frame, right, &view, picker);
        }
        self.draw_history(frame, history);
        if let Some(editor) = &self.editor {
            editor.draw(frame, whole);
        }
        if let Some(question) = self.question {
            draw_question(frame, whole, question, self.following.as_ref());
        }
    }

    fn draw_rows(&mut self, frame: &mut Frame, area: Rect, view: &View) {
        let block = panel(&self.shown_time());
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
            if self.moving == Some(row.id) {
                spans.push(Span::styled("  ◂ moving", Color::Yellow));
            }
            if let Some((color, sign)) = self.mark(row.id) {
                if let Some(name) = spans.get_mut(NAME_SPAN) {
                    name.style = color.into();
                }
                spans.push(Span::styled(sign, color));
            }
            // They are in the document as it is now
            let people = self.people.iter().filter(|_| !self.is_in_history());
            for person in people.filter(|p| p.nodes.contains(&row.id)) {
                let name = format!("  ◆ {}", style::person_name(person));
                spans.push(Span::styled(name, style::person_color(person)));
            }
            buffer.set_line(self.area.x, y, &spans.into(), width);
            let line = Rect::new(self.area.x, y, width, 1);
            if let Some(since) = self.glowing.get(&row.id) {
                buffer.set_style(line, style::glow(since.elapsed()));
            }
            if index == self.selected {
                // The other panel has the selection for the keys
                let style = match self.in_details {
                    true => Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                    false => style::selected(),
                };
                buffer.set_style(line, style);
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

        let Details {
            lines,
            fields,
            image,
        } = details(view, node, inner.width.into());
        let count = lines.len().min(u16::MAX.into()) as u16;
        // A picture gets what is left, but at least a third
        let text_height = match image {
            Some(_) => count.min(inner.height - (inner.height / 3).max(8).min(inner.height / 2)),
            None => inner.height,
        };
        let selected = fields.iter().find(|(f, _)| Some(f) == self.field.as_ref());
        let limit = |line: usize| line.min(count.into()) as u16;
        let selected = selected.map(|(_, lines)| limit(lines.start)..limit(lines.end));
        if let Some(lines) = selected
            .clone()
            .filter(|_| std::mem::take(&mut self.show_field))
        {
            // The start is more important if it is longer than the panel
            let lowest = lines.end.saturating_sub(text_height);
            self.details_top = self.details_top.max(lowest).min(lines.start);
        }
        self.details_top = self.details_top.min(count.saturating_sub(text_height));
        let hidden = count.saturating_sub(text_height) - self.details_top;
        let block = match hidden {
            0 => block,
            _ => {
                let text = Line::styled(format!(" J: {hidden} more lines "), accent());
                block.title_bottom(text.right_aligned())
            }
        };
        let block = match self.in_details {
            true => block.border_style(accent()),
            false => block,
        };
        frame.render_widget(block, area);
        let [text_area, below] =
            Layout::vertical([Constraint::Length(text_height), Constraint::Fill(1)]).areas(inner);
        let text = Paragraph::new(lines).scroll((self.details_top, 0));
        frame.render_widget(text, text_area);
        for line in selected.into_iter().flatten() {
            let row = line.checked_sub(self.details_top);
            if let Some(row) = row.filter(|row| *row < text_area.height) {
                let row = Rect::new(text_area.x, text_area.y + row, text_area.width, 1);
                frame.buffer_mut().set_style(row, style::selected());
            }
        }
        self.details_area = text_area;
        self.field_lines = fields;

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

fn draw_question(frame: &mut Frame, area: Rect, question: Question, following: Option<&Following>) {
    let (title, text, keys) = match question {
        Question::Leave { can_save: true, .. } => (
            "Not saved",
            "There are changes that are not in the file.".to_string(),
            vec![("s", "save"), ("d", "discard them"), ("Esc", "stay")],
        ),
        Question::Leave {
            can_save: false, ..
        } => (
            "No connection",
            "The server doesn't have all changes yet, and they can't be stored on this computer. They get lost if you \
             leave now."
                .to_string(),
            vec![("d", "discard them"), ("Esc", "stay")],
        ),
        Question::Follow => {
            let address = following.map_or("", |f| &f.address);
            let text = format!(
                "This source is somewhere else, at {}. Whoever has it can see that you read it.",
                short(address, 200)
            );
            let keys = vec![("↵", "open it, and don't ask again"), ("Esc", "stay")];
            ("Another document", text, keys)
        }
        Question::Gone => (
            "Gone",
            "Somebody has removed this document from the server for good. What you see is your copy, with everything that \
             you did."
                .to_string(),
            vec![
                ("b", "put it back"),
                ("d", "discard it"),
                ("Esc", "decide later"),
            ],
        ),
        Question::Unclear(count) => {
            let what = match count {
                1 => "a change was".to_string(),
                _ => format!("{count} changes were"),
            };
            let text = format!(
                "The connection was lost while {what} sent, and the server has removed old history since then. So it \
                 is not known whether it has what you did. If something is in the document twice now, discard yours."
            );
            let keys = vec![
                ("s", "send again"),
                ("d", "discard them"),
                ("Esc", "decide later"),
            ];
            ("Changes by you", text, keys)
        }
    };
    let mut spans = vec![];
    for (key, text) in keys {
        spans.push(Span::styled(format!("{key} "), accent()));
        spans.push(Span::styled(format!("{text}   "), dim()));
    }
    let width = area.width.min(66);
    let text = wrap(&text, width.saturating_sub(4).max(1).into());
    let mut lines: Vec<Line> = text.into_iter().map(Line::from).collect();
    lines.extend([Line::default(), spans.into()]);
    let height = (lines.len() as u16 + 2).min(area.height);
    let area = area.centered(Constraint::Length(width), Constraint::Length(height));
    let block = panel(title);
    frame.render_widget(Clear, area);
    frame.render_widget(&block, area);
    let inner = block.inner(area).inner(Margin::new(1, 0));
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests;
