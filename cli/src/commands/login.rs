//! Logging in to servers

use super::Context;
use crate::output::{Failure, Result};
use crate::text::safe;
use binc_repo::{DocumentUrl, Repo};
use serde_json::json;
use std::fmt::Display;
use std::sync::atomic::AtomicBool;

impl Context {
    /// What somebody has to read to log in. A script only gets the result.
    fn say(&self, text: impl Display) -> Result<()> {
        if self.out.is_json {
            self.out.note(&text.to_string());
            return Ok(());
        }
        self.out.line(text)?;
        self.out.flush()
    }

    pub fn log_in(&self, address: &str, device: bool, yes: bool) -> Result<()> {
        // Without the login from before, which may be the wrong one
        let mut url = DocumentUrl::parse(address).map_err(Failure::usage)?;
        url.path = String::new();
        let info = match Repo::new().list(&url.to_string()) {
            Err(binc_repo::Error::LoginNeeded(info)) => info,
            Ok(_) => return Err("nobody has to log in to use this server".into()),
            Err(e) => return Err(e.into()),
        };
        self.say(format!(
            "The server {}:{} wants you to log in at {}",
            url.host,
            url.port,
            safe(&info.issuer)
        ))?;
        if !yes {
            self.out.ask("Is this the right place?")?;
        }

        // Ctrl+C ends the program
        let never = AtomicBool::new(false);
        let name = if device || std::env::var_os("SSH_CONNECTION").is_some() {
            let login = self.logins.start_device(address, &info)?;
            self.say(format!(
                "Open this page in any browser: {}",
                safe(login.page())
            ))?;
            self.say(format!("Enter this code there: {}", safe(login.code())))?;
            if let Some(page) = login.page_with_code() {
                self.say(format!("This page has the code already: {}", safe(page)))?;
            }
            login.finish(&never)?
        } else {
            let login = self.logins.start_browser(address, &info)?;
            self.say(match login.open() {
                Ok(()) => "Log in on the page in the browser. If there is none, open this one:",
                Err(_) => "Open this page in a browser on this computer:",
            })?;
            self.say(safe(login.url()))?;
            login.finish(&never)?
        };
        match self.out.is_json {
            true => self
                .out
                .json(json!({"address": url.to_string(), "person": name}))?,
            false => self.out.line(format!("Logged in as {}", safe(&name)))?,
        }
        if std::env::var("BINC_TOKEN").is_ok_and(|t| !t.is_empty()) {
            self.out
                .note("Warning: BINC_TOKEN is set, and is used instead of the login");
        }
        Ok(())
    }

    pub fn log_out(&self, address: &str) -> Result<()> {
        self.logins.log_out(address)?;
        match self.out.is_json {
            true => Ok(()),
            false => self.out.line("Logged out"),
        }
    }
}
