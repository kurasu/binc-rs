//! The full-screen program, to browse folders and servers, and look at documents
//!
//! Everything that happens is an [`Event`] in one channel: keys, answers from servers, and changes to a document. An
//! event changes the state in [`App`], and drawing only reads it. Nothing here waits for a file or a server, that is
//! done in other threads.

mod folder;
mod picture;
mod place;
mod style;
mod tree;

use binc_login::Logins;
use binc_repo::{DocHandle, Error, Repo};
use folder::{Folder, Preview};
use picture::Picture;
use place::{Item, Place};
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, KeyCode, KeyEvent, KeyModifiers, MouseButton,
    MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph};
use ratatui_image::picker::Picker;
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use std::collections::HashMap;
use std::io::stdout;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};
use style::{accent, dim, panel, short};
use tree::Tree;

/// A terminal that can show pictures answers much faster than this
const TERMINAL_TIMEOUT_MS: i32 = 300;

pub enum Event {
    Terminal(event::Event),
    /// Whether the place that the program was started with is a folder
    Found(Place, Result<bool, String>),
    Listed(Place, Result<Vec<Item>, String>),
    Previewed(Place, Preview),
    Opened(Place, Result<DocHandle, String>),
    /// Something happened to the document that is open
    Document,
    Picture(Picture),
}

/// A person can do something about this one
fn describe(error: &Error, place: &Place) -> String {
    match (error, place) {
        (Error::LoginNeeded(_), Place::Server(url)) => format!(
            "This server wants you to log in. Leave this program with q, and use: binc login {}",
            url.server()
        ),
        _ => error.to_string(),
    }
}

struct App {
    repo: Repo,
    logins: Logins,
    sender: Sender<Event>,
    /// Places whose previews are wanted. Only the last one matters.
    previews: Sender<(Place, bool)>,
    picker: Picker,
    folder: Option<Folder>,
    /// What was in the folders that were shown before
    lists: HashMap<String, Vec<Item>>,
    document: Option<(Place, Tree)>,
    /// What is on its way, and since when
    opening: Option<(Place, Instant)>,
    error: Option<String>,
    show_help: bool,
    last_frame: Duration,
    is_done: bool,
}

impl App {
    fn new(repo: Repo, logins: Logins, sender: Sender<Event>) -> App {
        let (previews, wanted) = channel();
        let (r, s) = (repo.clone(), sender.clone());
        thread::spawn(move || load_previews(&r, &wanted, &s));
        App {
            repo,
            logins,
            sender,
            previews,
            picker: Picker::halfblocks(),
            folder: None,
            lists: HashMap::new(),
            document: None,
            opening: None,
            error: None,
            show_help: false,
            last_frame: Duration::ZERO,
            is_done: false,
        }
    }

    /// Do something in another thread, and send the result
    fn spawn(&self, work: impl FnOnce(&Repo) -> Event + Send + 'static) {
        let (repo, sender) = (self.repo.clone(), self.sender.clone());
        thread::spawn(move || _ = sender.send(work(&repo)));
    }

    /// Open a folder or a document
    fn start(&mut self, place: Place) {
        self.opening = Some((place.clone(), Instant::now()));
        self.spawn(move |repo| {
            let result = place.is_folder(repo);
            let result = result.map_err(|e| describe(&e, &place));
            Event::Found(place, result)
        });
    }

    fn open_folder(&mut self, place: Place, selected: Option<String>) {
        self.error = None;
        let known = self.lists.get(&place.to_string()).cloned();
        self.folder = Some(Folder::new(place.clone(), known, selected));
        self.load_folder(place);
    }

    fn load_folder(&self, place: Place) {
        self.spawn(move |repo| {
            let result = place.list(repo).map_err(|e| describe(&e, &place));
            Event::Listed(place, result)
        });
    }

    fn open_document(&mut self, place: Place) {
        self.error = None;
        self.opening = Some((place.clone(), Instant::now()));
        self.spawn(move |repo| {
            let result = match &place {
                Place::Local(path) => repo.open(path),
                Place::Server(url) => repo.open(url.to_string()),
            };
            let result = result.map_err(|e| describe(&e, &place));
            Event::Opened(place, result)
        });
    }

    fn open_selected(&mut self) {
        let Some(folder) = &self.folder else { return };
        let Some(item) = folder.selected_item() else {
            return;
        };
        let place = folder.place.join(&item.name);
        match item.is_directory {
            true => self.open_folder(place, None),
            false => self.open_document(place),
        }
    }

