//! Checks the tokens of people who have logged in at a provider for OpenID Connect

use binc_protocol::message::{ErrorCode, LoginInfo, RemoteError};
use binc_protocol::server::Person;
use icu_normalizer::ComposingNormalizer;
use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::{Jwk, KeyAlgorithm, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::io;
use std::time::{Duration, SystemTime};
use tokio::sync::Mutex;
use tokio::time::Instant;
use url::Url;

/// How the server lets people in who have an account at a provider
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginConfig {
    /// The address of the provider
    pub issuer: String,
    /// What the applications are called there
    pub client_id: String,
    /// What tokens for this server are for, so that those for other servers are not accepted
    pub audience: String,
    /// Members of these groups may come in
    #[serde(default)]
    pub groups: Vec<String>,
    /// And so may people with these ids, which are not their names
    #[serde(default)]
    pub users: Vec<String>,
    /// Where the provider puts the groups of a person
    #[serde(default = "default_groups_claim")]
    pub groups_claim: String,
    #[serde(default = "default_scopes")]
    pub scopes: String,
}

fn default_groups_claim() -> String {
    "groups".to_string()
}

fn default_scopes() -> String {
    "openid profile groups offline_access".to_string()
}

/// Only those with a public key. With a shared secret, everyone who can check a token can also make one.
const ALGORITHMS: [Algorithm; 9] = [
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::EdDSA,
];

/// For each request to the provider
const PATIENCE: Duration = Duration::from_secs(10);
/// The keys are not fetched more often, or anyone could make the server do that all the time
const KEY_INTERVAL: Duration = Duration::from_secs(60);
/// The difference between the clocks, in seconds
const LEEWAY: u64 = 60;

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    jwks_uri: String,
    userinfo_endpoint: Option<String>,
}

#[derive(Default)]
struct Provider {
    keys: Vec<Jwk>,
    userinfo: Option<String>,
    fetched: Option<Instant>,
}

pub(crate) struct Login {
    config: LoginConfig,
    http: reqwest::Client,
    provider: Mutex<Provider>,
}

fn refused(text: impl ToString) -> RemoteError {
    RemoteError::new(ErrorCode::Token, text)
}

fn try_later(e: impl std::fmt::Display) -> RemoteError {
    log::warn!("the login provider can't be used: {e}");
    let text = "the login can't be checked at the moment";
    RemoteError::new(ErrorCode::TryLater, text)
}

