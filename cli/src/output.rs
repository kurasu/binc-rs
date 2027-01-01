//! What commands print, and how they fail. Results go to the output, and everything else to the error output.

use crate::text::{safe, safe_json, safe_lines};
use binc::error::InvalidOperation;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::fmt::Display;
use std::io::{self, BufWriter, IsTerminal, StdoutLock, Write};
use std::process::ExitCode;

/// The version of everything that is printed as JSON. Something new only adds fields, and doesn't change it.
const JSON_VERSION: u64 = 1;

/// Why a command failed. Scripts can rely on the names and numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Failed,
    /// The command doesn't make sense as it was written
    Usage,
    /// It needs a yes, and there is nobody to ask
    NeedsYes,
    /// There is no such file, document, node or version
    NotFound,
    /// Several nodes have that name
    Ambiguous,
    NoConnection,
    LoginNeeded,
    /// The server refused it, or the rules for documents
    Refused,
    Damaged,
    InUse,
    /// There is something with that name already
    Exists,
    /// Nobody can tell whether the server has made the change
    Unclear,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Failed => "failed",
            Kind::Usage => "usage",
            Kind::NeedsYes => "needs_yes",
            Kind::NotFound => "not_found",
            Kind::Ambiguous => "ambiguous",
            Kind::NoConnection => "no_connection",
            Kind::LoginNeeded => "login_needed",
            Kind::Refused => "refused",
            Kind::Damaged => "damaged",
            Kind::InUse => "in_use",
            Kind::Exists => "exists",
            Kind::Unclear => "unclear",
        }
    }

    /// Those are in the help as well
    pub fn exit_code(self) -> u8 {
        match self {
            Kind::Failed | Kind::InUse | Kind::Exists => 1,
            Kind::Usage | Kind::NeedsYes => 2,
            Kind::NotFound | Kind::Ambiguous => 3,
            Kind::NoConnection => 4,
            Kind::LoginNeeded => 5,
            Kind::Refused => 6,
            Kind::Damaged => 7,
            Kind::Unclear => 8,
        }
    }
}

#[derive(Debug)]
pub struct Failure {
    pub kind: Kind,
    pub message: String,
    /// The reader of the output is gone, such as after `| head`. That is no problem.
    is_closed: bool,
}

pub type Result<T> = std::result::Result<T, Failure>;

impl Failure {
    pub fn new(kind: Kind, message: impl Display) -> Failure {
        Failure {
            kind,
            message: message.to_string(),
            is_closed: false,
        }
    }

    pub fn usage(message: impl Display) -> Failure {
        Failure::new(Kind::Usage, message)
    }

    /// Say what it is about
    pub fn at(self, what: impl Display) -> Failure {
        let message = format!("{what}: {}", self.message);
        Failure { message, ..self }
    }

    pub fn report(&self, is_json: bool) -> ExitCode {
        if self.is_closed {
            return ExitCode::SUCCESS;
        }
        let text = match is_json {
            true => {
                let error = json!({"kind": self.kind.name(), "message": self.message});
                safe_json(&with_version(json!({ "error": error })).to_string()).into_owned()
            }
            false => format!("Error: {}", safe_lines(&self.message)),
        };
        // Nobody may be there to read it
        let _ = writeln!(io::stderr(), "{text}");
        ExitCode::from(self.kind.exit_code())
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Failure::new(Kind::Failed, message)
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure::new(Kind::Failed, message)
    }
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        let kind = match e.kind() {
            io::ErrorKind::NotFound => Kind::NotFound,
            io::ErrorKind::AlreadyExists => Kind::Exists,
            _ => Kind::Failed,
        };
        Failure::new(kind, e)
    }
}

impl From<binc::error::Error> for Failure {
    fn from(e: binc::error::Error) -> Self {
        use binc::error::Error;
        let kind = match e {
            Error::Io(e) => return e.into(),
            Error::NotBinc | Error::UnsupportedVersion(_) | Error::Damaged(_) => Kind::Damaged,
            Error::Invalid(
                InvalidOperation::NodeNotFound(_)
                | InvalidOperation::CommentNotFound(_)
                | InvalidOperation::SourceNotFound(_),
            ) => Kind::NotFound,
            Error::Invalid(_) | Error::ReadOnly => Kind::Refused,
            Error::TooLarge | Error::CantCompact(_) => Kind::Failed,
        };
        Failure::new(kind, e)
    }
}