    /// Leave the document or the folder. Returns false if there is nothing around it.
    fn go_up(&mut self) -> bool {
        if self.opening.take().is_some() && self.document.is_none() && self.folder.is_some() {
            return true;
        }
        let place = match (self.document.take(), &self.folder) {
            (Some(_), Some(_)) => return true,
            (Some((place, _)), None) => place,
            (None, Some(folder)) => folder.place.clone(),
            (None, None) => return false,
        };
        let parent = place.parent();
        parent
            .map(|parent| self.open_folder(parent, Some(place.name())))
            .is_some()
    }

    fn user(&self, place: &Place) -> String {
        let name = match place {
            Place::Server(url) => self.logins.name(&url.to_string()),
            Place::Local(_) => None,
        };
        name.unwrap_or_else(whoami::username)
    }

    fn handle(&mut self, event: Event) {
        let is_opening = |app: &App, place: &Place| {
            let opening = app.opening.as_ref();
            opening.is_some_and(|(p, _)| p == place)
        };
        match event {
            Event::Terminal(event::Event::Key(key)) if key.is_press() || key.is_repeat() => {
                self.key(key);
            }
            Event::Terminal(event::Event::Mouse(mouse)) => {
                let position = Position::new(mouse.column, mouse.row);
                match mouse.kind {
                    MouseEventKind::ScrollDown => self.go(3),
                    MouseEventKind::ScrollUp => self.go(-3),
                    MouseEventKind::Down(MouseButton::Left) => self.click(position),
                    _ => {}
                }
            }
            // Everything is drawn again after each event
            Event::Terminal(_) => {}
            Event::Found(place, result) if is_opening(self, &place) => {
                self.opening = None;
                match result {
                    Ok(true) => self.open_folder(place, None),
                    Ok(false) => self.open_document(place),
                    Err(e) => self.error = Some(e),
                }
            }
            Event::Listed(place, result) => {
                if let Ok(items) = &result {
                    self.lists.insert(place.to_string(), items.clone());
                }
                if let Some(folder) = self.folder.as_mut().filter(|f| f.place == place) {
                    folder.set_result(result);
                }
            }
            Event::Previewed(place, preview) => {
                if let Preview::Folder(items) = &preview {
                    self.lists.insert(place.to_string(), items.clone());
                }
                if let Some(folder) = &mut self.folder {
                    folder.set_preview(place, preview);
                }
            }
            Event::Opened(place, result) if is_opening(self, &place) => {
                self.opening = None;
                match result {
                    Ok(doc) => {
                        let user = self.user(&place);
                        let tree = Tree::new(doc, &place.name(), &user, self.sender.clone());
                        self.document = Some((place, tree));
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            // Somebody didn't want to wait for these
            Event::Found(..) | Event::Opened(..) => {}
            Event::Document => {
                if let Some((_, tree)) = &mut self.document {
                    tree.update();
                }
            }
            Event::Picture(picture) => {
                if let Some((_, tree)) = &mut self.document {
                    tree.set_picture(picture);
                }
            }
        }
        // Whatever is selected now
        self.load_preview(false);
    }

    fn load_preview(&mut self, is_wanted: bool) {
        let Some(folder) = self.folder.as_mut().filter(|_| self.document.is_none()) else {
            return;
        };
        let Some((place, is_directory)) = folder.next_preview(is_wanted) else {
            return;
        };
        if is_wanted {
            // This can take long, and nothing else should wait for it
            self.spawn(move |repo| {
                let preview = Preview::load(repo, &place, is_directory);
                Event::Previewed(place, preview)
            });
        } else {
            _ = self.previews.send((place, is_directory));
        }
    }

    fn go(&mut self, distance: isize) {
        if let Some((_, tree)) = &mut self.document {
            tree.go(distance);
        } else if let Some(folder) = &mut self.folder {
            folder.go(distance);
        }
    }

    fn click(&mut self, position: Position) {
        if let Some((_, tree)) = &mut self.document {
            tree.click(position);
        } else if self.folder.as_mut().is_some_and(|f| f.click(position)) {
            self.open_selected();
        }
    }

    fn key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.show_help && !control {
            self.show_help = false;
            return;
        }
        let page = match (&self.document, &self.folder) {
            (Some((_, tree)), _) => tree.page(),
            (_, Some(folder)) => folder.page(),
            _ => 0,
        };
        match key.code {
            KeyCode::Char('c') if control => self.is_done = true,
            KeyCode::Char('d') if control => self.go(page / 2),
            KeyCode::Char('u') if control => self.go(-page / 2),
            KeyCode::Char(_) if control => {}
            KeyCode::Char('q') => self.is_done = true,
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Down | KeyCode::Char('j') => self.go(1),
            KeyCode::Up | KeyCode::Char('k') => self.go(-1),
            KeyCode::PageDown => self.go(page),
            KeyCode::PageUp => self.go(-page),
            KeyCode::Esc | KeyCode::Backspace => _ = self.go_up(),
            code => match &mut self.document {
                Some((_, tree)) => match code {
                    KeyCode::Home | KeyCode::Char('g') => tree.go_to_start(),
                    KeyCode::End | KeyCode::Char('G') => tree.go_to_end(),
                    KeyCode::Enter | KeyCode::Char(' ') => tree.toggle(),
                    KeyCode::Right | KeyCode::Char('l') => tree.right(),
                    KeyCode::Left | KeyCode::Char('h') => {
                        if !tree.left() {
                            self.go_up();
                        }
                    }
                    KeyCode::Char('E') => tree.expand_all(),
                    KeyCode::Char('C') => tree.collapse_all(),
                    KeyCode::Char('J') => tree.scroll_details(1),
                    KeyCode::Char('K') => tree.scroll_details(-1),
                    KeyCode::Tab => tree.toggle_details(),
                    _ => {}
                },
                None => match code {
                    KeyCode::Home | KeyCode::Char('g') => self.go(isize::MIN),
                    KeyCode::End | KeyCode::Char('G') => self.go(isize::MAX),
                    KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.open_selected(),
                    KeyCode::Left | KeyCode::Char('h') => _ = self.go_up(),
                    KeyCode::Char(' ') => self.load_preview(true),
                    KeyCode::Char('r') => {
                        if let Some(folder) = &mut self.folder {
                            folder.load_again();
                            let place = folder.place.clone();
                            self.load_folder(place);
                        }
                    }
                    _ => {}
                },
            },
        }
    }

    /// When to draw again, although nothing happens
    fn next_frame(&self) -> Option<Duration> {
        if self.opening.is_some() {
            return Some(Duration::from_millis(80));
        }
        match (&self.document, &self.folder) {
            (Some((_, tree)), _) => tree.next_frame(),
            (None, Some(folder)) => folder.next_frame(),
            (None, None) => None,
        }
    }

    fn draw(&mut self, frame: &mut Frame) {
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        self.draw_header(frame, header);
        if let Some((_, tree)) = &mut self.document {
            tree.draw(frame, body, &self.picker);
        } else if let Some(folder) = &mut self.folder {
            folder.draw(frame, body);
        }
        self.draw_footer(frame, footer);
        if self.show_help {
            self.draw_help(frame, body);
        }
    }

    fn draw_header(&self, frame: &mut Frame, area: Rect) {
        let place = match (&self.opening, &self.document, &self.folder) {
            (Some((place, _)), _, _) | (_, Some((place, _)), _) => Some(place),
            (_, _, folder) => folder.as_ref().map(|f| &f.place),
        };
        let status = match (&self.opening, &self.document, &self.folder) {
            (Some((_, since)), _, _) => Line::styled(style::spinner(since.elapsed()), accent()),
            (_, Some((_, tree)), _) => tree.status_line(area.width < 80),
            (_, _, Some(folder)) => folder.status_line(),
            _ => Line::default(),
        };
        let badge = accent().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        let width = status.width().min(area.width.into()) as u16 + 1;
        let space = usize::from(area.width.saturating_sub(width));
        let mut spans = vec![Span::styled(" binc ", badge), Span::raw("  ")];
        let parts = place.map(Place::parts).unwrap_or_default();
        let parts: Vec<_> = parts.iter().map(|part| short(part, 40)).collect();
        // The last ones are the most interesting
        let mut first = parts.len().saturating_sub(4);
        let widths =
            |parts: &[String]| -> usize { parts.iter().map(|p| Span::raw(p).width() + 3).sum() };
        while first + 1 < parts.len() && widths(&parts[first..]) + 8 > space {
            first += 1;
        }
        for (i, part) in parts.iter().enumerate().skip(first) {
            if i > 0 {
                spans.push(Span::styled(if i > first { " › " } else { "› " }, dim()));
            }
            let style = match i + 1 == parts.len() {
                true => Style::new().add_modifier(Modifier::BOLD),
                false => dim(),
            };
            spans.push(Span::styled(part.clone(), style));
        }
        let [left, right] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(area);
        frame.render_widget(Line::from(spans), left);
        frame.render_widget(status, right);
    }

    fn draw_footer(&self, frame: &mut Frame, area: Rect) {
        let message = self.document.as_ref().and_then(|(_, t)| t.message());
        if let Some(message) = self.error.clone().or(message) {
            let text = Line::styled(format!(" {}", short(&message, 500)), Color::Red);
            return frame.render_widget(text, area);
        }
        let mut keys = match (&self.document, &self.folder) {
            (Some(_), _) => vec![
                ("↑↓", "move"),
                ("←→", "close, open"),
                ("E", "open all"),
                ("Esc", "back"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (None, Some(_)) => vec![
                ("↵", "open"),
                ("←", "up"),
                ("space", "preview"),
                ("r", "refresh"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (None, None) => vec![("q", "quit")],
        };
        // Help and quit always stay, and help has the others
        let width = |keys: &[(&str, &str)]| -> usize {
            let widths = keys.iter();
            widths
                .map(|(k, t)| Span::raw(*k).width() + t.len() + 4)
                .sum()
        };
        while keys.len() > 2 && width(&keys) > area.width.into() {
            keys.remove(keys.len() - 3);
        }
        let mut spans = vec![];
        for (key, text) in keys {
            spans.push(Span::styled(format!(" {key} "), accent()));
            spans.push(Span::styled(format!("{text}  "), dim()));
        }
        frame.render_widget(Line::from(spans), area);
    }

    fn draw_help(&self, frame: &mut Frame, area: Rect) {
        let keys = [
            ("↑ ↓  or  k j", "Move"),
            ("→ ↵  or  l", "Open"),
            ("←  or  h", "Close, or go to what is around it"),
            ("PgUp PgDn, ^U ^D", "Move by a page, or by half of one"),
            ("Home End, g G", "First and last"),
            ("Esc", "Back to the folder"),
            ("space", "Look inside, without opening"),
            ("r", "Read the folder again"),
            ("E  C", "Open and close all nodes"),
            ("J K, Tab", "Scroll the details, or show them if small"),
            ("q", "Quit"),
        ];
        let mut lines: Vec<Line> = vec![];
        for (key, text) in keys {
            lines.push(vec![Span::styled(format!("{key:<18}"), accent()), text.into()].into());
        }
        let time = self.last_frame.as_secs_f64() * 1000.0;
        lines.push(Line::default());
        lines.push(Line::styled(format!("Last frame: {time:.1} ms"), dim()));
        let height = Constraint::Length(lines.len() as u16 + 2);
        let area = area.centered(Constraint::Length(66), height);
        let block = panel("Help");
        frame.render_widget(Clear, area);
        frame.render_widget(&block, area);
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(Paragraph::new(lines), inner);
    }
}

/// Load one preview after the other. While somebody moves through a list, most of them aren't needed any more.
fn load_previews(repo: &Repo, wanted: &Receiver<(Place, bool)>, sender: &Sender<Event>) {
    while let Ok(first) = wanted.recv() {
        let (place, is_directory) = wanted.try_iter().last().unwrap_or(first);
        let preview = Preview::load(repo, &place, is_directory);
        if sender.send(Event::Previewed(place, preview)).is_err() {
            return;
        }
    }
}

fn run_app(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    events: &Receiver<Event>,
) -> std::io::Result<()> {
    let mut is_first = true;
    while !app.is_done {
        let start = Instant::now();
        terminal.draw(|frame| app.draw(frame))?;
        app.last_frame = start.elapsed();
        if std::mem::take(&mut is_first) {
            // This asks the terminal, and has to be done before anything else reads the answers
            let options = QueryStdioOptions {
                timeout_ms: TERMINAL_TIMEOUT_MS,
                ..QueryStdioOptions::default()
            };
            if let Ok(picker) = Picker::from_query_stdio_with_options(options) {
                app.picker = picker;
            }
            let sender = app.sender.clone();
            thread::spawn(move || {
                while let Ok(event) = event::read() {
                    if sender.send(Event::Terminal(event)).is_err() {
                        return;
                    }
                }
            });
        }
        let first = match app.next_frame() {
            Some(time) => events.recv_timeout(time),
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        // Everything that happened in the meantime needs only one frame
        for event in first.into_iter().chain(events.try_iter().take(1000)) {
            app.handle(event);
        }
    }
    Ok(())
}

pub fn run(repo: Repo, logins: &Logins, place: &str) -> crate::Result<()> {
    let place = Place::parse(place)?;
    let (sender, events) = channel();
    let mut app = App::new(repo, logins.clone(), sender);
    app.start(place);

    let mut terminal = ratatui::try_init()?;
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        _ = execute!(stdout(), DisableMouseCapture);
        hook(info);
    }));
    let result = execute!(stdout(), EnableMouseCapture);
    let result = result.and_then(|()| run_app(&mut terminal, &mut app, &events));
    _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    Ok(result?)
}

#[cfg(test)]
mod tests;
