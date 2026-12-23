//! What all windows share: open documents, logins, and what was used last

use crate::places::Recent;
use binc_login::Logins;
use binc_repo::Repo;
use gpui::Global;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub struct Services {
    pub repo: Repo,
    pub logins: Logins,
    pub recent: Recent,
    /// The name of whoever sits here, for comments and for the others who have a document open. A login has its own.
    pub user: String,
    /// Whether the page for logging in opens by itself. Tests must not open the browser of the user.
    pub opens_browser: bool,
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

/// In milliseconds since 1970
pub fn now() -> u64 {
    let time = std::time::SystemTime::UNIX_EPOCH.elapsed();
    time.unwrap_or_default().as_millis() as u64
}
