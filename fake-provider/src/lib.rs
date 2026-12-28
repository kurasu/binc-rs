//! An OpenID Connect provider for tests. It has no passwords: whoever asks can choose who they are. Never let other
//! computers reach it.

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use p256::pkcs8::EncodePrivateKey;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;
use url::Url;
use uuid::Uuid;

pub const CLIENT_ID: &str = "binc";
pub const AUDIENCE: &str = "https://binc.example.com";

/// The people it knows: a name, which is also a part of the id, and a group
pub const PEOPLE: [(&str, &str); 3] = [("alice", "binc"), ("bob", "binc"), ("mallory", "other")];

/// What a test can change at any time
#[derive(Debug, Clone)]
pub struct Settings {
    /// In seconds
    pub token_lifetime: u64,
    /// Whether tokens have the name, and access tokens the groups. Otherwise only UserInfo does, as with Authelia.
    pub has_full_tokens: bool,
    /// Answer everything with an error
    pub is_down: bool,
}

struct Login {
    person: String,
    client_id: String,
    redirect_uri: String,
    challenge: String,
    nonce: Option<String>,
}

struct State {
    settings: Settings,
    key: (String, EncodingKey),
    codes: HashMap<String, Login>,
    /// Refresh tokens, with the login they belong to. Each can be used once.
    refresh: HashMap<String, (Uuid, String)>,
    used: HashMap<String, Uuid>,
    /// The person, once they have logged in, by device code and user code
    devices: HashMap<String, (String, Option<String>)>,
    /// How often each path was asked for
    requests: BTreeMap<String, usize>,
}

#[derive(Clone)]
pub struct Provider {
    pub issuer: String,
    state: Arc<Mutex<State>>,
}

pub fn person_id(name: &str) -> String {
    format!("id-of-{name}")
}

fn new_key() -> (String, EncodingKey) {
    let random = [Uuid::new_v4(), Uuid::new_v4()].map(Uuid::into_bytes);
    let secret =
        p256::SecretKey::from_slice(&random.concat()).expect("nearly every number is valid");
    let der = secret.to_pkcs8_der().expect("the key is valid");
    let id = Uuid::new_v4().to_string();
    (id, EncodingKey::from_ec_der(der.as_bytes()))
}

fn now() -> u64 {
    let time = SystemTime::UNIX_EPOCH.elapsed();
    time.expect("it is later than 1970").as_secs()
}

struct Request {
    method: String,
    url: Url,
    bearer: Option<String>,
    form: HashMap<String, String>,
}

fn read_request(stream: &TcpStream, issuer: &str) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split(' ');
    let (method, path) = (words.next()?.to_string(), words.next()?);
    let url = Url::parse(issuer).ok()?.join(path).ok()?;
    let (mut length, mut bearer) = (0, None);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim().split_once(':') else {
            break;
        };
        match name.to_lowercase().as_str() {
            "content-length" => length = value.trim().parse().ok()?,
            "authorization" => {
                bearer = value.trim().strip_prefix("Bearer ").map(str::to_string);
            }
            _ => {}
        }
    }
    let mut body = vec![];
    reader.take(length).read_to_end(&mut body).ok()?;
    let form = url::form_urlencoded::parse(&body).into_owned().collect();
    Some(Request {
        method,
        url,
        bearer,
        form,
    })
}

enum Answer {
    Json(u16, Value),
    Html(String),
    Redirect(String),
}

fn oauth_error(error: &str) -> Answer {
    Answer::Json(400, json!({ "error": error }))
}

impl State {
    fn sign(&self, claims: &Value) -> String {
        let mut header = Header::new(Algorithm::ES256);
        header.typ = Some("at+jwt".to_string());
        header.kid = Some(self.key.0.clone());
        jsonwebtoken::encode(&header, claims, &self.key.1).expect("the key is valid")
    }

    fn claims(&self, issuer: &str, person: &str) -> Value {
        json!({
            "iss": issuer,
            "sub": person_id(person),
            "aud": [AUDIENCE],
            "client_id": CLIENT_ID,
            "iat": now(),
            "exp": now() + self.settings.token_lifetime,
        })
    }

    fn token(&self, issuer: &str, person: &str) -> String {
        let mut claims = self.claims(issuer, person);
        if self.settings.has_full_tokens {
            claims["name"] = person.into();
            claims["groups"] = groups(person);
        }
        self.sign(&claims)
    }

    /// The answer to all ways to get a token
    fn tokens(&mut self, issuer: &str, login: Uuid, person: &str, nonce: Option<String>) -> Answer {
        let refresh_token = Uuid::new_v4().to_string();
        self.refresh
            .insert(refresh_token.clone(), (login, person.to_string()));
        let mut id_token = self.claims(issuer, person);
        id_token["aud"] = CLIENT_ID.into();
        if self.settings.has_full_tokens {
            id_token["name"] = person.into();
        }
        if let Some(nonce) = nonce {
            id_token["nonce"] = nonce.into();
        }
        Answer::Json(
            200,
            json!({
                "access_token": self.token(issuer, person),
                "token_type": "Bearer",
                "expires_in": self.settings.token_lifetime,
                "refresh_token": refresh_token,
                "id_token": self.sign(&id_token),
            }),
        )
    }

