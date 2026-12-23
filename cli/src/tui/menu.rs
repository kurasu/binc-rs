//! Everything that the program can do, as a list to search in. It is the help as well.

use super::style::{accent, dim, panel, scroll, selected, short};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph};

/// Where a command does something
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum At {
    Everywhere,
    Places,
    Folder,
    /// What was deleted on a server
    Trash,
    Document,
    /// An earlier state of a document
    Past,
}

/// A command is the same as its key, so both always do the same
pub struct Command {
    keys: &'static str,
    /// `None` for what is only a hint, such as the arrows
    key: Option<(KeyCode, KeyModifiers)>,
    pub text: &'static str,
    at: &'static [At],
}

const fn key(c: char, keys: &'static str, text: &'static str, at: &'static [At]) -> Command {
    code(KeyCode::Char(c), keys, text, at)
}

const fn code(code: KeyCode, keys: &'static str, text: &'static str, at: &'static [At]) -> Command {
    let key = Some((code, KeyModifiers::NONE));
    Command {
        keys,
        key,
        text,
        at,
    }
}

const fn with(
    modifier: KeyModifiers,
    code: KeyCode,
    keys: &'static str,
    text: &'static str,
    at: &'static [At],
) -> Command {
    let key = Some((code, modifier));
    Command {
        keys,
        key,
        text,
        at,
    }
}

const fn hint(keys: &'static str, text: &'static str, at: &'static [At]) -> Command {
    let key = None;
    Command {
        keys,
        key,
        text,
        at,
    }
}

use At::{Document, Everywhere, Folder, Past, Places, Trash};

const LISTS: &[At] = &[Places, Folder, Trash];
const NOW: &[At] = &[Document];
const TREES: &[At] = &[Document, Past];

pub const COMMANDS: &[Command] = &[
    key('a', "a", "Add a node after this one, or a value", NOW),
    key('A', "A", "Add a node in this one", NOW),
    key('e', "e", "Change the name, or the selected value", NOW),
    key('t', "t", "Change the type", NOW),
    key('#', "#", "Add a tag, or take one away", NOW),
    code(
        KeyCode::Tab,
        "Tab",
        "To the values and comments, and back",
        TREES,
    ),
    key(
        'f',
        "f ↵",
        "Go to the node that the selected reference means",
        NOW,
    ),
    key('c', "c", "Write a comment", NOW),
    key(
        'v',
        "v",
        "Resolve the selected comment, or open it again",
        NOW,
    ),
    key('m', "m", "Pick up a node, to put it elsewhere", NOW),
    with(
        KeyModifiers::SHIFT,
        KeyCode::Up,
        "Shift+↑",
        "Move a node up",
        NOW,
    ),
    with(
        KeyModifiers::SHIFT,
        KeyCode::Down,
        "Shift+↓",
        "Move a node down",
        NOW,
    ),
    with(
        KeyModifiers::SHIFT,
        KeyCode::Right,
        "Shift+→",
        "Move a node into the one above",
        NOW,
    ),
    with(
        KeyModifiers::SHIFT,
        KeyCode::Left,
        "Shift+←",
        "Move a node out of its parent",
        NOW,
    ),
    key('x', "x", "Remove", NOW),
    key('u', "u ^Z", "Undo", NOW),
    key('U', "U ^R", "Do again what was undone", NOW),
    key('H', "H", "Show the history", NOW),
    code(KeyCode::Left, "←", "One change earlier", &[Past]),
    code(KeyCode::Right, "→", "One change later", &[Past]),
    key('[', "[", "To the snapshot before", &[Past]),
    key(']', "]", "To the next snapshot", &[Past]),
    key('<', "<", "A tenth of the history back", &[Past]),
    key('>', ">", "A tenth of the history forward", &[Past]),
    key('g', "g", "To the start of the history", &[Past]),
    key('G', "G", "To the end of the history", &[Past]),
    key(
        'd',
        "d",
        "Show what this change did, or all changes since then",
        &[Past],
    ),
    key('n', "n", "To the next node that is different", &[Past]),
    key('N', "N", "To the previous node that is different", &[Past]),
    key('H', "H Esc", "Back to now", &[Past]),
    key('s', "s", "Mark this version, with a name", NOW),
    with(
        KeyModifiers::CONTROL,
        KeyCode::Char('s'),
        "^S",
        "Save the file",
        NOW,
    ),
    key('E', "E", "Open all nodes", TREES),
    key('C', "C", "Close all nodes", TREES),
    key('J', "J", "Scroll the details down", TREES),
    key('K', "K", "Scroll the details up", TREES),
    key('r', "r", "Connect now, without a connection", NOW),
    key('!', "!", "Decide about changes that may be lost", NOW),
    key('L', "L", "Log in, if the server asks for it", NOW),
    key('n', "n", "Make a new document", &[Folder]),
    code(KeyCode::Enter, "↵", "Open", LISTS),
    key(' ', "space", "Look inside, without opening", LISTS),
    key('r', "r", "Read the folder again", LISTS),
    key('x', "x", "Forget one of the places", &[Places]),
    key(
        'R',
        "R",
        "Rename or move it, on a server",
        &[Folder, Document],
    ),
    key('x', "x", "Put it into the trash of the server", &[Folder]),
    key('T', "T", "Show the trash of the server", &[Folder]),
    key('b', "b", "Put back what was deleted", &[Trash, Document]),
    key('x', "x", "Remove it for good", &[Trash]),
    key('/', "/", "Search", &[Everywhere]),
    key('n', "n", "To the next match", NOW),
    key('N', "N", "To the previous match", NOW),
    key('p', "p", "The places that were used last", &[Everywhere]),
    key('o', "o", "Open a server, or a path", &[Everywhere]),
    code(KeyCode::Esc, "Esc", "Back", &[Everywhere]),
    key('q', "q", "Quit", &[Everywhere]),
    hint("↑ ↓ k j", "Move", &[Everywhere]),
    hint(
        "← → h l",
        "Close and open",
        &[Places, Folder, Trash, Document],
    ),
    hint(
        "PgUp PgDn ^U ^D",
        "Move by a page, or by half of one",
        &[Everywhere],
    ),
    hint("g G", "First and last", &[Places, Folder, Trash, Document]),
];

