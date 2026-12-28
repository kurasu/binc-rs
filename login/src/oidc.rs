//! What the provider and an application tell each other: OpenID Connect, with PKCE and device codes of OAuth 2

use crate::{Error, Login};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use binc_repo::LoginInfo;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// If the provider doesn't say how long a token is valid
const DEFAULT_LIFETIME: u64 = 300;

/// How the state of all logins starts, so that a web page recognises an answer
pub(crate) const STATE_PREFIX: &str = "binc-login-";

/// What the provider gives after a login
#[derive(Debug)]
pub(crate) struct Granted {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// In seconds
    pub lifetime: u64,
    pub person: String,
    pub name: String,
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    device_authorization_endpoint: Option<String>,
    userinfo_endpoint: Option<String>,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    id_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// Those of an ID token
#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Audience,
    nonce: Option<String>,
    #[serde(flatten)]
    names: Names,
}

#[derive(Deserialize)]
struct Names {
    name: Option<String>,
    preferred_username: Option<String>,
}

impl Names {
    fn best(self) -> Option<String> {
        let names = [self.name, self.preferred_username].into_iter();
        names.flatten().find(|n| !n.trim().is_empty())
    }
}

/// The answer of the UserInfo endpoint
#[derive(Deserialize)]
struct UserInfo {
    sub: String,
    #[serde(flatten)]
    names: Names,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
pub(crate) struct DeviceCode {
    device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: Option<String>,
    pub expires_in: u64,
    pub interval: Option<u64>,
}

pub(crate) enum DeviceAnswer {
    Granted(Granted),
    Pending,
    /// Ask less often
    SlowDown,
}

/// A login in a browser that has been started
pub(crate) struct Attempt {
    pub url: String,
    pub state: String,
    verifier: String,
    nonce: String,
    redirect_uri: String,
}

pub(crate) struct Provider {
    info: LoginInfo,
    http: reqwest::Client,
    discovery: Discovery,
}

fn check_url(url: &str) -> Result<Url, Error> {
    let parsed = Url::parse(url).ok();
    let is_safe = |u: &Url| {
        let is_local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        u.scheme() == "https" || (u.scheme() == "http" && is_local)
    };
    let error = || Error::Provider(format!("{url} is not an https address"));
    parsed.filter(is_safe).ok_or_else(error)
}

fn problem(e: impl ToString) -> Error {
    Error::Provider(e.to_string())
}

/// 256 bits, less the few that a UUID always has
fn random() -> String {
    [Uuid::new_v4(), Uuid::new_v4()]
        .map(|id| id.simple().to_string())
        .concat()
}

fn client() -> reqwest::Result<reqwest::Client> {
    #[cfg(not(target_arch = "wasm32"))]
    let builder = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20));
    #[cfg(target_arch = "wasm32")]
    let builder = reqwest::Client::builder();
    builder.build()
}

impl Provider {
    /// Find the addresses of the provider that a server has named
    pub async fn new(info: &LoginInfo) -> Result<Provider, Error> {
        check_url(&info.issuer)?;
        let http = client().map_err(problem)?;
        let base = info.issuer.trim_end_matches('/');
        let url = format!("{base}/.well-known/openid-configuration");
        let answer = http.get(url).send().await.map_err(problem)?;
        let answer = answer.error_for_status().map_err(problem)?;
        let discovery: Discovery = answer.json().await.map_err(problem)?;
        if discovery.issuer != info.issuer {
            return Err(problem("it has another name than the server says"));
        }
        check_url(&discovery.authorization_endpoint)?;
        check_url(&discovery.token_endpoint)?;
        Ok(Provider {
            info: info.clone(),
            http,
            discovery,
        })
    }

    /// Start a login that comes back to an address of this application
    pub fn authorize(&self, redirect_uri: &str) -> Result<Attempt, Error> {
        let mut url = check_url(&self.discovery.authorization_endpoint)?;
        let (verifier, nonce) = (random(), random());
        let state = format!("{STATE_PREFIX}{}", random());
        let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.info.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", &self.info.scopes)
            // Some providers only make tokens for a server if they are asked to
            .append_pair("audience", &self.info.audience)
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(Attempt {
            url: url.into(),
            state,
            verifier,
            nonce,
            redirect_uri: redirect_uri.to_string(),
        })
    }

