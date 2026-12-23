//! Logging in to servers with OpenID Connect, at whatever provider the server names.
//!
//! [`Logins`] gives a [`binc_repo::Repo`] its tokens, and gets new ones when they expire. When a document has the
//! status `LoginNeeded`, the application asks the user, starts a login, and then calls `Repo::tokens_changed`.
//!
//! **Ask before logging in,** and show both the server and the provider: a server can name any provider. Whoever logs
//! in there gives that server a token.

#[cfg(not(target_arch = "wasm32"))]
mod native;
// Web pages have no use for device codes
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod oidc;
#[cfg(not(target_arch = "wasm32"))]
mod store;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub use native::{BrowserLogin, DeviceLogin};
#[cfg(target_arch = "wasm32")]
pub use web::finish_in_popup;

use binc_repo::{DocumentUrl, LoginInfo, Token, TokenFuture, Tokens};
use oidc::{Granted, Provider};
use std::collections::HashMap;
use std::fmt::{Display, Formatter};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use web_time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The address of the server is wrong, or others could read the token on the way there
    Server(String),
    /// The provider can't be reached, or answers something that makes no sense
    Provider(String),
    /// The provider didn't let the user in, or not any more
    Refused(String),
    /// The user has not finished the login
    Cancelled,
    /// The login can't be stored, or the browser can't be opened
    Local(String),
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Server(text) | Error::Local(text) => write!(f, "{text}"),
            Error::Provider(text) => write!(f, "the login page can't be used: {text}"),
            Error::Refused(text) => write!(f, "the login was refused: {text}"),
            Error::Cancelled => write!(f, "the login was cancelled"),
        }
    }
}

impl std::error::Error for Error {}

/// Tokens that expire this soon are replaced
const MARGIN: Duration = Duration::from_secs(20);

/// The password store usually answers at once
#[cfg(not(target_arch = "wasm32"))]
const STORE_PATIENCE: Duration = Duration::from_secs(2);
#[cfg(not(target_arch = "wasm32"))]
const STORE_WAITS: &str = "waiting for the password store of this computer, which may be asking for permission in another window";

/// A login that is in use
#[derive(Clone)]
struct Login {
    info: LoginInfo,
    access_token: String,
    expires: SystemTime,
    refresh_token: Option<String>,
    person: String,
    name: String,
}

impl Login {
    fn new(info: LoginInfo, granted: Granted) -> Login {
        let lifetime = Duration::from_secs(granted.lifetime);
        Login {
            info,
            access_token: granted.access_token,
            expires: SystemTime::now() + lifetime.saturating_sub(MARGIN.min(lifetime / 4)),
            refresh_token: granted.refresh_token,
            person: granted.person,
            name: granted.name,
        }
    }

    fn token(&self) -> Token {
        Token {
            text: self.access_token.clone(),
            person: self.person.clone(),
        }
    }
}

struct Inner {
    /// By server
    current: Mutex<HashMap<String, Login>>,
    /// Only one at a time may get new tokens, since each refresh token can be used only once
    refreshing: tokio::sync::Mutex<()>,
    #[cfg(not(target_arch = "wasm32"))]
    store: store::Store,
}

/// The logins of the user, by server. Copies are for the same logins.
#[derive(Clone)]
pub struct Logins(Arc<Inner>);

/// The name of a server in the store. Also checks that a token can be sent there.
fn server_key(server: &DocumentUrl) -> Result<String, Error> {
    match server.is_private() {
        true => Ok(server.server().to_string()),
        false => Err(Error::Server(
            "logging in needs an encrypted connection, so use an address that starts with bincs://"
                .to_string(),
        )),
    }
}

fn parse_server(server: &str) -> Result<DocumentUrl, Error> {
    DocumentUrl::parse(server).map_err(|e| Error::Server(e.to_string()))
}

impl Logins {
    /// The name of the person who is logged in to a server, as far as this program knows by now
    pub fn name(&self, server: &str) -> Option<String> {
        let key = parse_server(server).ok()?.server().to_string();
        self.current().get(&key).map(|login| login.name.clone())
    }

    /// The addresses of the servers where somebody has logged in on this computer, also with other programs
    #[cfg(not(target_arch = "wasm32"))]
    pub fn servers(&self) -> Vec<String> {
        self.0.store.servers()
    }

    /// Forget the login for a server. Call `Repo::tokens_changed` afterwards. The provider still remembers the user in
    /// the browser.
    pub fn log_out(&self, server: &str) -> Result<(), Error> {
        let key = parse_server(server)?.server().to_string();
        self.current().remove(&key);
        #[cfg(not(target_arch = "wasm32"))]
        self.0.store.delete(&key)?;
        Ok(())
    }

