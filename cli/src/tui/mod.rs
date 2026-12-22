//! The full-screen program, to browse folders and servers, and look at documents
//!
//! Everything that happens is an [`Event`] in one channel: keys, answers from servers, and changes to a document. An
//! event changes the state in [`App`], and drawing only reads it. Nothing here waits for a file or a server, that is
//! done in other threads.

mod folder;
mod login;
mod picture;
mod place;
mod recent;
mod style;
mod tree;

use binc_login::Logins;
use binc_repo::{DocHandle, DocumentUrl, Error, LoginInfo, Repo};
use binc_view::search::Query;
use folder::{Folder, Preview, draw_places};
use login::{Cancel, LoginDialog, Progress};
use picture::Picture;
use place::{Item, Place, Sources};
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, KeyCode, KeyEvent, KeyModifiers, MouseButton,
    MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph};
use ratatui_image::picker::Picker;
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use recent::Recent;
use std::collections::{HashMap, HashSet};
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
    /// Whether the place that somebody wants to see is a folder
    Found(Place, Result<bool, Problem>),
    Listed(Place, Result<Vec<Item>, Problem>),
    Previewed(Place, Preview),
    Opened(Place, Result<DocHandle, Problem>),
    /// Something happened to the document that is open
    Document,
    Picture(Picture),
    Login(Cancel, Progress),
    /// Something else didn't work
    Failed(String),
}

/// Why something didn't work
pub struct Problem {
    pub text: String,
    /// Somebody has to log in first
    login: Option<Box<LoginInfo>>,
}

impl From<Error> for Problem {
    fn from(error: Error) -> Problem {
        match error {
            Error::LoginNeeded(login) => Problem {
                text: "This server wants you to log in".to_string(),
                login: Some(login),
            },
            error => Problem {
                text: error.to_string(),
                login: None,
            },
        }
    }
}

/// Something that is typed in the line at the bottom
enum Input {
    /// Words to search for, in a folder or a document
    Search(String),
    Address(String),
}

/// There are three columns if the window has at least this width
const WIDE: u16 = 108;
const PLACES_WIDTH: u16 = 26;

struct App {
    sources: Sources,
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
    /// The places that were used last, which are next to a folder if there is space
    places: Vec<Item>,
    places_area: Rect,
    /// The servers that were put into them since the start
    remembered: HashSet<String>,
    input: Option<Input>,
    login: Option<LoginDialog>,
    /// There is probably no browser where the user is
    is_remote: bool,
    /// The program was started with a token, which is used instead of a login
    has_token: bool,
    show_help: bool,
    last_frame: Duration,
    is_done: bool,
}

impl App {
    fn new(sources: Sources, is_remote: bool, sender: Sender<Event>) -> App {
        let (previews, wanted) = channel();
        let (r, s) = (sources.clone(), sender.clone());
        thread::spawn(move || load_previews(&r, &wanted, &s));
        let app = App {
            sources,
            sender,
            previews,
            picker: Picker::halfblocks(),
            folder: None,
            lists: HashMap::new(),
            document: None,
            opening: None,
            error: None,
            places: vec![],
            places_area: Rect::ZERO,
            remembered: HashSet::new(),
            input: None,
            login: None,
            is_remote,
            has_token: false,
            show_help: false,
            last_frame: Duration::ZERO,
            is_done: false,
        };
        app.load_folder(Place::Home);
        app
    }

    /// Do something in another thread, and send the result
    fn spawn(&self, work: impl FnOnce(&Sources) -> Event + Send + 'static) {
        let (sources, sender) = (self.sources.clone(), self.sender.clone());
        thread::spawn(move || _ = sender.send(work(&sources)));
    }