fn is_this_computer(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

impl Login {
    pub fn new(config: LoginConfig) -> io::Result<Login> {
        let invalid = |text: &str| Err(io::Error::new(io::ErrorKind::InvalidInput, text));
        let issuer = Url::parse(&config.issuer);
        if !issuer.is_ok_and(|u| u.scheme() == "https" || is_this_computer(&u)) {
            return invalid("the issuer of the login has to be an https address");
        }
        if config.groups.is_empty() && config.users.is_empty() {
            return invalid("the login needs groups or users that may come in");
        }
        // Applications also get ID tokens, which are for them and not for servers
        if config.audience.is_empty() || config.audience == config.client_id {
            return invalid("the login needs an audience that is not the client id");
        }
        let http = reqwest::Client::builder().timeout(PATIENCE).build();
        Ok(Login {
            config,
            http: http.map_err(io::Error::other)?,
            provider: Mutex::default(),
        })
    }

    /// What clients need to know
    pub fn info(&self) -> LoginInfo {
        LoginInfo {
            issuer: self.config.issuer.clone(),
            client_id: self.config.client_id.clone(),
            scopes: self.config.scopes.clone(),
            audience: self.config.audience.clone(),
        }
    }

    async fn get<T: DeserializeOwned>(&self, url: &str) -> Result<T, reqwest::Error> {
        let response = self.http.get(url).send().await?;
        response.error_for_status()?.json().await
    }

    async fn fetch(&self) -> Result<(Vec<Jwk>, Option<String>), String> {
        let text = |e: reqwest::Error| e.to_string();
        let base = self.config.issuer.trim_end_matches('/');
        let url = format!("{base}/.well-known/openid-configuration");
        let discovery: Discovery = self.get(&url).await.map_err(text)?;
        if discovery.issuer != self.config.issuer {
            let (actual, issuer) = (discovery.issuer, &self.config.issuer);
            return Err(format!("it calls itself {actual} and not {issuer}"));
        }
        let mut keys: Value = self.get(&discovery.jwks_uri).await.map_err(text)?;
        // Those of an unknown kind are no problem, as long as nobody uses them
        let keys = keys["keys"].as_array_mut().map(std::mem::take);
        let keys = keys.unwrap_or_default().into_iter();
        let keys = keys.filter_map(|key| serde_json::from_value::<Jwk>(key).ok());
        Ok((keys.collect(), discovery.userinfo_endpoint))
    }

    /// The keys that may have signed a token
    async fn keys(&self, id: Option<&str>) -> Result<Vec<Jwk>, RemoteError> {
        let find = |keys: &[Jwk]| -> Vec<Jwk> {
            let is_right = |key: &&Jwk| {
                key.common.public_key_use != Some(PublicKeyUse::Encryption)
                    && (id.is_none() || key.common.key_id.as_deref() == id)
            };
            keys.iter().filter(is_right).cloned().collect()
        };
        let mut provider = self.provider.lock().await;
        let found = find(&provider.keys);
        let is_recent = provider.fetched.is_some_and(|t| t.elapsed() < KEY_INTERVAL);
        if !found.is_empty() || is_recent {
            return Ok(found);
        }
        let (keys, userinfo) = self.fetch().await.map_err(try_later)?;
        *provider = Provider {
            keys,
            userinfo,
            fetched: Some(Instant::now()),
        };
        Ok(find(&provider.keys))
    }

    /// Find out who has a token, and until when it is valid
    pub async fn check(&self, token: &str) -> Result<(Person, SystemTime), RemoteError> {
        let header = jsonwebtoken::decode_header(token);
        let header = header.map_err(|_| refused("the token is not a signed token"))?;
        if !ALGORITHMS.contains(&header.alg) {
            return Err(refused("the token is signed in a way that is not safe"));
        }
        let mut validation = Validation::new(header.alg);
        validation.leeway = LEEWAY;
        validation.validate_nbf = true;
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_audience(&[&self.config.audience]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);

        let mut result = Err(refused("the token is signed with an unknown key"));
        for key in self.keys(header.kid.as_deref()).await? {
            let algorithm = |a: KeyAlgorithm| a.to_string() == format!("{:?}", header.alg);
            if !key.common.key_algorithm.is_none_or(algorithm) {
                continue;
            }
            let Ok(key) = DecodingKey::from_jwk(&key) else {
                continue;
            };
            result =
                jsonwebtoken::decode::<Map<String, Value>>(token, &key, &validation).map_err(|e| {
                    match e.kind() {
                        ErrorKind::ExpiredSignature => refused("the login has expired"),
                        _ => refused(format!("the token is not valid: {e}")),
                    }
                });
            if result.is_ok() {
                break;
            }
        }
        let mut claims = result?.claims;
        let id = claims.get("sub").and_then(Value::as_str);
        let id = id.filter(|id| !id.is_empty() && !id.contains(char::is_control));
        let id = id.map(str::to_string);
        let id = id.ok_or(refused("the token doesn't say whose it is"))?;
        let expiry = claims.get("exp").and_then(Value::as_f64).unwrap_or(0.0);
        // Far away is as good as never, and can't overflow
        let expiry = Duration::from_secs(expiry.clamp(0.0, 1e11) as u64);

        let is_user = self.config.users.contains(&id);
        // Also for those who may come in anyway, because folders can have rights for groups (SP27)
        let has_groups = claims.contains_key(&self.config.groups_claim);
        if !has_groups || name(&claims).is_none() {
            claims.extend(self.user_info(token, &id).await?);
        }
        // The same letters in two encodings would be two names
        let name = ComposingNormalizer::new_nfc().normalize(name(&claims).unwrap_or(&id));
        // Newer versions return a `Cow`
        let name = name.to_string();
        let groups = self.groups(&claims);
        if !is_user && !groups.iter().any(|g| self.config.groups.contains(g)) {
            log::warn!("refused {name:?}, who has the id {id:?} and is in none of the groups");
            let text = format!("{name} may not use this server");
            return Err(RemoteError::new(ErrorCode::NotAllowed, text));
        }
        let person = Person { id, name, groups };
        Ok((person, SystemTime::UNIX_EPOCH + expiry))
    }

    fn groups(&self, claims: &Map<String, Value>) -> Vec<String> {
        let text = |v: &Value| v.as_str().map(str::to_string);
        match claims.get(&self.config.groups_claim) {
            Some(Value::Array(groups)) => groups.iter().filter_map(text).collect(),
            Some(group) => text(group).into_iter().collect(),
            None => vec![],
        }
    }

    async fn user_info(&self, token: &str, id: &str) -> Result<Map<String, Value>, RemoteError> {
        let Some(url) = self.provider.lock().await.userinfo.clone() else {
            return Ok(Map::new());
        };
        let response = self.http.get(url).bearer_auth(token).send().await;
        let response = response.map_err(try_later)?;
        if response.status().is_client_error() {
            // Such as a login that was ended before the token expired
            return Err(refused("the provider doesn't accept the token any more"));
        }
        let response = response.error_for_status().map_err(try_later)?;
        let claims: Map<String, Value> = response.json().await.map_err(try_later)?;
        match claims.get("sub").and_then(Value::as_str) == Some(id) {
            true => Ok(claims),
            false => Err(refused("the provider knows the token as somebody else's")),
        }
    }
}

fn name(claims: &Map<String, Value>) -> Option<&str> {
    let names = ["name", "preferred_username"].iter();
    let mut names = names.filter_map(|n| claims.get(*n)?.as_str());
    names.find(|n| !n.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fake_provider::{AUDIENCE, CLIENT_ID, person_id};
    use serde_json::json;

    fn config(provider: &fake_provider::Provider) -> LoginConfig {
        LoginConfig {
            issuer: provider.issuer.clone(),
            client_id: CLIENT_ID.to_string(),
            audience: AUDIENCE.to_string(),
            groups: vec!["binc".to_string()],
            users: vec![],
            groups_claim: default_groups_claim(),
            scopes: default_scopes(),
        }
    }

    fn start() -> fake_provider::Provider {
        fake_provider::Provider::start(([127, 0, 0, 1], 0).into()).unwrap()
    }

    async fn code(login: &Login, token: &str) -> Option<ErrorCode> {
        login.check(token).await.err().map(|e| e.code)
    }

    #[tokio::test]
    async fn tokens() {
        let provider = start();
        let login = Login::new(config(&provider)).unwrap();
        for has_full_tokens in [true, false] {
            provider.change(|s| s.has_full_tokens = has_full_tokens);
            let (person, expiry) = login.check(&provider.token("alice")).await.unwrap();
            assert_eq!(person.name, "alice");
            assert_eq!(person.id, person_id("alice"));
            let left = expiry.duration_since(SystemTime::now()).unwrap();
            assert!(left > Duration::from_secs(3500) && left <= Duration::from_secs(3600));
            let mallory = code(&login, &provider.token("mallory")).await;
            assert_eq!(mallory, Some(ErrorCode::NotAllowed));
        }
        assert_eq!(provider.requests("/jwks"), 1);
        assert_eq!(provider.requests("/userinfo"), 2);

        // Everything that is wrong with a token
        let good = provider.claims("alice");
        assert_eq!(code(&login, &provider.sign(&good)).await, None);
        for (claim, value) in [
            ("aud", json!("https://other.example.com")),
            ("aud", json!([CLIENT_ID])),
            ("aud", Value::Null),
            ("iss", json!("https://evil.example.com")),
            ("iss", Value::Null),
            ("exp", json!(1_000_000_000)),
            ("exp", Value::Null),
            ("nbf", json!(100_000_000_000_u64)),
            ("sub", Value::Null),
            ("sub", json!("")),
            ("sub", json!("a\tb\nc")),
            ("sub", json!("unknown at UserInfo")),
        ] {
            let mut claims = good.clone();
            match value {
                Value::Null => _ = claims.as_object_mut().unwrap().remove(claim),
                _ => claims[claim] = value.clone(),
            }
            let result = code(&login, &provider.sign(&claims)).await;
            assert_eq!(result, Some(ErrorCode::Token), "{claim}: {value}");
        }
        let token = provider.token("alice");
        let (start, signature) = token.rsplit_once('.').unwrap();
        let (header, claims) = start.split_once('.').unwrap();
        let other = provider.token("bob");
        let other = other.split('.').nth(1).unwrap();
        // {"alg":"none"} and {"alg":"HS256"}
        for bad in [
            String::new(),
            "x".to_string(),
            format!("{header}.{other}.{signature}"),
            format!("{header}.{claims}."),
            format!("eyJhbGciOiJub25lIn0.{claims}."),
            format!("eyJhbGciOiJIUzI1NiJ9.{claims}.{signature}"),
        ] {
            assert_eq!(code(&login, &bad).await, Some(ErrorCode::Token), "{bad}");
        }
    }

    #[tokio::test]
    async fn users_and_keys() {
        let provider = start();
        let config = LoginConfig {
            groups: vec![],
            users: vec![person_id("mallory")],
            ..config(&provider)
        };
        let login = Login::new(config.clone()).unwrap();
        provider.change(|s| s.is_down = true);
        let token = provider.token("mallory");
        assert_eq!(code(&login, &token).await, Some(ErrorCode::TryLater));
        provider.change(|s| s.is_down = false);
        assert_eq!(code(&login, &token).await, None);
        let alice = provider.token("alice");
        assert_eq!(code(&login, &alice).await, Some(ErrorCode::NotAllowed));

        // The keys were just fetched, so a new one is only found later
        provider.change_key();
        let token = provider.token("mallory");
        assert_eq!(code(&login, &token).await, Some(ErrorCode::Token));
        assert_eq!(provider.requests("/jwks"), 1);
        login.provider.lock().await.fetched = None;
        assert_eq!(code(&login, &token).await, None);
        // And without the provider, those who have a known key can still come in
        provider.change(|s| s.is_down = true);
        assert_eq!(code(&login, &token).await, None);

        for bad in [
            LoginConfig {
                users: vec![],
                ..config.clone()
            },
            LoginConfig {
                audience: config.client_id.clone(),
                ..config.clone()
            },
            LoginConfig {
                issuer: "http://auth.example.com".to_string(),
                ..config
            },
        ] {
            assert!(Login::new(bad).is_err());
        }
    }
}