impl From<binc_repo::Error> for Failure {
    fn from(e: binc_repo::Error) -> Self {
        use binc_repo::Error;
        let kind = match e {
            Error::Document(e) => return e.into(),
            Error::Io(e) => return e.into(),
            Error::Address(_) => Kind::Usage,
            Error::NotFound(_) | Error::Moved(_) => Kind::NotFound,
            Error::NoConnection(_) | Error::NotReceived => Kind::NoConnection,
            Error::LoginNeeded(_) => {
                let text = format!("{e}. Use this command first: binc login <address>");
                return Failure::new(Kind::LoginNeeded, text);
            }
            Error::Server(_) | Error::NoRight(_) | Error::OnlyServer => Kind::Refused,
            Error::InUse | Error::ChangedOnDisk => Kind::InUse,
            Error::Unclear => Kind::Unclear,
            Error::NeedsPath => Kind::Failed,
            Error::SourceElsewhere { .. } => Kind::NeedsYes,
            Error::OtherDocument => Kind::NotFound,
            Error::NoId => {
                let text = format!(
                    "{e}. A new id, with the type uuid, in the attribute binc.id of its root is enough"
                );
                return Failure::new(Kind::Refused, text);
            }
        };
        Failure::new(kind, e)
    }
}

impl From<binc_login::Error> for Failure {
    fn from(e: binc_login::Error) -> Self {
        Failure::new(Kind::Failed, e)
    }
}

fn with_version(value: Value) -> Value {
    let mut object = Map::new();
    object.insert("version".to_string(), JSON_VERSION.into());
    if let Value::Object(fields) = value {
        object.extend(fields);
    }
    object.into()
}

#[derive(Debug, Clone, Copy)]
pub enum Color {
    Red = 31,
    Green = 32,
    Yellow = 33,
    Cyan = 36,
}

/// Where the results go
pub struct Output {
    pub is_json: bool,
    is_terminal: bool,
    has_color: bool,
    writer: RefCell<BufWriter<StdoutLock<'static>>>,
}

fn written(result: io::Result<()>) -> Result<()> {
    result.map_err(|e| Failure {
        is_closed: e.kind() == io::ErrorKind::BrokenPipe,
        ..e.into()
    })
}

impl Output {
    pub fn new(is_json: bool) -> Output {
        let is_terminal = io::stdout().is_terminal();
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let writer = BufWriter::new(io::stdout().lock());
        Output {
            is_json,
            is_terminal,
            has_color: is_terminal && !no_color,
            writer: RefCell::new(writer),
        }
    }

    pub fn is_terminal(&self) -> bool {
        self.is_terminal
    }

    /// One line, of which every part has been made safe
    pub fn line(&self, text: impl Display) -> Result<()> {
        written(writeln!(self.writer.borrow_mut(), "{text}"))
    }

    /// An object with the version in it
    pub fn json(&self, value: Value) -> Result<()> {
        self.line(safe_json(&with_version(value).to_string()))
    }

    pub fn bytes(&self, bytes: &[u8]) -> Result<()> {
        written(self.writer.borrow_mut().write_all(bytes))
    }

    pub fn flush(&self) -> Result<()> {
        written(self.writer.borrow_mut().flush())
    }

    /// Text of a document, made safe, and in a colour if the terminal has some
    pub fn color(&self, color: Color, text: &str) -> String {
        self.style(color as u8, text)
    }

    pub fn dim(&self, text: &str) -> String {
        self.style(2, text)
    }

    pub fn bold(&self, text: &str) -> String {
        self.style(1, text)
    }

    fn style(&self, code: u8, text: &str) -> String {
        let text = safe(text);
        match self.has_color && !text.is_empty() {
            true => format!("\x1b[{code}m{text}\x1b[0m"),
            false => text.into_owned(),
        }
    }

    /// Something for people, which isn't a result
    pub fn note(&self, text: &str) {
        let _ = self.flush();
        let _ = writeln!(io::stderr(), "{}", safe_lines(text));
    }

    pub fn can_ask(&self) -> bool {
        io::stdin().is_terminal() && io::stderr().is_terminal()
    }

    /// Ask for a yes, if there is somebody to ask
    pub fn ask(&self, question: &str) -> Result<()> {
        if !self.can_ask() {
            let text = "this needs a yes, and there is nobody to ask. Use --yes";
            return Err(Failure::new(Kind::NeedsYes, text));
        }
        self.flush()?;
        eprint!("{question} (y/n) ");
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        match answer.trim().to_lowercase().as_str() {
            "y" | "yes" => Ok(()),
            _ => Err("nothing was done".into()),
        }
    }
}
