//! The full-screen program, to browse folders and servers, and look at documents
//!
//! Everything that happens is an [`Event`] in one channel: keys, answers from servers, and changes to a document. An
//! event changes the state in [`App`], and drawing only reads it. Nothing here waits for a file or a server, that is
//! done in other threads.

mod edit;
mod folder;
mod login;
mod menu;
mod moving;
mod picture;
mod place;
mod recent;
mod style;
mod tree;

use binc_login::Logins;
use binc_repo::{DocHandle, DocumentUrl, Error, LoginInfo, Repo};
use binc_view::moving::Target;
use binc_view::search::Query;
use folder::{Folder, Preview, draw_places};
use login::{Cancel, LoginDialog, Progress};
use menu::{At, Menu};
use picture::Picture;
use place::{Item, Place, Sources};
pub use place::{storage, storage_path};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{self, EnterAlternateScreen, enable_raw_mode};
use ratatui::prelude::*;
use ratatui_image::picker::Picker;
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use recent::Recent;
use std::collections::{HashMap, HashSet};
use std::io::stdout;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};
use style::{accent, dim, short};
use tree::{Exit, Tree, Wanted, Wish};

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
    /// Something of an earlier state of the document, with the number of the history that asked for it
    Past(u64, tree::Found),
    /// Something else didn't work
    Failed(String),
    /// The document was saved, or not, and then somebody wants to go somewhere
    Saved(Result<(), String>, Option<Exit>),
    /// Something on a server was renamed, deleted or put back, with a text about it
    Moved(Result<String, Problem>),
}

/// Why something didn't work
pub struct Problem {
    pub text: String,
    /// Somebody has to log in first
    login: Option<Box<LoginInfo>>,
    /// The address where it is now
    moved: Option<String>,
}

impl From<Error> for Problem {
    fn from(error: Error) -> Problem {
        let mut problem = Problem {
            text: error.to_string(),
            login: None,
            moved: None,
        };
        match error {
            Error::LoginNeeded(login) => {
                problem.text = "This server wants you to log in".to_string();
                problem.login = Some(login);
            }
            Error::Moved(url) => problem.moved = Some(url),
            _ => {}
        }
        problem
    }
}

/// Whether a key is a command. Some keyboards need Ctrl and Alt for symbols.
fn is_control(key: &KeyEvent) -> bool {
    let modifiers = key.modifiers;
    modifiers.contains(KeyModifiers::CONTROL) && !modifiers.contains(KeyModifiers::ALT)
}

/// Something that is typed in the line at the bottom
enum Input {
    /// Words to search for, in a folder or a document
    Search(String),
    Address(String),
    /// The name of a new document in a folder
    NewDocument(String),
    /// A new name, or a path
    Rename(String, Target),
    Restore(String, Target),
    /// Only a yes or a no
    Delete(Target),
}

impl Input {
    /// What is typed, if it is a text
    fn text(&mut self) -> Option<&mut String> {
        match self {
            Input::Search(text)
            | Input::Address(text)
            | Input::NewDocument(text)
            | Input::Rename(text, _)
            | Input::Restore(text, _) => Some(text),
            Input::Delete(_) => None,
        }
    }
}

/// The documents that are being closed. That can take a moment, because the last changes are still sent.
#[derive(Clone, Default)]
struct Closing(Arc<(Mutex<usize>, Condvar)>);

impl Closing {
    fn close(&self, doc: DocHandle) {
        *self.lock() += 1;
        let this = self.clone();
        thread::spawn(move || {
            drop(doc);
            *this.lock() -= 1;
            this.0.1.notify_all();
        });
    }

