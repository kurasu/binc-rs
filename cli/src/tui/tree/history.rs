//! Earlier states of a document, which are shown instead of the current one. They are found by another thread, because
//! a long history has to be replayed for them.

use super::{ROOT, Tree, Wish};
use crate::tui::Event;
use crate::tui::style::{self, accent, dim, panel, short};
use binc::node_id::NodeId;
use binc::operation::Operation;
use binc_repo::{DocHandle, LogEntry, View};
use binc_view::changes::{Kind, describe_difference, describe_edits, format_time};
use binc_view::past::Past;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// More differences than anybody reads
const MOST: usize = 1000;
/// The lines without the differences: the border, the line with its names, and what somebody did
const LINES: u16 = 5;

/// What the thread has found
pub enum Found {
    Log(Vec<LogEntry>),
    State(Box<State>),
}

/// The document as it was
pub struct State {
    revision: usize,
    compare_with_now: bool,
    view: View,
    /// What the last change before it did
    text: Option<String>,
    differences: Vec<(NodeId, String, Kind)>,
    /// How many there are
    count: usize,
    /// The nodes that are here and different
    marks: HashMap<NodeId, Kind>,
    /// Where to look first
    focus: Option<NodeId>,
}

pub struct History {
    id: u64,
    /// Revisions to show, and whether to compare them with now
    wanted: Sender<(usize, bool)>,
    /// `None` until the thread has read it
    log: Option<Vec<LogEntry>>,
    /// How many entries of the log are done
    pub position: usize,
    compare_with_now: bool,
    state: Option<State>,
    /// The selection and the nodes that were expanded
    before: (Option<NodeId>, HashSet<NodeId>),
    since: Instant,
    /// Something was changed since
    is_old: bool,
    /// Where the line is, for the mouse
    pub line: Rect,
}

pub fn color(kind: Kind) -> Color {
    match kind {
        Kind::Added => Color::Green,
        Kind::Removed => Color::Red,
        Kind::Changed => Color::Yellow,
    }
}

/// Colours alone are not enough for everybody
fn sign(kind: Kind) -> &'static str {
    match kind {
        Kind::Added => "  +",
        Kind::Removed => "  -",
        Kind::Changed => "  ~",
    }
}

fn find_states(doc: DocHandle, id: u64, wanted: &Receiver<(usize, bool)>, sender: &Sender<Event>) {
    let mut past = Past::new(doc.timeline());
    // The document can be closed in the meantime
    drop(doc);
    let log = Found::Log(past.log.clone());
    if sender.send(Event::Past(id, log)).is_err() {
        return;
    }
    while let Ok(first) = wanted.recv() {
        // Only the last one, if somebody moves faster than this
        let (revision, compare_with_now) = wanted.try_iter().last().unwrap_or(first);
        let state = find_state(&mut past, revision, compare_with_now);
        let state = Found::State(Box::new(state));
        if sender.send(Event::Past(id, state)).is_err() {
            return;
        }
    }
}

fn find_state(past: &mut Past, revision: usize, compare_with_now: bool) -> State {
    let view = past.show(revision, compare_with_now);
    let (old, new) = match compare_with_now {
        true => (&view, &past.other),
        false => (&past.other, &view),
    };
    let differences = &past.differences;
    let mut marks = HashMap::new();
    for (id, difference) in differences {
        let kind = match difference {
            binc::diff::Difference::Added => Kind::Added,
            binc::diff::Difference::Removed => Kind::Removed,
            _ => Kind::Changed,
        };
        if view.get(*id).is_some() {
            marks.insert(*id, kind);
        }
    }
    // The place where something was removed is interesting as well
    let parent = || {
        let removed = differences.iter().find_map(|(id, _)| old.get(*id));
        removed?.parent.filter(|id| view.get(*id).is_some())
    };
    let mut ids = differences.iter().map(|(id, _)| *id);
    let focus = ids.find(|id| marks.contains_key(id)).or_else(parent);

    let mut entries = past.log.iter();
    let entry = entries.rfind(|e| e.range.as_ref().is_some_and(|r| r.end == revision));
    let text = entry.map(|entry| {
        // Only the state before still knows what was removed
        let is_removal = matches!(entry.first, Some(Operation::RemoveNode { .. }));
        let known = if is_removal { old } else { &view };
        describe_edits(known, entry)
    });
    let describe = |(id, difference): &(NodeId, _)| {
        let (text, kind) = describe_difference(old, new, *id, difference);
        (*id, short(&text.replace(['\n', '\r'], " "), 300), kind)
    };
    State {
        revision,
        compare_with_now,
        text,
        differences: differences.iter().take(MOST).map(describe).collect(),
        count: differences.len(),
        marks,
        focus,
        view,
    }
}