    fn token_request(&mut self, issuer: &str, form: &HashMap<String, String>) -> Answer {
        let field = |name: &str| form.get(name).map_or("", String::as_str);
        if field("client_id") != CLIENT_ID {
            return oauth_error("invalid_client");
        }
        match field("grant_type") {
            "authorization_code" => {
                let Some(login) = self.codes.remove(field("code")) else {
                    return oauth_error("invalid_grant");
                };
                let hash = Sha256::digest(field("code_verifier"));
                let is_right = BASE64_URL_SAFE_NO_PAD.encode(hash) == login.challenge
                    && field("redirect_uri") == login.redirect_uri
                    && login.client_id == CLIENT_ID;
                match is_right {
                    true => self.tokens(issuer, Uuid::new_v4(), &login.person, login.nonce),
                    false => oauth_error("invalid_grant"),
                }
            }
            "refresh_token" => {
                let token = field("refresh_token");
                if let Some(login) = self.used.get(token) {
                    // Somebody may have stolen it
                    let login = *login;
                    self.refresh.retain(|_, (l, _)| *l != login);
                    return oauth_error("invalid_grant");
                }
                match self.refresh.remove(token) {
                    Some((login, person)) => {
                        self.used.insert(token.to_string(), login);
                        self.tokens(issuer, login, &person, None)
                    }
                    None => oauth_error("invalid_grant"),
                }
            }
            "urn:ietf:params:oauth:grant-type:device_code" => {
                let code = field("device_code");
                match self.devices.get(code) {
                    None => oauth_error("expired_token"),
                    Some((_, None)) => oauth_error("authorization_pending"),
                    Some((_, Some(person))) => {
                        let person = person.clone();
                        self.devices.remove(code);
                        self.tokens(issuer, Uuid::new_v4(), &person, None)
                    }
                }
            }
            _ => oauth_error("unsupported_grant_type"),
        }
    }

    fn handle(&mut self, issuer: &str, request: Request) -> Answer {
        let path = request.url.path().to_string();
        *self.requests.entry(path.clone()).or_default() += 1;
        if self.settings.is_down {
            return Answer::Json(503, json!({}));
        }
        let query: HashMap<_, _> = request.url.query_pairs().into_owned().collect();
        let field = |name: &str| query.get(name).cloned().unwrap_or_default();
        let person = query
            .get("login")
            .filter(|p| PEOPLE.iter().any(|(n, _)| n == p));
        match (request.method.as_str(), path.as_str()) {
            ("GET", "/.well-known/openid-configuration") => Answer::Json(
                200,
                json!({
                    "issuer": issuer,
                    "authorization_endpoint": format!("{issuer}/authorize"),
                    "token_endpoint": format!("{issuer}/token"),
                    "device_authorization_endpoint": format!("{issuer}/device_authorization"),
                    "userinfo_endpoint": format!("{issuer}/userinfo"),
                    "jwks_uri": format!("{issuer}/jwks"),
                }),
            ),
            ("GET", "/jwks") => {
                let key = Jwk::from_encoding_key(&self.key.1, Algorithm::ES256);
                let mut key = json!(key.expect("the key is valid"));
                key["kid"] = self.key.0.clone().into();
                // Later kinds of keys must not be a problem
                Answer::Json(200, json!({ "keys": [{ "kty": "NEW", "kid": "x" }, key] }))
            }
            ("GET", "/authorize") => {
                let Some(person) = person else {
                    return choose(&request.url, "Log in to binc");
                };
                let code = Uuid::new_v4().to_string();
                let Ok(mut back) = Url::parse(&field("redirect_uri")) else {
                    return oauth_error("invalid_request");
                };
                if field("code_challenge_method") != "S256" || field("response_type") != "code" {
                    return oauth_error("invalid_request");
                }
                back.query_pairs_mut()
                    .append_pair("code", &code)
                    .append_pair("state", &field("state"))
                    .append_pair("iss", issuer);
                let login = Login {
                    person: person.clone(),
                    client_id: field("client_id"),
                    redirect_uri: field("redirect_uri"),
                    challenge: field("code_challenge"),
                    nonce: query.get("nonce").cloned(),
                };
                self.codes.insert(code, login);
                Answer::Redirect(back.into())
            }
            ("POST", "/device_authorization") => {
                let device_code = Uuid::new_v4().to_string();
                let user_code = Uuid::new_v4().simple().to_string()[..8].to_uppercase();
                let devices = &mut self.devices;
                devices.insert(device_code.clone(), (user_code.clone(), None));
                Answer::Json(
                    200,
                    json!({
                        "device_code": device_code,
                        "user_code": user_code,
                        "verification_uri": format!("{issuer}/device"),
                        "verification_uri_complete": format!("{issuer}/device?user_code={user_code}"),
                        "expires_in": 600,
                        "interval": 1,
                    }),
                )
            }
            ("GET", "/device") => {
                let Some(person) = person else {
                    return choose(&request.url, "Let a device log in");
                };
                let code = field("user_code");
                for (user_code, waiting) in self.devices.values_mut() {
                    if *user_code == code {
                        *waiting = Some(person.clone());
                    }
                }
                Answer::Html("Go back to the device.".to_string())
            }
            ("POST", "/token") => self.token_request(issuer, &request.form),
            ("GET", "/userinfo") => {
                let claims = request.bearer.and_then(|token| {
                    jsonwebtoken::dangerous::insecure_decode_claims::<Value>(token).ok()
                });
                let id = claims.as_ref().and_then(|c| c["sub"].as_str());
                match PEOPLE
                    .iter()
                    .find(|(n, _)| Some(person_id(n).as_str()) == id)
                {
                    Some((name, _)) => Answer::Json(
                        200,
                        json!({ "sub": id, "name": name, "groups": groups(name) }),
                    ),
                    None => Answer::Json(401, json!({})),
                }
            }
            _ => Answer::Json(404, json!({})),
        }
    }
}