    fn current(&self) -> MutexGuard<'_, HashMap<String, Login>> {
        let current = &self.0.current;
        current.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Start to use a login that the user has just made, and return the name
    fn add(&self, server: &str, info: LoginInfo, granted: Granted) -> Result<String, Error> {
        let login = Login::new(info, granted);
        let name = login.name.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let result = self.0.store.save(server, &login);
        #[cfg(target_arch = "wasm32")]
        let result = Ok(());
        // It can be used until the token expires, even if it can't be stored
        self.current().insert(server.to_string(), login);
        result.map(|()| name)
    }

    async fn get(&self, server: String, refused: Option<String>) -> Result<Option<Token>, String> {
        let _guard = self.0.refreshing.lock().await;
        let login = self.current().get(&server).cloned();
        if let Some(login) = &login
            && login.expires > SystemTime::now()
            && refused.as_ref() != Some(&login.access_token)
        {
            return Ok(Some(login.token()));
        }
        // Another program may have used the refresh token that this one knows
        #[cfg(not(target_arch = "wasm32"))]
        let _lock = self.0.store.lock(&server);
        #[cfg(not(target_arch = "wasm32"))]
        let login = self.0.store.load(&server).map_err(|e| e.to_string())?;

        let Some((login, refresh_token)) = login.and_then(|mut l| {
            let token = l.refresh_token.take()?;
            Some((l, token))
        }) else {
            self.current().remove(&server);
            return Ok(None);
        };
        let provider = Provider::new(&login.info).await;
        let provider = provider.map_err(|e| e.to_string())?;
        match provider.refresh(&refresh_token, &login).await {
            Ok(granted) => {
                if let Err(e) = self.add(&server, login.info, granted) {
                    log::warn!("the login for {server} can't be stored: {e}");
                }
                Ok(self.current().get(&server).map(Login::token))
            }
            Err(Error::Refused(reason)) => {
                log::info!("the login for {server} has ended: {reason}");
                self.current().remove(&server);
                #[cfg(not(target_arch = "wasm32"))]
                self.0.store.delete(&server).map_err(|e| e.to_string())?;
                Ok(None)
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

impl Tokens for Logins {
    /// The work goes on when the future is dropped. Otherwise a new refresh token could get lost, after the old one was
    /// used.
    fn token(&self, server: &DocumentUrl, refused: Option<String>) -> TokenFuture {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        // Others could read a token there, so none is ever sent
        if let Ok(key) = server_key(server) {
            let logins = self.clone();
            let work = async move {
                let _ = sender.send(logins.get(key, refused).await);
            };
            #[cfg(not(target_arch = "wasm32"))]
            native::run_in_background(work);
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(work);
        } else {
            let _ = sender.send(Ok(None));
        }
        let answer = async {
            let stopped = |_| Err("the login failed because of a bug".to_string());
            receiver.await.unwrap_or_else(stopped)
        };
        #[cfg(target_arch = "wasm32")]
        return Box::pin(answer);
        // macOS asks for permission in a window that is easy to miss, also again when a program has changed. The next
        // attempt gets the token if the user has allowed it by then.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let logins = self.clone();
            Box::pin(async move {
                tokio::pin!(answer);
                loop {
                    tokio::select! {
                        answer = &mut answer => return answer,
                        () = tokio::time::sleep(STORE_PATIENCE) => {
                            if logins.0.store.is_waiting.load(Ordering::Relaxed) {
                                return Err(STORE_WAITS.to_string());
                            }
                        }
                    }
                }
            })
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// As when macOS asks the user for permission
    #[test]
    fn password_store_that_waits() {
        let folder = std::env::temp_dir().join(format!("binc-login-waits-{}", std::process::id()));
        let logins = Logins::in_folder(&folder);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let server = DocumentUrl::parse("bincs://example.com").unwrap();
        let ask =
            || runtime.block_on(async { logins.token(&server, None).await.map(|t| t.is_some()) });
        let guard = runtime.block_on(logins.0.refreshing.lock());
        logins.0.store.is_waiting.store(true, Ordering::Relaxed);
        assert_eq!(ask(), Err(STORE_WAITS.to_string()));
        logins.0.store.is_waiting.store(false, Ordering::Relaxed);
        drop(guard);
        assert_eq!(ask(), Ok(false));
        let _ = std::fs::remove_dir_all(folder);
    }
}