    /// Finish a login with the address where the browser was sent
    pub async fn finish(&self, attempt: &Attempt, answer: &Url) -> Result<Granted, Error> {
        let field = |name: &str| {
            let mut pairs = answer.query_pairs();
            pairs.find(|(n, _)| n == name).map(|(_, v)| v.into_owned())
        };
        if field("state").as_ref() != Some(&attempt.state) {
            return Err(problem("the answer is not for this login"));
        }
        if field("iss").is_some_and(|issuer| issuer != self.info.issuer) {
            return Err(problem("the answer is from another provider"));
        }
        if let Some(error) = field("error") {
            return Err(Error::Refused(field("error_description").unwrap_or(error)));
        }
        let code = field("code").ok_or(problem("the answer has no code"))?;
        let form = [
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &attempt.redirect_uri),
            ("code_verifier", &attempt.verifier),
        ];
        let answer = self.ask_for_token(&form).await?;
        self.granted(answer, Some(&attempt.nonce), None).await
    }

    pub async fn refresh(&self, token: &str, old: &Login) -> Result<Granted, Error> {
        let form = [("grant_type", "refresh_token"), ("refresh_token", token)];
        let answer = self.ask_for_token(&form).await?;
        let mut granted = self.granted(answer, None, Some(old)).await?;
        // Not every provider replaces it
        granted.refresh_token.get_or_insert(token.to_string());
        Ok(granted)
    }

    /// Start a login on another device
    pub async fn device_code(&self) -> Result<DeviceCode, Error> {
        let url = self.discovery.device_authorization_endpoint.as_ref();
        let url = url.ok_or(problem("it doesn't support logging in on another device"))?;
        let form = [
            ("client_id", &self.info.client_id),
            ("scope", &self.info.scopes),
            ("audience", &self.info.audience),
        ];
        let answer = self.http.post(check_url(url)?).form(&form).send().await;
        let answer = answer.and_then(reqwest::Response::error_for_status);
        let code: DeviceCode = answer.map_err(problem)?.json().await.map_err(problem)?;
        check_url(&code.verification_uri)?;
        Ok(code)
    }

    pub async fn poll_device(&self, code: &DeviceCode) -> Result<DeviceAnswer, Error> {
        let form = [
            ("grant_type", DEVICE_GRANT),
            ("device_code", &code.device_code),
        ];
        let answer = self.ask(&form).await?;
        match answer.error.as_deref() {
            Some("authorization_pending") => Ok(DeviceAnswer::Pending),
            Some("slow_down") => Ok(DeviceAnswer::SlowDown),
            _ => {
                let granted = self.granted(check(answer)?, None, None).await?;
                Ok(DeviceAnswer::Granted(granted))
            }
        }
    }

    async fn ask(&self, form: &[(&str, &str)]) -> Result<TokenAnswer, Error> {
        let mut form = form.to_vec();
        form.push(("client_id", &self.info.client_id));
        let request = self.http.post(&self.discovery.token_endpoint).form(&form);
        let answer = request.send().await.map_err(problem)?;
        if answer.status().is_server_error() {
            return Err(problem(answer.status()));
        }
        answer.json().await.map_err(problem)
    }

    async fn ask_for_token(&self, form: &[(&str, &str)]) -> Result<TokenAnswer, Error> {
        check(self.ask(form).await?)
    }

    async fn granted(
        &self,
        answer: TokenAnswer,
        nonce: Option<&str>,
        old: Option<&Login>,
    ) -> Result<Granted, Error> {
        let access_token = answer.access_token.ok_or(problem("there is no token"))?;
        let (person, name) = match (answer.id_token, old) {
            (Some(token), _) => self.read_id_token(&token, nonce)?,
            // It is only needed the first time
            (None, Some(old)) => (old.person.clone(), None),
            (None, None) => return Err(problem("it doesn't say who has logged in")),
        };
        if old.is_some_and(|old| old.person != person) {
            return Err(Error::Refused("it is somebody else's now".to_string()));
        }
        // Without a name, the id was taken
        let known = old.map(|old| &old.name).filter(|name| **name != person);
        let name = match name.or(known.cloned()) {
            Some(name) => name,
            None => {
                let name = self.ask_for_name(&access_token, &person).await;
                name.unwrap_or(person.clone())
            }
        };
        Ok(Granted {
            access_token,
            refresh_token: answer.refresh_token,
            lifetime: answer.expires_in.unwrap_or(DEFAULT_LIFETIME),
            person,
            name,
        })
    }

    /// Some providers, such as Authelia, don't put the name in the ID token. Nothing depends on it, so it is no problem
    /// if this fails.
    async fn ask_for_name(&self, access_token: &str, person: &str) -> Option<String> {
        let url = check_url(self.discovery.userinfo_endpoint.as_ref()?).ok()?;
        let answer = self.http.get(url).bearer_auth(access_token).send().await;
        let answer = answer.ok()?.error_for_status().ok()?;
        let info: UserInfo = answer.json().await.ok()?;
        // Section 5.3.2 of OpenID Connect: anything else is about somebody else
        info.names.best().filter(|_| info.sub == person)
    }

    /// Who has logged in, and the name if the token has it.
    ///
    /// The token came from the provider directly and encrypted, so the signature is not needed, see section 3.1.3.7 of
    /// OpenID Connect. The server checks the one that matters.
    fn read_id_token(
        &self,
        token: &str,
        nonce: Option<&str>,
    ) -> Result<(String, Option<String>), Error> {
        let claims = token.split('.').nth(1).unwrap_or_default();
        let claims = BASE64_URL_SAFE_NO_PAD.decode(claims).map_err(problem)?;
        let claims: Claims = serde_json::from_slice(&claims).map_err(problem)?;
        let is_for_us = match &claims.aud {
            Audience::One(id) => *id == self.info.client_id,
            Audience::Many(ids) => ids.contains(&self.info.client_id),
        };
        if claims.iss != self.info.issuer || !is_for_us || claims.sub.is_empty() {
            return Err(problem("the ID token is not for this application"));
        }
        if nonce.is_some() && claims.nonce.as_deref() != nonce {
            return Err(problem("the ID token is not for this login"));
        }
        Ok((claims.sub, claims.names.best()))
    }
}

/// Turn an error in the answer into one here
fn check(answer: TokenAnswer) -> Result<TokenAnswer, Error> {
    let Some(error) = answer.error else {
        return Ok(answer);
    };
    let text = answer.error_description.unwrap_or(error.clone());
    match error.as_str() {
        "temporarily_unavailable" | "server_error" => Err(problem(text)),
        _ => Err(Error::Refused(text)),
    }
}