/// What a key means for the menu
pub enum Answer {
    Nothing,
    Close,
    /// Do the same as this key
    Run(KeyEvent),
}

pub struct Menu {
    at: At,
    query: String,
    selected: usize,
    top: usize,
}

impl Menu {
    pub fn new(at: At) -> Menu {
        Menu {
            at,
            query: String::new(),
            selected: 0,
            top: 0,
        }
    }

    /// The commands for this place, with all words of the query
    fn found(&self) -> Vec<&'static Command> {
        let query = self.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let is_here = |c: &&Command| c.at.contains(&At::Everywhere) || c.at.contains(&self.at);
        let is_wanted = |c: &&Command| {
            let text = c.text.to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        COMMANDS.iter().filter(is_here).filter(is_wanted).collect()
    }

    pub fn key(&mut self, key: KeyEvent) -> Answer {
        let count = self.found().len();
        match key.code {
            KeyCode::Esc => return Answer::Close,
            KeyCode::Backspace if self.query.is_empty() => return Answer::Close,
            // The key that opened it
            KeyCode::Char('?' | ':') if self.query.is_empty() => return Answer::Close,
            KeyCode::Enter => {
                let command = self.found().get(self.selected).copied();
                return match command.and_then(|c| c.key) {
                    Some((code, modifiers)) => Answer::Run(KeyEvent::new(code, modifiers)),
                    None => Answer::Nothing,
                };
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(count.saturating_sub(1)),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::PageDown => {
                self.selected = (self.selected + 10).min(count.saturating_sub(1));
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
            }
            KeyCode::Char(c) => {
                self.query.push(c);
                self.selected = 0;
            }
            _ => {}
        }
        Answer::Nothing
    }

    /// The hint is shown at the bottom
    pub fn draw(&mut self, frame: &mut Frame, area: Rect, hint: &str) {
        // The height stays while somebody types
        let all = Menu::new(self.at).found().len() as u16;
        let height = Constraint::Length((all + 4).min(area.height));
        let area = area.centered(Constraint::Length(64), height);
        let found = self.found();
        let block = panel("Everything you can do").border_style(accent());
        let block = block.title_bottom(Line::styled(format!(" {hint} "), dim()).right_aligned());
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        let [typed, _, list] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(inner);
        let mut spans = vec![Span::styled("› ", accent())];
        match self.query.as_str() {
            "" => {
                spans.push(Span::styled(" ", Modifier::REVERSED));
                spans.push(Span::styled("type to search, ↵ does it", dim()));
            }
            query => {
                spans.push(short(query, 60).into());
                spans.push(Span::styled(" ", Modifier::REVERSED));
            }
        }
        frame.render_widget(Line::from(spans), typed);
        if found.is_empty() {
            return frame.render_widget(Line::styled("Nothing found", dim()), list);
        }
        let height = usize::from(list.height);
        self.top = scroll(self.top, self.selected, height, found.len());
        let rows = found.iter().skip(self.top).take(height);
        let rows = rows.map(|command| {
            let keys = Span::styled(format!("{:<17}", command.keys), accent());
            Line::from(vec![keys, command.text.into()])
        });
        frame.render_widget(Paragraph::new(rows.collect::<Vec<_>>()), list);
        let row = (self.selected - self.top) as u16;
        let row = Rect::new(list.x, list.y + row, list.width, 1).intersection(list);
        frame.buffer_mut().set_style(row, selected());
    }
}