impl History {
    /// The revision at the position
    fn revision(&self) -> usize {
        let log = self.log.as_ref();
        let entry = log.and_then(|log| log.get(self.position.checked_sub(1)?));
        let range = entry.and_then(|entry| entry.range.as_ref());
        range.map_or(0, |range| range.end)
    }

    fn entry(&self) -> Option<&LogEntry> {
        self.log.as_ref()?.get(self.position.checked_sub(1)?)
    }

    fn count(&self) -> usize {
        self.log.as_ref().map_or(0, Vec::len)
    }

    /// Show another state, once it is found
    fn go(&mut self, position: usize) {
        let position = position.min(self.count());
        if self.log.is_some() && position != self.position {
            self.position = position;
            self.ask();
        }
    }

    fn ask(&self) {
        _ = self.wanted.send((self.revision(), self.compare_with_now));
    }

    /// The next snapshot in one direction, or the end
    fn next_snapshot(&self, is_forward: bool) -> usize {
        let log = self.log.as_deref().unwrap_or_default();
        let mut positions = (1..=log.len()).filter(|i| log[i - 1].is_snapshot);
        match is_forward {
            true => positions.find(|i| *i > self.position).unwrap_or(log.len()),
            false => positions.rfind(|i| *i < self.position).unwrap_or(0),
        }
    }

    /// The state on the screen, if it is the one that somebody wants to see
    fn current(&self) -> Option<&State> {
        let state = self.state.as_ref()?;
        let is_current = state.revision == self.revision();
        (is_current && state.compare_with_now == self.compare_with_now).then_some(state)
    }

    pub fn is_waiting(&self) -> bool {
        self.current().is_none()
    }

    /// When it was like this
    fn time(&self) -> String {
        match self.entry() {
            None if self.log.is_none() => String::new(),
            None => "Before the first change".to_string(),
            Some(entry) => format_time(entry.info.time)
                .unwrap_or_else(|| format!("After change {}", self.position)),
        }
    }

    /// The column of a position on a line
    fn column(&self, position: usize, width: u16) -> u16 {
        let last = usize::from(width.saturating_sub(1));
        (position * last).checked_div(self.count()).unwrap_or(0) as u16
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, selected: Option<NodeId>) {
        let count = self.count();
        let title = match self.log.is_some() {
            true => format!("History {} / {count}", self.position),
            false => "History".to_string(),
        };
        let what = match (self.compare_with_now, self.entry()) {
            (true, _) => " what has changed since then ",
            (_, Some(entry)) if entry.is_snapshot => " what changed since the snapshot before ",
            _ => " what this change did ",
        };
        let mut block = panel(&title).border_style(accent());
        block = block.title(Line::styled(what, dim()).right_aligned());
        if self.is_old {
            let text = Line::styled(" there are newer changes ", Color::Yellow);
            block = block.title_bottom(text.right_aligned());
        }
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        let [line, names, text, below] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(inner);
        let [line, now] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(4)]).areas(line);
        self.line = line;
        if self.log.is_none() {
            let spinner = style::spinner(self.since.elapsed());
            return frame.render_widget(Line::styled(spinner, accent()), line);
        }
        frame.render_widget(Line::styled(" now", dim()), now);
        self.draw_line(frame, line, names);

        let entry = self.entry();
        let mut spans = vec![];
        if let Some(entry) = entry {
            let info = &entry.info;
            if info.time > 0 {
                let time = SystemTime::UNIX_EPOCH + Duration::from_millis(info.time);
                spans.push(Span::styled(format!("{}  ", style::age(time)), dim()));
            }
            if !info.author.is_empty() {
                let author = short(&info.author, 30);
                let color = style::name_color(&info.author);
                spans.push(Span::styled(format!("{author}  "), color));
            }
        }
        let current = self.current();
        match (current, entry) {
            (Some(state), Some(_)) => {
                let text = state.text.as_deref().unwrap_or_default();
                let bold = Modifier::BOLD;
                spans.push(Span::styled(short(text, 300), bold));
            }
            (None, _) => {
                let spinner = style::spinner(self.since.elapsed());
                spans.push(Span::styled(spinner, accent()));
            }
            (_, None) => spans.push(Span::styled("The document was empty", dim())),
        }
        frame.render_widget(Line::from(spans), text);
        if let Some(state) = current {
            state.draw(frame, below, selected);
        }
    }

    fn draw_line(&self, frame: &mut Frame, line: Rect, names: Rect) {
        if line.is_empty() || names.is_empty() {
            return;
        }
        let cursor = self.column(self.position, line.width);
        let buffer = frame.buffer_mut();
        for x in 0..line.width {
            let (symbol, style) = match x < cursor {
                true => ("━", accent()),
                false => ("─", dim()),
            };
            buffer[(line.x + x, line.y)]
                .set_symbol(symbol)
                .set_style(style);
        }
        // Each change, if there is enough space to tell them from each other
        let log = self.log.as_deref().unwrap_or_default();
        let is_wide = log.len() * 3 <= line.width.into();
        let mut free = 0;
        for (position, entry) in (1..).zip(log) {
            let x = self.column(position, line.width);
            let cell = &mut buffer[(line.x + x, line.y)];
            if entry.is_snapshot {
                cell.set_symbol("◆")
                    .set_style(Style::new().fg(Color::Yellow));
            } else if is_wide {
                let color = style::name_color(&entry.info.author);
                cell.set_symbol("•").set_style(Style::new().fg(color));
            }
            if entry.is_snapshot && !entry.info.message.is_empty() {
                let name = Span::styled(short(&entry.info.message, 24), Color::Yellow);
                let width = name.width() as u16;
                // Below its mark, or more to the left at the end of the line
                let x = x.min(names.width.saturating_sub(width));
                if x >= free && x + width <= names.width {
                    buffer.set_span(names.x + x, names.y, &name, width);
                    free = x + width + 2;
                }
            }
        }
        buffer[(line.x + cursor, line.y)]
            .set_symbol("●")
            .set_style(accent().bold().remove_modifier(Modifier::DIM));
    }
}

