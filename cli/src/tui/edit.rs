//! Where somebody types a name, a value or a comment, and what it is for

use super::style::{accent, dim, panel, short, wrap};
use binc::comments::CommentId;
use binc::node_id::NodeId;
use binc_repo::View;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph};
use ratatui_textarea::{CursorMove, TextArea, WrapMode};
use std::fs;
use std::io::{self, Write};
use std::process::Command;
use std::time::SystemTime;

/// Longer texts would make every key slow
pub const LONGEST: usize = 1_000_000;

/// What the text is for
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The name of a new node, after another one or at the end
    NewNode {
        parent: NodeId,
        after: Option<NodeId>,
        kind: String,
    },
    Name(NodeId),
    Type(NodeId),
    /// Adds the tag, or removes it if the node has it
    Tag(NodeId),
    /// A name and a value
    NewAttribute(NodeId),
    Attribute(NodeId, String),
    Comment {
        node: NodeId,
        parent: Option<CommentId>,
    },
    CommentText(CommentId),
    Snapshot,
    /// The path of a new file
    SaveAs,
}

impl Target {
    /// Use the ids from the server, once it has confirmed what they are for
    pub fn resolve(&mut self, view: &View) {
        match self {
            Target::NewNode { parent, after, .. } => {
                *parent = view.resolve(*parent);
                *after = after.map(|id| view.resolve(id));
            }
            Target::Name(node)
            | Target::Type(node)
            | Target::Tag(node)
            | Target::NewAttribute(node)
            | Target::Attribute(node, _) => *node = view.resolve(*node),
            Target::Comment { node, parent } => {
                *node = view.resolve(*node);
                *parent = parent.map(|id| view.nodes().resolve_comment(id));
            }
            Target::CommentText(id) => *id = view.nodes().resolve_comment(*id),
            Target::Snapshot | Target::SaveAs => {}
        }
    }
}

/// What a key means for the editor
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// The editor stays open
    Nothing,
    Save,
    Cancel,
    /// Open the text in the program that the user prefers
    Program,
}

pub struct Editor {
    pub target: Target,
    title: String,
    area: TextArea<'static>,
    /// The text can have several lines
    is_long: bool,
    /// What was there before, to notice changes by others
    pub original: String,
    pub problem: Option<String>,
    /// Esc was pressed once, although something was typed
    is_leaving: bool,
}

impl Editor {
    pub fn new(target: Target, title: String, text: &str, is_long: bool) -> Editor {
        let mut editor = Editor {
            target,
            title: short(&title, 100),
            area: TextArea::default(),
            is_long: is_long || text.contains('\n'),
            original: text.to_string(),
            problem: None,
            is_leaving: false,
        };
        editor.set_text(text);
        editor
    }

    pub fn set_text(&mut self, text: &str) {
        let mut area = TextArea::new(text.split('\n').map(Into::into).collect());
        area.set_cursor_line_style(Style::new());
        area.set_wrap_mode(match self.is_long {
            true => WrapMode::WordOrGlyph,
            false => WrapMode::None,
        });
        area.move_cursor(CursorMove::Bottom);
        area.move_cursor(CursorMove::End);
        self.area = area;
    }

    pub fn text(&self) -> String {
        self.area.lines().join("\n")
    }

    pub fn key(&mut self, key: KeyEvent) -> Answer {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let was_leaving = std::mem::take(&mut self.is_leaving);
        self.problem = None;
        match key.code {
            KeyCode::Esc if was_leaving || self.text() == self.original => return Answer::Cancel,
            KeyCode::Esc => {
                self.is_leaving = true;
                self.problem = Some("Press Esc again to throw this text away".to_string());
            }
            KeyCode::Char('s') if control && !alt => return Answer::Save,
            KeyCode::Char('e') if control && !alt && self.is_long => return Answer::Program,
            KeyCode::Char('z') if control && !alt => _ = self.area.undo(),
            KeyCode::Enter if !self.is_long => return Answer::Save,
            KeyCode::Char('m') if control && !self.is_long => return Answer::Save,
            KeyCode::Tab if !self.is_long => {}
            // Some keyboards need both for symbols
            KeyCode::Char(c) if control && alt => self.area.insert_char(c),
            _ => _ = self.area.input(key),
        }
        Answer::Nothing
    }