fn groups(person: &str) -> Value {
    let groups = PEOPLE.iter().filter(|(n, _)| *n == person);
    groups.map(|(_, g)| Value::from(*g)).collect()
}

fn choose(url: &Url, title: &str) -> Answer {
    let link = |(name, _): &(&str, &str)| {
        let mut url = url.clone();
        url.query_pairs_mut().append_pair("login", name);
        let url = url.as_str().replace('&', "&amp;");
        format!("<p><a href=\"{url}\">{name}</a></p>")
    };
    let links: String = PEOPLE.iter().map(link).collect();
    Answer::Html(format!(
        "<title>Fake provider</title><h1>{title}</h1>{links}"
    ))
}

fn answer(mut stream: TcpStream, issuer: &str, state: &Mutex<State>) -> Option<()> {
    let request = read_request(&stream, issuer)?;
    let answer = match request.method.as_str() {
        "OPTIONS" => Answer::Json(200, json!({})),
        _ => lock(state).handle(issuer, request),
    };
    let (status, kind, location, body) = match answer {
        Answer::Json(status, value) => (status, "application/json", None, value.to_string()),
        Answer::Html(text) => (200, "text/html", None, text),
        Answer::Redirect(url) => (302, "text/html", Some(url), String::new()),
    };
    let location = location.map_or(String::new(), |url| format!("Location: {url}\r\n"));
    let length = body.len();
    write!(
        stream,
        "HTTP/1.1 {status} -\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {length}\r\n\
         {location}Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: *\r\n\
         Connection: close\r\n\r\n{body}"
    )
    .ok()
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl Provider {
    /// It runs until the program ends
    pub fn start(address: SocketAddr) -> std::io::Result<Provider> {
        let listener = TcpListener::bind(address)?;
        let issuer = format!("http://{}", listener.local_addr()?);
        let state = Arc::new(Mutex::new(State {
            settings: Settings {
                token_lifetime: 3600,
                has_full_tokens: true,
                is_down: false,
            },
            key: new_key(),
            codes: HashMap::new(),
            refresh: HashMap::new(),
            used: HashMap::new(),
            devices: HashMap::new(),
            requests: BTreeMap::new(),
        }));
        let provider = Provider { issuer, state };
        let result = provider.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let provider = provider.clone();
                std::thread::spawn(move || answer(stream, &provider.issuer, &provider.state));
            }
        });
        Ok(result)
    }

    pub fn change(&self, change: impl FnOnce(&mut Settings)) {
        change(&mut lock(&self.state).settings);
    }

    /// Use another key from now on
    pub fn change_key(&self) {
        lock(&self.state).key = new_key();
    }

    /// An access token, without a login
    pub fn token(&self, person: &str) -> String {
        lock(&self.state).token(&self.issuer, person)
    }

    /// The claims of a normal access token, for tests that change them
    pub fn claims(&self, person: &str) -> Value {
        lock(&self.state).claims(&self.issuer, person)
    }

    pub fn sign(&self, claims: &Value) -> String {
        lock(&self.state).sign(claims)
    }

    /// End all logins. The access tokens stay valid.
    pub fn forget(&self) {
        lock(&self.state).refresh.clear();
    }

    /// How often a path was asked for
    pub fn requests(&self, path: &str) -> usize {
        let state = lock(&self.state);
        state.requests.get(path).copied().unwrap_or(0)
    }
}
