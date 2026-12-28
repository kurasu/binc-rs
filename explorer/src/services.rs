//! What all windows share: open documents, logins, and what was used last

use crate::places::Recent;
use binc::time::Time;
use binc_login::Logins;
use binc_repo::Repo;
use gpui::{App, Global};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Services {
    pub repo: Repo,
    pub logins: Logins,
    pub recent: Recent,
    /// The name of whoever sits here, for comments and for the others who have a document open. A login has its own.
    pub user: String,
    /// Whether the page for logging in opens by itself, and those of bookmarks. Tests must not open the browser of the user.
    pub opens_browser: bool,
    /// What would have been opened last otherwise
    pub not_opened: Arc<Mutex<Option<String>>>,
}

impl Global for Services {}

impl Services {
    /// Tests give a folder of their own
    pub fn new(folder: Option<PathBuf>, logins: Logins, recent: Recent, user: String) -> Services {
        let mut repo = Repo::new().with_tokens(Arc::new(logins.clone()));
        if let Some(folder) = folder {
            repo = repo.with_storage(folder);
        }
        Services {
            repo,
            logins,
            recent,
            user,
            opens_browser: false,
            not_opened: Arc::default(),
        }
    }

    /// Open an address in the browser, or in whatever is for it
    pub fn open_url(&self, url: &str, cx: &App) {
        if self.opens_browser {
            cx.open_url(url);
        } else {
            *self.not_opened.lock().unwrap() = Some(url.to_string());
        }
    }

    /// The same folders as the command line has
    pub fn of_user() -> Services {
        let folder = dirs::data_local_dir().map(|f| f.join("binc").join("documents"));
        let name = whoami::username();
        let mut services = Services::new(folder, Logins::new(), Recent::of_user(), name);
        services.opens_browser = true;
        if let Ok(token) = std::env::var("BINC_TOKEN") {
            services.repo.set_token(&token);
        }
        services
    }

    /// The name on a server, or here without one
    pub fn name_on(&self, server: Option<&str>) -> String {
        let name = server.and_then(|server| self.logins.name(server));
        name.unwrap_or_else(|| self.user.clone())
    }
}

/// The time zone of this computer, such as `Europe/Berlin`. Empty if nobody knows.
pub fn time_zone() -> String {
    let zone = jiff::tz::TimeZone::system();
    zone.iana_name().unwrap_or_default().to_string()
}

pub fn today() -> Option<Time> {
    let today = jiff::ZonedDateTime::now().date();
    let (month, day) = (today.month() as u32, today.day() as u32);
    Time::day(today.year().into(), month, day)
}

/// In milliseconds since 1970
pub fn now() -> u64 {
    let time = std::time::SystemTime::UNIX_EPOCH.elapsed();
    time.unwrap_or_default().as_millis() as u64
}