    fn lock(&self) -> MutexGuard<'_, usize> {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait(&self) {
        let mut count = self.lock();
        while *count > 0 {
            count = self.0.1.wait(count).unwrap_or_else(|e| e.into_inner());
        }
    }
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
    /// What was done, until the next key
    info: Option<String>,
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
    menu: Option<Menu>,
    /// Where to go once the document is closed
    next: Option<Place>,
    /// The node to go to in the document that is opened next
    wanted: Option<(Place, Wanted)>,
    /// The documents that somebody left by following references, to come back to them
    trail: Vec<(Place, Wanted)>,
    closing: Closing,
    /// A text that is to be opened in another program
    text_for_program: Option<String>,
    /// What to print at the end
    last_words: Option<String>,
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
            info: None,
            places: vec![],
            places_area: Rect::ZERO,
            remembered: HashSet::new(),
            input: None,
            login: None,
            is_remote,
            has_token: false,
            menu: None,
            next: None,
            wanted: None,
            trail: vec![],
            closing: Closing::default(),
            text_for_program: None,
            last_words: None,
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
        let closing = self.closing.clone();
        self.spawn(move |Sources { documents, .. }| {
            // It can be the same one
            closing.wait();
            let result = match &place {
                Place::Home => Ok(documents.create()),
                Place::Local(path) => documents.open(path),
                Place::Server(url) => documents.open(url.to_string()),
            };
            Event::Opened(place, result.map_err(Problem::from))
        });
    }

    /// Make a document in the folder, and open it
    fn new_document(&mut self, name: &str) {
        let Some(folder) = self.folder.as_ref().filter(|_| !name.is_empty()) else {
            return;
        };
        let name = match name.contains('.') {
            true => name.to_string(),
            false => format!("{name}.binc"),
        };
        let place = folder.place.join(&name);
        self.error = None;
        self.opening = Some((place.clone(), Instant::now()));
        self.spawn(move |Sources { documents, .. }| {
            let doc = documents.create();
            if let Err(e) = crate::commands::files::set_new_id(&doc) {
                return Event::Opened(place, Err(e.into()));
            }
            let result = match &place {
                Place::Home => Ok(doc),
                Place::Local(path) if path.exists() => {
                    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into())
                }
                Place::Local(path) => doc.save_as(path).map(|()| doc),
                Place::Server(url) => {
                    let url = url.to_string();
                    doc.upload(&url).and_then(|()| documents.open(&url))
                }
            };
            Event::Opened(place, result.map_err(Problem::from))
        });
    }

    /// Close the document that is open, without asking
    fn close_document(&mut self) {
        if let Some((_, tree)) = self.document.take() {
            let (doc, notice) = tree.close();
            self.closing.close(doc);
            self.error.clone_from(&notice);
            self.last_words = notice;
        }
    }

    /// Go somewhere, unless somebody has to decide about changes first
    fn leave(&mut self, exit: Exit) {
        if let Some((_, tree)) = &mut self.document
            && tree.asks_before(exit)
        {
            return;
        }
        self.leave_now(exit);
    }

    fn leave_now(&mut self, exit: Exit) {
        match exit {
            Exit::Quit => {
                self.close_document();
                self.is_done = true;
            }
            Exit::Places => {
                self.opening = None;
                self.trail.clear();
                self.close_document();
                let notice = self.error.take();
                self.open_folder(Place::Home, None);
                self.error = notice;
            }
            Exit::Up if self.next.is_some() => {
                match &self.document {
                    // A new one that was never saved is gone
                    Some((place, tree)) if self.wanted.is_some() && *place != Place::Home => {
                        self.trail.push((place.clone(), tree.here()));
                    }
                    _ => self.trail.clear(),
                }
                self.close_document();
                let notice = self.error.take();
                if let Some(place) = self.next.take() {
                    self.start(place);
                }
                self.error = notice;
            }
            Exit::Up if !self.trail.is_empty() => {
                self.close_document();
                self.go_back();
            }
            Exit::Up => {
                let place = self.document.as_ref().map(|(place, _)| place.clone());
                self.close_document();
                match (place, &mut self.folder) {
                    (Some(place), Some(folder)) if folder.place != Place::Home => {
                        // Its size and time have changed, or it is new
                        folder.load_again();
                        folder.select_name(&place.name());
                        let place = folder.place.clone();
                        self.load_folder(place);
                    }
                    (Some(place), None) => {
                        let notice = self.error.take();
                        if let Some(parent) = place.parent() {
                            self.open_folder(parent, Some(place.name()));
                        }
                        self.error = notice;
                    }
                    _ => {}
                }
            }
        }
    }

    /// Return to the document from which somebody has followed a reference. What went wrong stays on the screen.
    fn go_back(&mut self) -> bool {
        let Some((place, wanted)) = self.trail.pop() else {
            return false;
        };
        let notice = self.error.take();
        self.wanted = Some((place.clone(), wanted));
        self.start(place);
        self.error = notice;
        true
    }

    /// Say what is wrong, and go back if somebody has only followed a reference
    fn cannot_open(&mut self, place: &Place, problem: Problem) {
        let is_wanted = self.wanted.as_ref().is_some_and(|(p, _)| p == place);
        let needs_login = problem.login.is_some();
        self.show_problem(place, problem, Some(place.clone()));
        if is_wanted && !needs_login {
            self.wanted = None;
            self.go_back();
        }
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
        for repo in [&self.sources.repo, &self.sources.documents] {
            _ = repo.tokens_changed(&dialog.server.to_string());
        }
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
            self.wanted = None;
            self.trail.clear();
            return true;
        }
        // First the end of what is going on
        if let Some((_, tree)) = &mut self.document {
            if !tree.step_back() {
                self.leave(Exit::Up);
            }
            return true;
        }
        let Some(folder) = &mut self.folder else {
            return false;
        };
        if !folder.filter.is_empty() {
            folder.set_filter(Query::default());
            return true;
        }
        let place = folder.place.clone();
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
            Event::Terminal(event::Event::Mouse(_)) if self.has_dialog() => {}
            Event::Terminal(event::Event::Paste(text)) => self.paste(&text),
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
                    Err(e) => match e.moved.as_deref().map(Place::parse) {
                        Some(Ok(new)) => self.start(new),
                        _ => self.cannot_open(&place, e),
                    },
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
                        self.close_document();
                        let user = self.user(&place);
                        let mut tree = Tree::new(doc, &place.name(), &user, self.sender.clone());
                        tree.is_stored = self.sources.is_stored;
                        let wanted = self.wanted.take().filter(|(p, _)| *p == place);
                        if let Some((_, wanted)) = wanted {
                            tree.want(wanted);
                        }
                        self.document = Some((place.clone(), tree));
                        // The server may have said where it is before the tree got its events
                        if !self.follow_document() {
                            self.remember(&place);
                        }
                    }
                    Err(e) => self.cannot_open(&place, e),
                }
            }
            // Somebody didn't want to wait for these
            Event::Found(..) | Event::Opened(..) => {}
            Event::Document => {
                if let Some((_, tree)) = &mut self.document {
                    tree.update();
                }
                self.follow_document();
            }
            Event::Moved(result) => self.moved(result),
            Event::Picture(picture) => {
                if let Some((_, tree)) = &mut self.document {
                    tree.set_picture(picture);
                }
            }
            Event::Past(id, found) => {
                if let Some((_, tree)) = &mut self.document {
                    tree.set_past(id, found);
                }
            }
            Event::Failed(reason) => self.error = Some(reason),
            Event::Saved(result, exit) => {
                if let Some((place, tree)) = &mut self.document {
                    if let Some(new) = tree.saved(&result) {
                        *place = new;
                    }
                    if let Some(exit) = exit.filter(|_| result.is_ok()) {
                        self.leave(exit);
                    }
                }
            }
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

    /// Which commands there are now
    fn at(&self) -> At {
        match (&self.document, &self.folder) {
            (Some((_, tree)), _) if tree.is_in_history() => At::Past,
            (Some(_), _) => At::Document,
            (None, Some(folder)) if folder.place.is_trash() => At::Trash,
            (None, Some(folder)) if folder.place != Place::Home => At::Folder,
            _ => At::Places,
        }
    }

    /// Whether something is in front of the folder or document
    fn has_dialog(&self) -> bool {
        let in_document = self.document.as_ref().is_some_and(|(_, t)| t.is_modal());
        self.login.is_some() || self.menu.is_some() || in_document
    }

    /// Text from the clipboard. It only goes where somebody types, and never means keys.
    fn paste(&mut self, text: &str) {
        if self.login.is_some() || self.menu.is_some() {
            return;
        }
        if self.input.is_some() {
            let clean = |c: char| if c.is_control() { ' ' } else { c };
            let mut text: String = text.trim().chars().take(10_000).map(clean).collect();
            // Only one search, for all of it
            let Some(last) = text.pop() else { return };
            let Some(typed) = self.input.as_mut().and_then(Input::text) else {
                return;
            };
            typed.push_str(&text);
            self.type_key(KeyCode::Char(last));
        } else if let Some((_, tree)) = &mut self.document {
            tree.paste(text);
        }
    }

    /// Something was typed in the line at the bottom
    fn type_key(&mut self, code: KeyCode) {
        let Some(input) = &mut self.input else { return };
        let Some(text) = input.text() else {
            let is_yes = matches!(code, KeyCode::Enter | KeyCode::Char('y' | 'Y'));
            return self.end_input(is_yes);
        };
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
                    Ok(place) if self.document.is_none() => self.start(place),
                    Ok(place) => {
                        self.next = Some(place);
                        self.leave(Exit::Up);
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            Some(Input::NewDocument(name)) if is_accepted => self.new_document(name.trim()),
            Some(Input::Rename(text, target) | Input::Restore(text, target))
                if is_accepted && !text.trim().is_empty() =>
            {
                self.move_to(target, text.trim());
            }
            Some(Input::Delete(target)) if is_accepted => self.delete(target),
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
        let control = is_control(&key);
        if control && key.code == KeyCode::Char('c') {
            // The second time, nothing is asked any more
            let is_asking = self.document.as_ref().is_some_and(|(_, t)| t.is_asking());
            return match is_asking {
                true => self.leave_now(Exit::Quit),
                false => self.leave(Exit::Quit),
            };
        }
        if self.login.is_some() {
            return self.login_key(key.code);
        }
        if self.input.is_some() {
            if !control {
                self.type_key(key.code);
            }
            return;
        }
        if let Some(menu) = self.menu.as_mut().filter(|_| !control) {
            match menu.key(key) {
                menu::Answer::Nothing => {}
                menu::Answer::Close => self.menu = None,
                menu::Answer::Run(key) => {
                    self.menu = None;
                    self.key(key);
                }
            }
            return;
        }
        if let Some((_, tree)) = &mut self.document
            && tree.is_modal()
        {
            let wish = tree.key(key);
            return self.grant(wish);
        }
        // Somebody stayed
        self.next = None;
        self.info = None;
        if self.document.is_some() {
            self.wanted = None;
        }
        let page = match (&self.document, &self.folder) {
            (Some((_, tree)), _) => tree.page(),
            (_, Some(folder)) => folder.page(),
            _ => 0,
        };
        match key.code {
            KeyCode::Char('d') if control => self.go(page / 2),
            KeyCode::Char('u') if control => self.go(-page / 2),
            KeyCode::Char(_) if control && self.document.is_none() => {}
            KeyCode::Char(_) if control => self.key_for_document(key),
            KeyCode::Char('q') => self.leave(Exit::Quit),
            KeyCode::Char('?' | ':') => {
                self.error = None;
                self.menu = Some(Menu::new(self.at()));
            }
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
            KeyCode::Char('p') => self.leave(Exit::Places),
            KeyCode::Up | KeyCode::Down if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.key_for_document(key);
            }
            KeyCode::Down | KeyCode::Char('j') => self.go(1),
            KeyCode::Up | KeyCode::Char('k') => self.go(-1),
            KeyCode::PageDown => self.go(page),
            KeyCode::PageUp => self.go(-page),
            KeyCode::Esc | KeyCode::Backspace => _ = self.go_up(),
            KeyCode::Char('R') if self.at() != At::Places => self.start_renaming(),
            KeyCode::Char('b') if self.at() != At::Places => self.start_restoring(),
            _ if self.document.is_some() => self.key_for_document(key),
            KeyCode::Home | KeyCode::Char('g') => self.go(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.go(isize::MAX),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.open_selected(),
            KeyCode::Left | KeyCode::Char('h') => _ = self.go_up(),
            KeyCode::Char(' ') => self.load_preview(true),
            KeyCode::Char('x') if self.at() == At::Places => self.forget_selected(),
            KeyCode::Char('x') | KeyCode::Delete => self.start_deleting(),
            KeyCode::Char('T') => self.open_trash(),
            KeyCode::Char('n') if self.at() == At::Folder => {
                self.error = None;
                self.input = Some(Input::NewDocument(String::new()));
            }
            KeyCode::Char('r') => {
                self.error = None;
                if let Some(folder) = &mut self.folder {
                    folder.load_again();
                    let place = folder.place.clone();
                    self.load_folder(place);
                }
            }
            _ => {}
        }
    }

    fn key_for_document(&mut self, key: KeyEvent) {
        self.error = None;
        if let Some((_, tree)) = &mut self.document {
            let wish = tree.key(key);
            self.grant(wish);
        }
    }

    /// Do what the document can't do itself
    fn grant(&mut self, wish: Wish) {
        match wish {
            Wish::Nothing => {}
            Wish::GoUp => _ = self.go_up(),
            Wish::Leave(exit) => self.leave_now(exit),
            Wish::Restore => self.start_restoring(),
            Wish::Program(text) => self.text_for_program = Some(text),
            Wish::Follow(following) => {
                self.next = Some(following.place.clone());
                self.wanted = Some((following.place, following.wanted));
                self.leave(Exit::Up);
            }
            Wish::Login(info) => {
                if let Some((Place::Server(url), _)) = &self.document {
                    let server = url.server();
                    self.ask_for_login(server, *info, None);
                }
            }
        }
    }

    /// When to draw again, although nothing happens
    fn next_frame(&self) -> Option<Duration> {
        let is_logging_in = self.login.as_ref().is_some_and(LoginDialog::is_busy);
        if self.opening.is_some() || is_logging_in {
            return Some(style::frame_delay());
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
        if let Some(menu) = &mut self.menu {
            let time = self.last_frame.as_secs_f64() * 1000.0;
            menu.draw(frame, body, &format!("last frame: {time:.1} ms"));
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
            Input::NewDocument(text) => (" Name of the new document: ", text),
            Input::Rename(text, _) => (" New name, or a path: ", text),
            Input::Restore(text, _) => (" Put it back as: ", text),
            Input::Delete(target) => return draw_delete(frame, area, target),
        };
        let found = match (input, &self.document, &self.folder) {
            (Input::Search(_), Some((_, tree)), _) => {
                tree.found().map_or(String::new(), describe_found)
            }
            (Input::Search(_), None, Some(folder)) => {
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
        let error = self.error.clone().map(|text| (text, true));
        // What happened to the document since then is more important
        let info = self.info.clone().map(|text| (text, false));
        let message = message.clone().filter(|m| m.1).or(info).or(message);
        if let Some((message, is_problem)) = error.or(message) {
            let color = if is_problem { Color::Red } else { Color::Green };
            let text = Line::styled(format!(" {}", short(&message, 500)), color);
            return frame.render_widget(text, area);
        }
        let found = self.document.as_ref().and_then(|(_, tree)| tree.found());
        let mut keys = match (&self.document, &self.folder) {
            (Some((_, tree)), _) => tree.keys(),
            (None, Some(folder)) if folder.place == Place::Home => vec![
                ("↵", "open"),
                ("o", "open an address"),
                ("/", "search"),
                ("x", "forget"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (None, Some(folder)) if folder.place.is_trash() => vec![
                ("↵", "open"),
                ("←", "up"),
                ("b", "put back"),
                ("x", "remove for good"),
                ("/", "search"),
                ("?", "help"),
                ("q", "quit"),
            ],
            (None, Some(_)) => vec![
                ("↵", "open"),
                ("←", "up"),
                ("/", "search"),
                ("n", "new document"),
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
}

/// The question before something is deleted
fn draw_delete(frame: &mut Frame, area: Rect, target: &Target) {
    let name = short(&target.name(), 60);
    let text = match Place::Server(target.url.clone()).is_deleted() {
        true => format!(" Remove {name} for good? Nobody can undo this. "),
        false => format!(" Put {name} into the trash of the server? "),
    };
    let spans = vec![Span::raw(text), Span::styled("y/n", accent())];
    frame.render_widget(Line::from(spans), area);
}

/// Which match is selected, and how many there are
fn describe_found((index, count): (Option<usize>, usize)) -> String {
    match (index, count) {
        (_, 0) => "nothing found ".to_string(),
        (Some(index), count) => format!("{} of {count} ", index + 1),
        (None, count) => format!("{count} found "),
    }
}

/// The addresses of the servers that were used last, or that have a login
pub fn servers(logins: &Logins) -> Vec<String> {
    let recent = recent::Recent::of_user().load().into_iter();
    let logins = logins.servers().into_iter();
    let logins = logins.filter_map(|server| Place::parse(&server).ok());
    let mut servers: Vec<String> = vec![];
    for place in recent.chain(logins) {
        if let Place::Server(url) = place {
            let server = url.server().to_string();
            if !servers.contains(&server) {
                servers.push(server);
            }
        }
    }
    servers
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
    let keyboard = Keyboard::default();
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
            keyboard.start(app.sender.clone());
        }
        let first = match app.next_frame() {
            Some(time) => events.recv_timeout(time),
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        // Everything that happened in the meantime needs only one frame
        for event in first.into_iter().chain(events.try_iter().take(1000)) {
            app.handle(event);
        }
        if let Some(text) = app.text_for_program.take() {
            let result = keyboard.lend(terminal, || edit::edit_in(&edit::program(), &text))?;
            if let Some((_, tree)) = &mut app.document {
                tree.set_text(result.map_err(|e| e.to_string()));
            }
        }
    }
    Ok(())
}

/// The thread that reads what happens in the terminal. Another program can have it for a while.
#[derive(Clone, Default)]
struct Keyboard(Arc<(Mutex<Reading>, Condvar)>);

#[derive(Default, PartialEq)]
enum Reading {
    #[default]
    On,
    /// The thread has to stop
    Stopping,
    /// It has stopped
    Off,
}

impl Keyboard {
    fn start(&self, sender: Sender<Event>) {
        let this = self.clone();
        thread::spawn(move || {
            loop {
                let mut state = this.lock();
                while *state != Reading::On {
                    *state = Reading::Off;
                    this.0.1.notify_all();
                    state = this.0.1.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                drop(state);
                // Not `read` alone, because nothing could stop that
                match event::poll(Duration::from_millis(200)) {
                    Ok(false) => continue,
                    Ok(true) => {}
                    Err(_) => return,
                }
                let Ok(event) = event::read() else { return };
                if sender.send(Event::Terminal(event)).is_err() {
                    return;
                }
            }
        });
    }

    fn lock(&self) -> MutexGuard<'_, Reading> {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Let another program use the terminal
    fn lend<R>(
        &self,
        terminal: &mut ratatui::DefaultTerminal,
        run: impl FnOnce() -> R,
    ) -> std::io::Result<R> {
        let mut state = self.lock();
        *state = Reading::Stopping;
        while *state != Reading::Off {
            state = self.0.1.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        drop(state);
        end_modes();
        ratatui::try_restore()?;
        let result = run();
        enable_raw_mode()?;
        let everything = terminal::Clear(terminal::ClearType::All);
        execute!(stdout(), EnterAlternateScreen, everything)?;
        start_modes()?;
        // Draw all of the next frame. `Terminal::clear` would ask where the cursor is, and fail without an answer.
        terminal.swap_buffers();
        *self.lock() = Reading::On;
        self.0.1.notify_all();
        Ok(result)
    }
}

/// With bracketed paste, text from the clipboard is one event. As keys, it could do anything.
fn start_modes() -> std::io::Result<()> {
    execute!(stdout(), EnableMouseCapture, EnableBracketedPaste)
}

fn end_modes() {
    _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste);
}

/// Without a place, it starts with those that were used last
pub fn run(new_repo: impl Fn() -> Repo, logins: &Logins, place: Option<&str>) -> crate::Result<()> {
    let place = place.map_or(Ok(Place::Home), Place::parse)?;
    let (sender, events) = channel();
    // Only what somebody opens is stored, not what is shown before that
    let storage = place::storage();
    let documents = new_repo();
    let sources = Sources {
        repo: new_repo(),
        is_stored: storage.is_some(),
        documents: match storage {
            Some(folder) => documents.with_storage(folder),
            None => documents,
        },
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
        end_modes();
        hook(info);
    }));
    let result = start_modes().and_then(|()| run_app(&mut terminal, &mut app, &events));
    end_modes();
    ratatui::restore();
    app.close_document();
    app.closing.wait();
    if let Some(text) = app.last_words {
        eprintln!("{}", crate::text::safe(&text));
    }
    Ok(result?)
}

#[cfg(test)]
mod tests;
