//! Logging in without leaving the program: with the browser on this computer, or with a code for another device

use super::Event;
use super::place::{Place, Sources};
use super::style::{accent, dim, panel, short, spinner};
use binc_repo::{DocumentUrl, LoginInfo};
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph, Wrap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Instant;

/// How far a login is
pub enum Progress {
    /// The question whether this is the right provider
    Ask,
    Starting,
    /// The page, and whether the browser could be opened
    Browser(String, bool),
    /// The page, and the code to enter there
    Code(String, String),
    Failed(String),
    Done(String),
}

/// Tells to give up. It also says which login an event belongs to.
pub type Cancel = Arc<AtomicBool>;

pub struct LoginDialog {
    pub server: DocumentUrl,
    info: LoginInfo,
    progress: Progress,
    cancel: Cancel,
    /// Without a browser on this computer, a code is the better way
    prefers_code: bool,
    started: Instant,
    /// What could not be opened without the login
    pub wanted: Option<Place>,
}

impl Drop for LoginDialog {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl LoginDialog {
    pub fn new(
        server: DocumentUrl,
        info: LoginInfo,
        wanted: Option<Place>,
        prefers_code: bool,
    ) -> LoginDialog {
        LoginDialog {
            server,
            info,
            progress: Progress::Ask,
            cancel: Cancel::default(),
            prefers_code,
            started: Instant::now(),
            wanted,
        }
    }

    pub fn is(&self, cancel: &Cancel) -> bool {
        Arc::ptr_eq(&self.cancel, cancel)
    }

    pub fn set_progress(&mut self, progress: Progress) {
        self.progress = progress;
    }

    #[cfg(test)]
    pub fn page(&self) -> Option<&str> {
        match &self.progress {
            Progress::Browser(page, _) | Progress::Code(page, _) => Some(page),
            _ => None,
        }
    }

    /// Whether something is going on, so that it has to be drawn again
    pub fn is_busy(&self) -> bool {
        use Progress::{Browser, Code, Starting};
        matches!(self.progress, Starting | Browser(..) | Code(..))
    }

    /// Start to log in, or start again in the other way
    pub fn start(&mut self, with_code: Option<bool>, sources: &Sources, sender: &Sender<Event>) {
        let with_code = with_code.unwrap_or(self.prefers_code);
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Cancel::default();
        self.progress = Progress::Starting;
        self.started = Instant::now();
        let (logins, info) = (sources.logins.clone(), self.info.clone());
        let (server, cancel, sender) =
            (self.server.to_string(), self.cancel.clone(), sender.clone());
        thread::spawn(move || {
            let tell = |progress| _ = sender.send(Event::Login(cancel.clone(), progress));
            let result = if with_code {
                logins.start_device(&server, &info).and_then(|login| {
                    let page = login.page_with_code().unwrap_or(login.page());
                    tell(Progress::Code(page.to_string(), login.code().to_string()));
                    login.finish(&cancel)
                })
            } else {
                logins.start_browser(&server, &info).and_then(|login| {
                    let is_open = login.open().is_ok();
                    tell(Progress::Browser(login.url().to_string(), is_open));
                    login.finish(&cancel)
                })
            };
            tell(match result {
                Ok(name) => Progress::Done(name),
                Err(e) => Progress::Failed(e.to_string()),
            });
        });
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect) {
        let bold = |text: &str| Span::styled(short(text, 1000), Modifier::BOLD);
        let keys = |keys: &[(&str, &str)]| -> Line {
            let spans = keys.iter().flat_map(|(key, text)| {
                [
                    Span::styled(format!("{key} "), accent()),
                    Span::styled(format!("{text}   "), dim()),
                ]
            });
            spans.collect::<Vec<_>>().into()
        };
        let waiting = || {
            let spinner = spinner(self.started.elapsed());
            Line::styled(format!("{spinner} Waiting for you to log in"), accent())
        };
        let other_way = [("b", "browser"), ("c", "code"), ("Esc", "cancel")];
        let host = Place::Server(self.server.clone()).name();
        let mut lines: Vec<Line> = vec![];
        match &self.progress {
            Progress::Ask => {
                lines.push(vec![bold(&host), " wants you to log in at".into()].into());
                lines.push(bold(&self.info.issuer).into());
                lines.push(Line::default());
                lines.push("Is this the right place? Only go on if you know it.".into());
                lines.push(Line::default());
                lines.push(keys(&match self.prefers_code {
                    true => [("↵", "yes, with a code"), ("b", "browser"), ("Esc", "no")],
                    false => [("↵", "yes, in the browser"), ("c", "code"), ("Esc", "no")],
                }));
            }
            Progress::Starting => {
                lines.push(Line::styled(spinner(self.started.elapsed()), accent()));
                lines.push(Line::default());
                lines.push(keys(&[("Esc", "cancel")]));
            }
            Progress::Browser(page, is_open) => {
                lines.push(match is_open {
                    true => {
                        "Log in on the page in the browser. If there is none, open this one:".into()
                    }
                    false => "Open this page in a browser on this computer:".into(),
                });
                lines.push(Line::styled(short(page, 2000), dim()));
                lines.push(Line::default());
                lines.push(waiting());
                lines.push(Line::default());
                lines.push(keys(&other_way[1..]));
            }
            Progress::Code(page, code) => {
                lines.push("Open this page in any browser, also on another device:".into());
                lines.push(bold(page).into());
                lines.push(Line::default());
                lines.push(vec!["The code is ".into(), bold(code)].into());
                lines.push(Line::default());
                lines.push(waiting());
                lines.push(Line::default());
                lines.push(keys(&[other_way[0], other_way[2]]));
            }
            Progress::Failed(reason) => {
                lines.push(Line::styled(short(reason, 1000), Color::Red));
                lines.push(Line::default());
                lines.push(keys(&other_way));
            }
            Progress::Done(name) => lines.push(vec!["Logged in as ".into(), bold(name)].into()),
        }
        let width = area.width.min(66);
        // Long addresses need several rows
        let inner = usize::from(width.saturating_sub(4)).max(1);
        let height: usize = lines.iter().map(|l| l.width().div_ceil(inner).max(1)).sum();
        // Words are not broken, so it can be a bit more
        let height = Constraint::Length((height + 3).min(area.height.into()) as u16);
        let area = area.centered(Constraint::Length(width), height);
        let block = panel("Login");
        frame.render_widget(Clear, area);
        frame.render_widget(&block, area);
        let text = Paragraph::new(lines).wrap(Wrap { trim: false });
        frame.render_widget(text, block.inner(area).inner(Margin::new(1, 0)));
    }
}
