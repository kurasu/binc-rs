//! Logging in from a web page, in a second window. That window comes back to the same page, which passes the answer on
//! and closes. The tokens are only kept in memory, because everything on the page could read them elsewhere.

use crate::oidc::{Provider, STATE_PREFIX};
use crate::{Error, Inner, Logins, parse_server, server_key};
use binc_repo::LoginInfo;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use url::Url;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::{BroadcastChannel, MessageEvent};

/// Pages of the same origin hear each other on this
const CHANNEL: &str = "binc-login";
/// How long a login page may stay open, in milliseconds
const PATIENCE: u32 = 600_000;

fn local(e: JsValue) -> Error {
    Error::Local(format!("the login window can't be used: {e:?}"))
}

/// Call this first when a web application starts. If this is the login window coming back, it passes the answer on, and
/// returns true. Then there is nothing else to do.
pub fn finish_in_popup() -> bool {
    let finish = || {
        let window = web_sys::window()?;
        let url = Url::parse(&window.location().href().ok()?).ok()?;
        let is_answer = |(name, value): (std::borrow::Cow<str>, std::borrow::Cow<str>)| {
            name == "state" && value.starts_with(STATE_PREFIX)
        };
        if !url.query_pairs().any(is_answer) {
            return None;
        }
        let channel = BroadcastChannel::new(CHANNEL).ok()?;
        channel
            .post_message(&JsValue::from_str(url.as_str()))
            .ok()?;
        let _ = window.close();
        // Some login pages keep the browser from closing it
        let body = window.document().and_then(|d| d.body());
        if let Some(body) = body {
            body.set_text_content(Some("You can close this window."));
        }
        Some(())
    };
    finish().is_some()
}

/// The address of this page, which the provider has to know
fn page() -> Result<String, Error> {
    let window = web_sys::window().ok_or(local(JsValue::NULL))?;
    let mut url = Url::parse(&window.location().href().map_err(local)?);
    if let Ok(url) = &mut url {
        url.set_query(None);
        url.set_fragment(None);
    }
    url.map(String::from)
        .map_err(|e| Error::Local(e.to_string()))
}

impl Logins {
    pub fn new() -> Logins {
        Logins(Arc::new(Inner {
            current: Default::default(),
            refreshing: Default::default(),
        }))
    }

    /// Log in in a second window. Call this right after a click, or the browser doesn't open it. Returns the name of the
    /// user. To cancel it, drop the future.
    pub fn log_in(
        &self,
        server: &str,
        info: &LoginInfo,
    ) -> impl Future<Output = Result<String, Error>> + use<> {
        // The address of the login page is not known yet, but later is too late to open a window
        let popup = web_sys::window().ok_or(JsValue::NULL).and_then(|window| {
            let size = "popup,width=520,height=720";
            window.open_with_url_and_target_and_features("about:blank", "_blank", size)
        });
        let (logins, server, info) = (self.clone(), server.to_string(), info.clone());
        async move {
            let blocked = "the browser didn't open the login window. Allow pop-ups for this page";
            let popup = popup.map_err(local)?;
            let popup = popup.ok_or(Error::Local(blocked.to_string()))?;
            let result = logins.finish_log_in(&popup, &server, info).await;
            if result.is_err() {
                let _ = popup.close();
            }
            result
        }
    }

    async fn finish_log_in(
        &self,
        popup: &web_sys::Window,
        server: &str,
        info: LoginInfo,
    ) -> Result<String, Error> {
        let server = server_key(&parse_server(server)?)?;
        let provider = Provider::new(&info).await?;
        let attempt = provider.authorize(&page()?)?;

        let channel = BroadcastChannel::new(CHANNEL).map_err(local)?;
        let (sender, answer) = tokio::sync::oneshot::channel();
        let sender = Rc::new(RefCell::new(Some(sender)));
        let state = attempt.state.clone();
        let receive = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let url = event.data().as_string().and_then(|t| Url::parse(&t).ok());
            // Another page may be logging in as well
            if let Some(url) = url
                && url.query_pairs().any(|(n, v)| n == "state" && v == state)
                && let Some(sender) = sender.borrow_mut().take()
            {
                let _ = sender.send(url);
            }
        });
        channel.set_onmessage(Some(receive.as_ref().unchecked_ref()));
        let result = popup.location().set_href(&attempt.url);
        let answer = async {
            result.map_err(local)?;
            // Whether the window was closed can't be told: some providers hide that
            let limit = gloo_timers::future::TimeoutFuture::new(PATIENCE);
            tokio::select! {
                answer = answer => answer.map_err(|_| Error::Cancelled),
                () = limit => Err(Error::Cancelled),
            }
        };
        let answer = answer.await;
        channel.close();
        let granted = provider.finish(&attempt, &answer?).await?;
        self.add(&server, info, granted)
    }
}

impl Default for Logins {
    fn default() -> Self {
        Logins::new()
    }
}