impl State {
    fn draw(&self, frame: &mut Frame, area: Rect, selected: Option<NodeId>) {
        if self.count == 0 {
            return frame.render_widget(Line::styled("No differences", dim()), area);
        }
        let height = usize::from(area.height);
        let is_selected = |id: &NodeId| Some(*id) == selected;
        // Those of the selected node, and else the first ones
        let first = self.differences.iter().position(|(id, ..)| is_selected(id));
        let last = self.differences.len().saturating_sub(height);
        let first = first.unwrap_or(0).min(last);
        let shown = self.differences.iter().skip(first).take(height);
        let mut lines: Vec<Line> = shown
            .map(|(id, text, kind)| {
                let style = Style::new().fg(color(*kind));
                let mark = if is_selected(id) { "▸ " } else { "  " };
                Line::from(vec![mark.into(), Span::styled(text.clone(), style)])
            })
            .collect();
        let hidden = self.count - lines.len();
        if hidden > 0
            && let Some(line) = lines.last_mut()
        {
            let more = format!("   n: {hidden} more");
            let space = usize::from(area.width).saturating_sub(more.len());
            let text: String = line.spans[1].content.chars().take(space).collect();
            line.spans[1].content = text.into();
            line.push_span(Span::styled(more, dim()));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }
}

impl Tree {
    /// The document as it is shown, now or earlier
    pub(super) fn view(&self) -> View {
        let state = self.history.as_ref().and_then(|h| h.state.as_ref());
        state.map_or_else(|| self.doc.view(), |state| state.view.clone())
    }

    pub fn is_in_history(&self) -> bool {
        self.history.is_some()
    }

    pub(super) fn open_history(&mut self) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (wanted, requests) = channel();
        let (doc, sender) = (self.doc.clone(), self.sender.clone());
        thread::spawn(move || find_states(doc, id, &requests, &sender));
        self.set_in_details(false);
        self.forget_search();
        self.glowing.clear();
        self.history = Some(History {
            id,
            wanted,
            log: None,
            position: 0,
            compare_with_now: false,
            state: None,
            before: (self.selected_id(), self.expanded.clone()),
            since: Instant::now(),
            is_old: false,
            line: Rect::ZERO,
        });
    }

    pub(super) fn close_history(&mut self) {
        let Some(history) = self.history.take() else {
            return;
        };
        self.set_in_details(false);
        self.forget_search();
        let (selected, expanded) = history.before;
        let view = self.doc.view();
        self.expanded = expanded.into_iter().map(|id| view.resolve(id)).collect();
        let selected = selected.map(|id| view.resolve(id));
        drop(view);
        self.go_to(selected.unwrap_or(ROOT));
        // Nothing of this was changed just now
        self.remember_rows();
    }

    /// The thread has found something
    pub fn set_past(&mut self, id: u64, found: Found) {
        let Some(history) = self.history.as_mut().filter(|h| h.id == id) else {
            return;
        };
        match found {
            Found::Log(log) => {
                history.position = log.len();
                history.log = Some(log);
                history.ask();
            }
            Found::State(state) => {
                let focus = state.focus;
                history.state = Some(*state);
                match focus.filter(|_| !self.in_details) {
                    Some(id) => self.go_to(id),
                    None => _ = self.refresh(),
                }
            }
        }
    }