    /// Text from the clipboard, where the end of a line is not the key for it
    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.problem = None;
        if self.text().len() + text.len() > LONGEST {
            self.problem = Some("This is too long".to_string());
        } else if self.is_long {
            self.area.insert_str(text);
        } else {
            self.area
                .insert_str(text.trim_matches('\n').replace('\n', " "));
        }
    }

    /// The height without a problem
    pub fn height(&self, area: Rect) -> u16 {
        let height = match self.is_long {
            true => (area.height / 2).max(8),
            false => 3,
        };
        height.min(area.height)
    }

    /// Draws it at the bottom of an area, so that most of the tree stays visible
    pub fn draw(&self, frame: &mut Frame, area: Rect) {
        let width = area.width.saturating_sub(4).max(1);
        let problem = self.problem.as_ref();
        let problem = problem.map_or(vec![], |text| wrap(&short(text, 500), width.into()));
        let lines = problem.len().min(4) as u16;
        let area = Rect {
            y: (area.bottom() - self.height(area))
                .saturating_sub(lines)
                .max(area.y),
            height: (self.height(area) + lines).min(area.height),
            ..area
        };
        let keys: &[(&str, &str)] = match self.is_long {
            true => &[("^S", "save"), ("^E", "other editor"), ("Esc", "cancel")],
            false => &[("↵", "save"), ("Esc", "cancel")],
        };
        let mut spans = vec![Span::raw(" ")];
        for (key, text) in keys {
            spans.push(Span::styled(format!("{key} "), accent()));
            spans.push(Span::styled(format!("{text}  "), dim()));
        }
        let block = panel(&self.title).title_bottom(Line::from(spans).right_aligned());
        let block = block.border_style(accent());
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        let [text, below] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(lines)]).areas(inner);
        frame.render_widget(&self.area, text);
        let problem: Vec<Line> = problem.into_iter().map(Line::from).collect();
        frame.render_widget(Paragraph::new(problem).style(Color::Red), below);
    }
}

/// The program that the user prefers for texts
pub fn program() -> String {
    let set = ["VISUAL", "EDITOR"].iter().find_map(|name| {
        let value = std::env::var(name).ok()?;
        (!value.trim().is_empty()).then_some(value)
    });
    let default = if cfg!(windows) { "notepad" } else { "vi" };
    set.unwrap_or(default.to_string())
}

/// Let somebody edit a text in another program, and wait until it ends
pub fn edit_in(program: &str, text: &str) -> io::Result<String> {
    let time = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    let name = format!("binc-{}-{}.txt", std::process::id(), time.as_nanos());
    let path = std::env::temp_dir().join(name);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        // Other people on this computer can't read it
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        options.open(&path)?.write_all(text.as_bytes())?;
        // It can have options, such as `code --wait`
        let mut words = program.split_whitespace();
        let mut command = Command::new(words.next().unwrap_or_default());
        let status = command.args(words).arg(&path).status()?;
        if !status.success() {
            return Err(io::Error::other(format!("{program} ended with {status}")));
        }
        let mut new = fs::read_to_string(&path)?;
        // Most programs end the last line, whether it was or not
        if new.ends_with('\n') && !text.ends_with('\n') {
            new.pop();
            if new.ends_with('\r') {
                new.pop();
            }
        }
        match new.len() {
            0..=LONGEST => Ok(new),
            _ => Err(io::Error::other("the text is too long")),
        }
    })();
    _ = fs::remove_file(path);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(editor: &mut Editor, code: KeyCode) -> Answer {
        editor.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn typing() {
        let mut editor = Editor::new(Target::Snapshot, "Name".into(), "ab", false);
        assert_eq!(press(&mut editor, KeyCode::Left), Answer::Nothing);
        press(&mut editor, KeyCode::Char('ä'));
        // An address from a web page can end with a new line, which must not save it
        editor.paste(" 1\r\n2\n");
        assert_eq!(editor.text(), "aä 1 2b");
        assert_eq!(press(&mut editor, KeyCode::Esc), Answer::Nothing);
        press(&mut editor, KeyCode::Left);
        assert_eq!(press(&mut editor, KeyCode::Esc), Answer::Nothing);
        assert_eq!(press(&mut editor, KeyCode::Esc), Answer::Cancel);
        assert_eq!(press(&mut editor, KeyCode::Enter), Answer::Save);

        let mut editor = Editor::new(Target::Snapshot, "Text".into(), "a", true);
        assert_eq!(press(&mut editor, KeyCode::Enter), Answer::Nothing);
        editor.paste("b\r\nc");
        assert_eq!(editor.text(), "a\nb\nc");
        let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert_eq!(editor.key(save), Answer::Save);
        let editor = Editor::new(Target::Snapshot, "Text".into(), "same", true);
        assert_eq!({ editor }.key(KeyCode::Esc.into()), Answer::Cancel);
    }

    #[cfg(unix)]
    #[test]
    fn other_programs() {
        use std::os::unix::fs::PermissionsExt;
        let script = std::env::temp_dir().join(format!("binc-edit-{}.sh", std::process::id()));
        fs::write(&script, "ls -l \"$2\" >> \"$2\"\necho \"$1\" >> \"$2\"\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let text = edit_in(&format!("sh {} new", script.display()), "old\n").unwrap();
        assert!(text.starts_with("old\n-rw-------"), "{text}");
        assert!(text.ends_with("new\n"));
        // The file is gone
        let path = text
            .split_whitespace()
            .find(|w| w.contains("binc-") && w.ends_with(".txt"));
        assert!(!std::path::Path::new(path.unwrap()).exists());
        assert_eq!(edit_in("true", "old").unwrap(), "old");
        assert!(edit_in("false", "old").is_err());
        assert!(edit_in("/no such program", "old").is_err());
        fs::remove_file(script).unwrap();
    }
}