    /// Open a folder or a document
    fn start(&mut self, place: Place) {
        self.error = None;
        self.opening = Some((place.clone(), Instant::now()));
        self.spawn(move |sources| {
            let result = place.is_folder(sources).map_err(Problem::from);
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
        self.spawn(move |sources| {
            let result = place.list(sources).map_err(Problem::from);
            Event::Listed(place, result)
        });
    }

    fn open_document(&mut self, place: Place) {
        self.error = None;
        self.opening = Some((place.clone(), Instant::now()));
        self.spawn(move |Sources { repo, .. }| {
            let result = match &place {
                Place::Home => Ok(repo.create()),
                Place::Local(path) => repo.open(path),
                Place::Server(url) => repo.open(url.to_string()),
            };
            Event::Opened(place, result.map_err(Problem::from))
        });
    }

    /// Put a place at the start of those that were used last
    fn remember(&mut self, place: &Place) {
        // A server only once, or its folders would write the file all the time
        if place.is_top() && !self.remembered.insert(place.to_string()) {
            return;
        }
        let place = place.clone();
        self.spawn(move |sources| {
            // If it can't be stored, it is only missing there the next time
            _ = sources.recent.add(&place);
            Event::Listed(
                Place::Home,
                Place::Home.list(sources).map_err(Problem::from),
            )
        });
    }

    /// Take the selected place out of those that were used last
    fn forget_selected(&mut self) {
        let folder = self.folder.as_ref().filter(|f| f.place == Place::Home);
        let Some(target) = folder.and_then(|f| f.selected_item()?.target.clone()) else {
            return;
        };
        self.remembered.remove(&target.to_string());
        self.spawn(move |sources| {
            if sources.logins.servers().contains(&target.to_string()) {
                let text = format!("You are logged in there. To log out: binc logout {target}");
                return Event::Failed(text);
            }
            _ = sources.recent.remove(&target);
            Event::Listed(
                Place::Home,
                Place::Home.list(sources).map_err(Problem::from),
            )
        });
    }

    /// Say what is wrong, or ask to log in if that helps
    fn show_problem(&mut self, place: &Place, problem: Problem, wanted: Option<Place>) {
        if let (Some(info), Place::Server(url)) = (problem.login, place) {
            self.ask_for_login(url.server(), *info, wanted);
        } else {
            self.error = Some(problem.text);
        }
    }

    fn ask_for_login(&mut self, server: DocumentUrl, info: LoginInfo, wanted: Option<Place>) {
        if self.has_token {
            self.error = Some("The server doesn't accept the token in BINC_TOKEN".to_string());
            return;
        }
        // Not again, if somebody is just doing it
        if self.login.as_ref().is_none_or(|l| l.server != server) {
            let dialog = LoginDialog::new(server, info, wanted, self.is_remote);
            self.login = Some(dialog);
        }
    }

    fn logged_in(&mut self) {
        let Some(dialog) = self.login.take() else {
            return;
        };
        let server = Place::Server(dialog.server.clone());
        _ = self.sources.repo.tokens_changed(&dialog.server.to_string());
        self.remember(&server);
        if let Some(wanted) = dialog.wanted.clone() {
            self.start(wanted);
        } else if let Some(folder) = &mut self.folder {
            folder.load_again();
            let place = folder.place.clone();
            self.load_folder(place);
        }
    }

    fn open_selected(&mut self) {
        let Some(folder) = &self.folder else { return };
        let Some(item) = folder.selected_item() else {
            return;
        };
        let place = folder.place_of(item);
        match item.is_directory {
            true => self.open_folder(place, None),
            false => self.open_document(place),
        }
    }

    /// Leave the document or the folder. Returns false if there is nothing around it.
    fn go_up(&mut self) -> bool {
        self.error = None;
        if self.opening.take().is_some() && self.document.is_none() && self.folder.is_some() {
            return true;
        }
        // First the end of a search
        if let Some((_, tree)) = &mut self.document {
            if tree.forget_search() {
                return true;
            }
        } else if let Some(folder) = self.folder.as_mut().filter(|f| !f.filter.is_empty()) {
            folder.set_filter(Query::default());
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
            Place::Server(url) => self.sources.logins.name(&url.to_string()),
            _ => None,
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
            // Not what is behind the dialog
            Event::Terminal(event::Event::Mouse(_)) if self.login.is_some() => {}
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
                    Err(e) => self.show_problem(&place, e, Some(place.clone())),
                }
            }
            Event::Listed(place, result) => {
                if let Ok(items) = &result {
                    self.lists.insert(place.to_string(), items.clone());
                    match &place {
                        Place::Home => self.places = items.clone(),
                        Place::Server(url) => self.remember(&Place::Server(url.server())),
                        Place::Local(_) => {}
                    }
                }
                let is_shown = |f: &&mut Folder| f.place == place;
                if let Some(folder) = self.folder.as_mut().filter(is_shown) {
                    let login = result.as_ref().err().and_then(|e| e.login.clone());
                    folder.set_result(result);
                    if let (Some(info), Place::Server(url)) = (login, &place) {
                        self.ask_for_login(url.server(), *info, None);
                    }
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
                        self.remember(&place);
                        let user = self.user(&place);
                        let tree = Tree::new(doc, &place.name(), &user, self.sender.clone());
                        self.document = Some((place, tree));
                    }
                    Err(e) => self.show_problem(&place, e, Some(place.clone())),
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
            Event::Failed(reason) => self.error = Some(reason),
            Event::Login(cancel, progress) => {
                // One that was cancelled can still say something
                if let Some(dialog) = self.login.as_mut().filter(|l| l.is(&cancel)) {
                    let is_done = matches!(progress, Progress::Done(_));
                    dialog.set_progress(progress);
                    if is_done {
                        self.logged_in();
                    }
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
        if is_wanted || place.is_top() {
            // This can take long, also because a server isn't there. Nothing else should wait for it.
            self.spawn(move |sources| {
                let preview = Preview::load(sources, &place, is_directory);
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
        } else if self.places_area.contains(position) {
            let index = usize::from(position.y - self.places_area.y);
            let item = self.places.get(index);
            let target = item.and_then(|i| Some((i.target.clone()?, i.is_directory)));
            match target {
                Some((place, true)) => self.open_folder(place, None),
                Some((place, false)) => self.open_document(place),
                None => {}
            }
        } else if self.folder.as_mut().is_some_and(|f| f.click(position)) {
            self.open_selected();
        }
    }

    /// Something was typed in the line at the bottom
    fn type_key(&mut self, code: KeyCode) {
        let Some(input) = &mut self.input else { return };
        let (Input::Search(text) | Input::Address(text)) = input;
        match code {
            KeyCode::Char(c) => text.push(c),
            // Nothing is left to delete
            KeyCode::Backspace if text.is_empty() => return self.end_input(false),
            KeyCode::Backspace => _ = text.pop(),
            KeyCode::Esc => return self.end_input(false),
            KeyCode::Enter => return self.end_input(true),
            // The list or the matches, while typing
            KeyCode::Down => match (&mut self.document, &mut self.folder) {
                (Some((_, tree)), _) => return tree.next_match(true),
                (_, Some(folder)) => return folder.go(1),
                _ => return,
            },
            KeyCode::Up => match (&mut self.document, &mut self.folder) {
                (Some((_, tree)), _) => return tree.next_match(false),
                (_, Some(folder)) => return folder.go(-1),
                _ => return,
            },
            _ => return,
        }
        if let Some(Input::Search(text)) = &self.input {
            let query = Query::new(text);
            match (&mut self.document, &mut self.folder) {
                (Some((_, tree)), _) => tree.search(query),
                (None, Some(folder)) => folder.set_filter(query),
                (None, None) => {}
            }
        }
    }

    fn end_input(&mut self, is_accepted: bool) {
        match self.input.take() {
            Some(Input::Search(_)) => match (&mut self.document, &mut self.folder) {
                (Some((_, tree)), _) => tree.end_search(is_accepted),
                (None, Some(folder)) if !is_accepted => folder.set_filter(Query::default()),
                // With only one left, there is nothing else to choose
                (None, Some(folder)) if folder.counts().0 == 1 => self.open_selected(),
                _ => {}
            },
            Some(Input::Address(text)) if is_accepted && !text.trim().is_empty() => {
                match Place::parse_typed(&text) {
                    Ok(place) => self.start(place),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            _ => {}
        }
    }

    fn login_key(&mut self, code: KeyCode) {
        let Some(dialog) = &mut self.login else {
            return;
        };
        let with_code = match code {
            KeyCode::Esc | KeyCode::Char('q') => return self.login = None,
            KeyCode::Enter if !dialog.is_busy() => None,
            KeyCode::Char('b') => Some(false),
            KeyCode::Char('c') => Some(true),
            _ => return,
        };
        dialog.start(with_code, &self.sources, &self.sender);
    }

    fn key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            self.is_done = true;
            return;
        }
        if self.login.is_some() {
            return self.login_key(key.code);
        }
        if self.input.is_some() {
            // Some keyboards need both for symbols
            if !control || key.modifiers.contains(KeyModifiers::ALT) {
                self.type_key(key.code);
            }
            return;
        }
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
            KeyCode::Char('d') if control => self.go(page / 2),
            KeyCode::Char('u') if control => self.go(-page / 2),
            KeyCode::Char(_) if control => {}
            KeyCode::Char('q') => self.is_done = true,
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Char('/') => {
                self.error = None;
                self.input = Some(Input::Search(String::new()));
                if let Some((_, tree)) = &mut self.document {
                    tree.start_search();
                }
            }
            KeyCode::Char('o') => {
                self.error = None;
                self.input = Some(Input::Address(String::new()));
            }
            KeyCode::Char('p') => {
                self.document = None;
                self.opening = None;
                self.open_folder(Place::Home, None);
            }
            KeyCode::Down | KeyCode::Char('j') => self.go(1),
            KeyCode::Up | KeyCode::Char('k') => self.go(-1),
            KeyCode::PageDown => self.go(page),
            KeyCode::PageUp => self.go(-page),
            KeyCode::Esc | KeyCode::Backspace => _ = self.go_up(),
            code => match &mut self.document {
                Some((place, tree)) => match code {
                    KeyCode::Home | KeyCode::Char('g') => tree.go_to_start(),
                    KeyCode::End | KeyCode::Char('G') => tree.go_to_end(),
                    KeyCode::Enter | KeyCode::Char(' ') => tree.toggle(),
                    KeyCode::Right | KeyCode::Char('l') => tree.right(),
                    KeyCode::Left | KeyCode::Char('h') => {
                        if !tree.left() {
                            self.go_up();
                        }
                    }
                    KeyCode::Char('n') => tree.next_match(true),
                    KeyCode::Char('N') => tree.next_match(false),
                    KeyCode::Char('L') => {
                        if let (Some(info), Place::Server(url)) = (tree.login_needed(), &*place) {
                            let server = url.server();
                            self.ask_for_login(server, *info, None);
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
                    KeyCode::Char('x') => self.forget_selected(),
                    KeyCode::Char('r') => {
                        self.error = None;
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
        let is_logging_in = self.login.as_ref().is_some_and(LoginDialog::is_busy);
        if self.opening.is_some() || is_logging_in {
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
        self.places_area = Rect::ZERO;
        if let Some((_, tree)) = &mut self.document {
            tree.draw(frame, body, &self.picker);
        } else if let Some(folder) = &mut self.folder {
            let mut area = body;
            if body.width >= WIDE && folder.place != Place::Home {
                let parts = [Constraint::Length(PLACES_WIDTH), Constraint::Fill(1)];
                let [left, right] = Layout::horizontal(parts).areas(body);
                self.places_area = draw_places(frame, left, &self.places, &folder.place);
                area = right;
            }
            folder.draw(frame, area);
        }
        self.draw_footer(frame, footer);
        if let Some(login) = &self.login {
            login.draw(frame, body);
        }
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
                spans.push(Span::styled(if i > first { " › " } else { "… › " }, dim()));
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

    fn draw_input(&self, frame: &mut Frame, area: Rect, input: &Input) {
        let (label, text) = match input {
            Input::Search(text) => (" / ", text),
            Input::Address(text) => (" Open a server, or a path: ", text),
        };
        let found = match (input, &self.document, &self.folder) {
            (Input::Address(_), ..) => String::new(),
            (_, Some((_, tree)), _) => tree.found().map_or(String::new(), describe_found),
            (_, None, Some(folder)) => {
                let (shown, all) = folder.counts();
                format!("{shown} of {all} ")
            }
            _ => String::new(),
        };
        // The end is where somebody types
        let space = usize::from(area.width).saturating_sub(label.len() + found.len() + 2);
        let hidden = text.chars().count().saturating_sub(space);
        let text: String = text.chars().skip(hidden).collect();
        let spans = vec![
            Span::styled(label, accent()),
            Span::raw(short(&text, 1000)),
            Span::styled(" ", Modifier::REVERSED),
        ];
        frame.render_widget(Line::from(spans), area);
        frame.render_widget(Line::styled(found, dim()).right_aligned(), area);
    }

    fn draw_footer(&self, frame: &mut Frame, area: Rect) {
        if let Some(input) = &self.input {
            return self.draw_input(frame, area, input);
        }
        let message = self.document.as_ref().and_then(|(_, t)| t.message());
        if let Some(message) = self.error.clone().or(message) {
            let text = Line::styled(format!(" {}", short(&message, 500)), Color::Red);
            return frame.render_widget(text, area);
        }
        let found = self.document.as_ref().and_then(|(_, tree)| tree.found());
        let mut keys = match (&self.document, &self.folder) {
            (Some(_), _) if found.is_some() => vec![
                ("n", "next"),
                ("N", "previous"),
                ("/", "search"),
                ("Esc", "end search"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (Some(_), _) => vec![
                ("↑↓", "move"),
                ("←→", "close, open"),
                ("/", "search"),
                ("E", "open all"),
                ("Esc", "back"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (None, Some(folder)) if folder.place == Place::Home => vec![
                ("↵", "open"),
                ("o", "open an address"),
                ("/", "search"),
                ("x", "forget"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (None, Some(_)) => vec![
                ("↵", "open"),
                ("←", "up"),
                ("/", "search"),
                ("p", "places"),
                ("space", "preview"),
                ("r", "refresh"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (None, None) => vec![("p", "places"), ("o", "open"), ("q", "quit")],
        };
        // Help and quit always stay, and help has the others
        let width = |keys: &[(&str, &str)]| -> usize {
            let widths = keys.iter();
            widths
                .map(|(k, t)| Span::raw(*k).width() + t.len() + 4)
                .sum()
        };
        let found = found.map(describe_found).unwrap_or_default();
        let space = usize::from(area.width).saturating_sub(found.len());
        while keys.len() > 2 && width(&keys) > space {
            keys.remove(keys.len() - 3);
        }
        let mut spans = vec![];
        for (key, text) in keys {
            spans.push(Span::styled(format!(" {key} "), accent()));
            spans.push(Span::styled(format!("{text}  "), dim()));
        }
        frame.render_widget(Line::from(spans), area);
        if width(&[]) < space {
            frame.render_widget(Line::styled(found, dim()).right_aligned(), area);
        }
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
            ("/", "Search in a folder or a document"),
            ("n  N", "Next and previous match"),
            ("p", "The places that were used last"),
            ("o", "Open a server, or a path"),
            ("x", "Forget one of the places"),
            ("r", "Read the folder again"),
            ("E  C", "Open and close all nodes"),
            ("J K", "Scroll the details"),
            ("Tab", "Show the details in a narrow window"),
            ("L", "Log in, if the server asks for it"),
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

/// Which match is selected, and how many there are
fn describe_found((index, count): (Option<usize>, usize)) -> String {
    match (index, count) {
        (_, 0) => "nothing found ".to_string(),
        (Some(index), count) => format!("{} of {count} ", index + 1),
        (None, count) => format!("{count} found "),
    }
}

/// Load one preview after the other. While somebody moves through a list, most of them aren't needed any more.
fn load_previews(sources: &Sources, wanted: &Receiver<(Place, bool)>, sender: &Sender<Event>) {
    while let Ok(first) = wanted.recv() {
        let (place, is_directory) = wanted.try_iter().last().unwrap_or(first);
        let preview = Preview::load(sources, &place, is_directory);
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

/// Without a place, it starts with those that were used last
pub fn run(repo: Repo, logins: &Logins, place: Option<&str>) -> crate::Result<()> {
    let place = place.map_or(Ok(Place::Home), Place::parse)?;
    let (sender, events) = channel();
    let sources = Sources {
        repo,
        logins: logins.clone(),
        recent: Recent::of_user(),
    };
    let is_remote = std::env::var_os("SSH_CONNECTION").is_some();
    let mut app = App::new(sources, is_remote, sender);
    app.has_token = std::env::var("BINC_TOKEN").is_ok_and(|token| !token.is_empty());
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