    pub(super) fn history_key(&mut self, key: KeyEvent) -> Wish {
        let Some(history) = &mut self.history else {
            return Wish::Nothing;
        };
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let (position, count) = (history.position, history.count());
        let tenth = (count / 10).max(1);
        match key.code {
            KeyCode::Left if shift => history.go(history.next_snapshot(false)),
            KeyCode::Right if shift => history.go(history.next_snapshot(true)),
            KeyCode::Char('[') => history.go(history.next_snapshot(false)),
            KeyCode::Char(']') => history.go(history.next_snapshot(true)),
            KeyCode::Left | KeyCode::Char('h') => history.go(position.saturating_sub(1)),
            KeyCode::Right | KeyCode::Char('l') => history.go(position + 1),
            KeyCode::Char('<') => history.go(position.saturating_sub(tenth)),
            KeyCode::Char('>') => history.go(position + tenth),
            KeyCode::Home | KeyCode::Char('g') => history.go(0),
            KeyCode::End | KeyCode::Char('G') => history.go(count),
            KeyCode::Char('d') => {
                history.compare_with_now = !history.compare_with_now;
                history.ask();
            }
            KeyCode::Char('H') => self.close_history(),
            KeyCode::Char('n' | 'N') if self.found().is_some() => {
                self.next_match(key.code == KeyCode::Char('n'));
            }
            KeyCode::Char('n') => self.next_difference(true),
            KeyCode::Char('N') => self.next_difference(false),
            KeyCode::Tab => self.set_in_details(!self.in_details),
            KeyCode::Enter | KeyCode::Char(' ') if !self.in_details => self.toggle(),
            KeyCode::Char('E') => self.expand_all(),
            KeyCode::Char('C') => self.collapse_all(),
            KeyCode::Char('J') => self.scroll_details(1),
            KeyCode::Char('K') => self.scroll_details(-1),
            _ => self.info = Some("The past can't be changed. Esc goes back to now".to_string()),
        }
        Wish::Nothing
    }

    /// Go to another node that is different
    fn next_difference(&mut self, is_forward: bool) {
        let history = self.history.as_ref();
        let Some(state) = history.and_then(|h| h.state.as_ref()) else {
            return;
        };
        let mut ids: Vec<_> = state.differences.iter().map(|(id, ..)| *id).collect();
        ids.dedup();
        ids.retain(|id| state.marks.contains_key(id));
        let now = ids.iter().position(|id| Some(*id) == self.selected_id());
        let next = match (now, is_forward) {
            (_, _) if ids.is_empty() => return,
            (Some(i), true) => (i + 1) % ids.len(),
            (Some(i), false) => (i + ids.len() - 1) % ids.len(),
            (None, true) => 0,
            (None, false) => ids.len() - 1,
        };
        self.go_to(ids[next]);
    }

    /// The colour and the sign for a row that is different in this state
    pub(super) fn mark(&self, id: NodeId) -> Option<(Color, &'static str)> {
        let state = self.history.as_ref()?.state.as_ref()?;
        let kind = *state.marks.get(&id)?;
        Some((color(kind), sign(kind)))
    }

    /// When it was as it is shown
    pub(super) fn shown_time(&self) -> String {
        self.history.as_ref().map_or(String::new(), History::time)
    }

    /// The part of the screen for the history, and the rest
    pub(super) fn split_for_history(&self, area: Rect) -> [Rect; 2] {
        let height = match (self.is_in_history(), area.height) {
            (false, _) => 0,
            // One line is the least for the tree, with its border
            (_, 0..8) => area.height.saturating_sub(3),
            (_, 8..18) => LINES,
            (_, height) => LINES + (height / 5).min(6),
        };
        Layout::vertical([Constraint::Fill(1), Constraint::Length(height)]).areas(area)
    }

    pub(super) fn draw_history(&mut self, frame: &mut Frame, area: Rect) {
        let selected = self.selected_id();
        if let Some(history) = &mut self.history {
            history.draw(frame, area, selected);
        }
    }

    /// Returns whether the click was on the line
    pub(super) fn click_history(&mut self, position: Position) -> bool {
        let Some(history) = &mut self.history else {
            return false;
        };
        let line = history.line;
        let is_there = line.contains(position);
        if is_there {
            let x = usize::from(position.x - line.x);
            let last = usize::from(line.width.saturating_sub(1)).max(1);
            history.go((x * history.count() + last / 2) / last);
        }
        is_there
    }

    /// Something was changed while the past is shown. Returns whether it is.
    pub(super) fn note_change(&mut self) -> bool {
        if let Some(history) = &mut self.history {
            history.is_old = true;
        }
        self.is_in_history()
    }
}
