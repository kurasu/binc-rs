//! The dialog for logging in to a server

use crate::app::Application;
use crate::files::Reporter;
use binc_login::{Error, Logins};
use binc_repo::{DocumentUrl, LoginInfo};
use eframe::egui::{self, Id, Modal};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct LoginState {
    pub logins: Logins,
    dialog: Option<Dialog>,
    /// Shows the login page. Tests do that without a browser.
    #[cfg(not(target_arch = "wasm32"))]
    open: fn(&binc_login::BrowserLogin) -> Result<(), Error>,
}

struct Dialog {
    /// The address of a document on the server
    url: String,
    info: LoginInfo,
    /// Whether the user wanted to upload the document, which goes on after the login
    upload: bool,
    is_waiting: bool,
    /// The login page, when it is known
    page: Option<String>,
    is_cancelled: Arc<AtomicBool>,
}

impl LoginState {
    pub fn new() -> LoginState {
        // Tests must not use the logins of whoever runs them
        #[cfg(all(test, not(target_arch = "wasm32")))]
        let logins = Logins::in_folder(std::env::temp_dir().join(format!(
            "binc-gui-logins-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        #[cfg(not(all(test, not(target_arch = "wasm32"))))]
        let logins = Logins::new();
        LoginState {
            logins,
            dialog: None,
            #[cfg(not(target_arch = "wasm32"))]
            open: binc_login::BrowserLogin::open,
        }
    }

    /// Ask the user, since the server can name any login page
    pub fn ask(&mut self, url: String, info: LoginInfo, upload: bool) {
        self.dialog = Some(Dialog {
            url,
            info,
            upload,
            is_waiting: false,
            page: None,
            is_cancelled: Default::default(),
        });
    }

    fn close(&mut self) {
        if let Some(dialog) = self.dialog.take() {
            dialog.is_cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Start a login. The result arrives as a task.
    fn start(&mut self, reporter: Reporter) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.is_waiting = true;
        let (url, info) = (dialog.url.clone(), dialog.info.clone());
        let (logins, id) = (self.logins.clone(), dialog.is_cancelled.clone());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let open = self.open;
            std::thread::spawn(move || {
                let log_in = || {
                    let login = logins.start_browser(&url, &info)?;
                    // If there is no browser, the user can still copy the address
                    let _ = open(&login);
                    let (page, dialog_id) = (login.url().to_string(), id.clone());
                    reporter.send(Box::new(move |app| {
                        if let Some(dialog) = app.login.dialog(&dialog_id) {
                            dialog.page = Some(page);
                        }
                        Ok(())
                    }));
                    login.finish(&id)
                };
                let result = log_in();
                let ctx = reporter.ctx.clone();
                reporter.send(Box::new(move |app| {
                    app.finish_login(&ctx, &id, &url, result);
                    Ok(())
                }));
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            // This opens the window at once, because the browser only allows it after a click
            let login = logins.log_in(&url, &info);
            wasm_bindgen_futures::spawn_local(async move {
                let result = login.await;
                let ctx = reporter.ctx.clone();
                reporter.send(Box::new(move |app| {
                    app.finish_login(&ctx, &id, &url, result);
                    Ok(())
                }));
            });
        }
    }

    /// The dialog that something belongs to, if it is still open
    fn dialog(&mut self, id: &Arc<AtomicBool>) -> Option<&mut Dialog> {
        let dialog = self.dialog.as_mut();
        dialog.filter(|d| Arc::ptr_eq(&d.is_cancelled, id))
    }
}

impl Application {
    fn finish_login(
        &mut self,
        ctx: &egui::Context,
        id: &Arc<AtomicBool>,
        url: &str,
        result: Result<String, Error>,
    ) {
        let upload = self.login.dialog(id).is_some_and(|d| d.upload);
        if self.login.dialog(id).is_some() {
            self.login.close();
        }
        if let Err(e) = &result
            && *e != Error::Cancelled
        {
            self.ui.messages.push(format!("Logging in: {e}"));
        }
        // It can be used even if it could not be stored
        if self.login.logins.name(url).is_none() {
            return;
        }
        // It would be used instead of the login
        self.ui.token.clear();
        self.repo.set_token("");
        let result = self.repo.tokens_changed(url);
        self.report(result, "Logging in");
        if upload {
            self.connect_or_report(ctx, true);
        }
    }

    pub(crate) fn log_out(&mut self, url: &str) {
        if let Err(e) = self.login.logins.log_out(url) {
            self.ui.messages.push(format!("Logging out: {e}"));
        }
        let result = self.repo.tokens_changed(url);
        self.report(result, "Logging out");
    }
}

pub(crate) fn login_dialog(app: &mut Application, ctx: &egui::Context) {
    let Some(dialog) = &app.login.dialog else {
        return;
    };
    let host = DocumentUrl::parse(&dialog.url).map_or(dialog.url.clone(), |u| u.host);
    let (mut start, mut cancel) = (false, false);
    let modal = Modal::new(Id::new("Log in")).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.heading("Log in");
        ui.label("The server");
        ui.strong(host);
        ui.label("wants you to log in at");
        ui.strong(&dialog.info.issuer);
        ui.add_space(8.0);
        if !dialog.is_waiting {
            ui.label("Only go on if you know both of them.");
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Log in on the page in your browser.");
            });
            if let Some(page) = &dialog.page
                && ui.button("Copy the address of the page").clicked()
            {
                ui.ctx().copy_text(page.clone());
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            start = !dialog.is_waiting && ui.button("Log in").clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    // A click beside the dialog must not end a login in the browser
    let is_waiting = dialog.is_waiting;
    if cancel || (modal.should_close() && !is_waiting) {
        app.login.close();
    } else if start {
        let reporter = app.tasks.reporter(ctx);
        app.login.start(reporter);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use binc_repo::{Location, ServerStatus};
    use std::time::{Duration, Instant};

    #[test]
    fn upload_with_a_login() {
        let folder = std::env::temp_dir().join(format!("binc-gui-login-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let local = ([127, 0, 0, 1], 0).into();
        let provider = fake_provider::Provider::start(local).unwrap();
        let mut config = binc_server::Config::new(&folder, local);
        config.login = Some(binc_server::LoginConfig {
            issuer: provider.issuer.clone(),
            client_id: fake_provider::CLIENT_ID.to_string(),
            audience: fake_provider::AUDIENCE.to_string(),
            groups: vec!["binc".to_string()],
            users: vec![],
            groups_claim: "groups".to_string(),
            scopes: "openid profile".to_string(),
        });
        let server = binc_server::start(config).unwrap();

        let mut app = Application::new();
        app.login.open = |login| {
            let url = format!("{}&login=alice", login.url());
            std::thread::spawn(move || reqwest::blocking::get(url).unwrap());
            Ok(())
        };
        let ctx = egui::Context::default();
        let url = format!("binc://{}/a.binc", server.address);
        app.ui.address = url.clone();
        app.connect_or_report(&ctx, true);
        let dialog = app.login.dialog.as_ref().unwrap();
        assert!(dialog.upload && !dialog.is_waiting);
        assert_eq!(dialog.info.issuer, provider.issuer);
        assert!(app.ui.messages.is_empty());

        let draw = |app: &mut Application| {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    crate::app::create_toolbar(app, ui, |_| {});
                });
            });
        };
        draw(&mut app);
        let reporter = app.tasks.reporter(&egui::Context::default());
        app.login.start(reporter);
        let start = Instant::now();
        let status = |app: &Application| match app.doc().location() {
            Location::Server { status, .. } => Some(status),
            _ => None,
        };
        while status(&app) != Some(ServerStatus::Live) {
            draw(&mut app);
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.login.dialog.is_none());
        assert_eq!(app.login.logins.name(&url).as_deref(), Some("alice"));
        assert!(app.ui.messages.is_empty(), "{:?}", app.ui.messages);

        app.log_out(&url);
        while !matches!(status(&app), Some(ServerStatus::LoginNeeded(_))) {
            draw(&mut app);
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        // This only has the login of the test
        let logins = std::env::temp_dir().join(format!(
            "binc-gui-logins-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        drop((app, server));
        std::fs::remove_dir_all(folder).unwrap();
        std::fs::remove_dir_all(logins).unwrap();
    }
}
