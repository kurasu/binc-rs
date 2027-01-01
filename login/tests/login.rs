//! Logging in to a real server with a small provider that is only for tests

use binc::node_id::NodeId;
use binc_login::{Error, Logins};
use binc_repo::{DocHandle, Event, Location, LoginInfo, Repo, Right, Rights, ServerStatus, Who};
use binc_server::{Config, LoginConfig, Running};
use fake_provider::Provider;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const ROOT: NodeId = NodeId::ROOT_NODE;
const LIMIT: Duration = Duration::from_secs(20);
static RUNNING: AtomicBool = AtomicBool::new(false);

struct Setup {
    provider: Provider,
    config: Config,
    server: Option<Running>,
    folder: PathBuf,
    url: String,
}

impl Setup {
    /// A server with one document, which is there already
    fn new() -> Setup {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("binc-login-test-{}-{count}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let documents = folder.join("server");
        std::fs::create_dir_all(&documents).unwrap();
        let doc = Repo::new().create();
        doc.transact(|tx| tx.set_name(ROOT, "a")).unwrap();
        doc.save_as(documents.join("a.binc")).unwrap();
        drop(doc);

        let provider = Provider::start("127.0.0.1:0".parse().unwrap()).unwrap();
        let mut config = Config::new(documents, "127.0.0.1:0".parse().unwrap());
        config.login = Some(LoginConfig {
            issuer: provider.issuer.clone(),
            client_id: fake_provider::CLIENT_ID.to_string(),
            audience: fake_provider::AUDIENCE.to_string(),
            groups: vec!["binc".to_string()],
            users: vec![],
            groups_claim: "groups".to_string(),
            scopes: "openid profile groups offline_access".to_string(),
        });
        let server = binc_server::start(config.clone()).unwrap();
        config.address = server.address;
        Setup {
            provider,
            url: format!("binc://{}/a.binc", server.address),
            config,
            server: Some(server),
            folder,
        }
    }

    fn start(&mut self) {
        self.server = Some(binc_server::start(self.config.clone()).unwrap());
    }

    /// What one program of the user has
    fn program(&self, user: &str) -> (Repo, Logins) {
        let folder = self.folder.join(user);
        let logins = Logins::in_folder(folder.join("logins"));
        let repo = Repo::new().with_storage(folder.join("documents"));
        (repo.with_tokens(Arc::new(logins.clone())), logins)
    }

    /// Do what the user would do in the browser
    fn log_in(&self, logins: &Logins, info: &LoginInfo, person: &str) -> Result<String, Error> {
        let login = logins.start_browser(&self.url, info)?;
        let url = format!("{}&login={person}", login.url());
        let browser = std::thread::spawn(move || reqwest::blocking::get(url).unwrap().text());
        let result = login.finish(&RUNNING);
        let page = browser.join().unwrap().unwrap();
        assert!(page.contains("close this page"), "{page}");
        result
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.server = None;
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn status(doc: &DocHandle) -> ServerStatus {
    match doc.location() {
        Location::Server { status, .. } => status,
        other => panic!("{other:?}"),
    }
}

fn wait_until(what: &str, is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < LIMIT, "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_login(doc: &DocHandle) -> LoginInfo {
    let is_needed = || matches!(status(doc), ServerStatus::LoginNeeded(_));
    wait_until("the server wants a login", is_needed);
    match status(doc) {
        ServerStatus::LoginNeeded(info) => *info,
        other => panic!("{other:?}"),
    }
}

fn wait_until_live(doc: &DocHandle) {
    let is_live = || status(doc) == ServerStatus::Live && !doc.has_unsaved_changes();
    let start = Instant::now();
    while !is_live() {
        assert!(start.elapsed() < LIMIT, "{:?}", status(doc));
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn add(doc: &DocHandle, name: &str) {
    let result = doc.transact(|tx| {
        let node = tx.add_node("item", ROOT)?;
        tx.set_name(node, name)
    });
    result.unwrap();
}

/// Who added what
fn authors(doc: &DocHandle) -> Vec<String> {
    let mut log = doc.log(10_000);
    log.retain(|e| e.range.is_some() && !e.info.author.is_empty());
    log.sort_by_key(|e| e.range.clone().map(|r| r.start));
    log.into_iter().map(|e| e.info.author).collect()
}

#[test]
fn browser() {
    let setup = Setup::new();
    let (repo, logins) = setup.program("user");
    let doc = repo.open(&setup.url).unwrap();
    let info = wait_for_login(&doc);
    assert_eq!(info.issuer, setup.provider.issuer);
    for result in [
        repo.list(&setup.url.replace("a.binc", "")).map(|_| ()),
        repo.create().upload(&setup.url.replace("a.binc", "b.binc")),
    ] {
        assert_eq!(
            result.unwrap_err().to_string(),
            "you have to log in to use this server"
        );
    }

    assert_eq!(
        setup.log_in(&logins, &info, "alice"),
        Ok("alice".to_string())
    );
    assert_eq!(logins.name(&setup.url).as_deref(), Some("alice"));
    repo.tokens_changed(&setup.url).unwrap();
    wait_until_live(&doc);
    add(&doc, "x");
    wait_until_live(&doc);
    assert_eq!(authors(&doc), ["alice"]);
    assert_eq!(
        repo.list(&setup.url.replace("a.binc", "")).unwrap().len(),
        1
    );

    // Another program of the same user doesn't have to ask
    let other = Logins::in_folder(setup.folder.join("user").join("logins"));
    let other = Repo::new().with_tokens(Arc::new(other));
    let second = other.open(&setup.url).unwrap();
    wait_until_live(&second);
    assert_eq!(authors(&second), ["alice"]);

    logins.log_out(&setup.url).unwrap();
    assert_eq!(logins.name(&setup.url), None);
    repo.tokens_changed(&setup.url).unwrap();
    wait_for_login(&doc);
}

#[test]
fn device() {
    let setup = Setup::new();
    let (repo, logins) = setup.program("user");
    let doc = repo.open(&setup.url).unwrap();
    let info = wait_for_login(&doc);
    // The name has to come from somewhere else then
    setup.provider.change(|s| s.has_full_tokens = false);
    let login = logins.start_device(&setup.url, &info).unwrap();
    let url = format!("{}?user_code={}&login=bob", login.page(), login.code());
    let waiting = std::thread::spawn(move || login.finish(&RUNNING));
    // It has to ask more than once
    std::thread::sleep(Duration::from_millis(1500));
    reqwest::blocking::get(url).unwrap();
    assert_eq!(logins.servers(), [""; 0]);
    assert_eq!(waiting.join().unwrap(), Ok("bob".to_string()));
    repo.tokens_changed(&setup.url).unwrap();
    wait_until_live(&doc);
    let server = setup.url.trim_end_matches("a.binc");
    assert_eq!(logins.servers(), [server]);
    logins.log_out(server).unwrap();
    assert_eq!(logins.servers(), [""; 0]);
}

/// Tokens expire after two seconds here, and nobody notices
#[test]
fn renewal() {
    let setup = Setup::new();
    setup.provider.change(|s| s.token_lifetime = 2);
    let (repo, logins) = setup.program("user");
    let doc = repo.open(&setup.url).unwrap();
    let info = wait_for_login(&doc);
    setup.log_in(&logins, &info, "alice").unwrap();
    repo.tokens_changed(&setup.url).unwrap();
    // Each refresh token works only once, and these two have the same
    let (other_repo, _) = setup.program("user");
    let other_repo = other_repo.with_storage(setup.folder.join("other"));
    let second = other_repo.open(&setup.url).unwrap();
    wait_until_live(&doc);
    wait_until_live(&second);

    let start = Instant::now();
    let mut count = 0;
    while start.elapsed() < Duration::from_secs(7) {
        for doc in [&doc, &second] {
            add(doc, "x");
            count += 1;
        }
        std::thread::sleep(Duration::from_millis(100));
        for doc in [&doc, &second] {
            let status = status(doc);
            assert!(
                !matches!(status, ServerStatus::LoginNeeded(_)),
                "{status:?}"
            );
            assert!(!matches!(status, ServerStatus::Failed(_)), "{status:?}");
        }
    }
    wait_until("everything arrives once", || {
        authors(&doc).len() == count && authors(&second).len() == count
    });
    assert!(setup.provider.requests("/token") >= 5);

    // While the provider is away, that is no reason to log in again
    setup.provider.change(|s| s.is_down = true);
    let is_offline = || matches!(status(&doc), ServerStatus::Offline(_));
    wait_until("the token has expired", is_offline);
    setup.provider.change(|s| s.is_down = false);
    doc.retry();
    wait_until_live(&doc);

    // Now it is
    setup.provider.forget();
    wait_for_login(&doc);
}

#[test]
fn not_allowed() {
    let setup = Setup::new();
    let (repo, logins) = setup.program("user");
    let doc = repo.open(&setup.url).unwrap();
    let info = wait_for_login(&doc);
    setup.log_in(&logins, &info, "mallory").unwrap();
    repo.tokens_changed(&setup.url).unwrap();
    let is_refused = || matches!(status(&doc), ServerStatus::Failed(_));
    wait_until("the server says no", is_refused);
    // Somebody else may
    logins.log_out(&setup.url).unwrap();
    setup.log_in(&logins, &info, "alice").unwrap();
    repo.tokens_changed(&setup.url).unwrap();
    wait_until_live(&doc);
}

/// What somebody did offline is never sent with the name of somebody else
#[test]
fn changes_belong_to_a_person() {
    let mut setup = Setup::new();
    let (repo, logins) = setup.program("user");
    let doc = repo.open(&setup.url).unwrap();
    let info = wait_for_login(&doc);
    setup.log_in(&logins, &info, "alice").unwrap();
    repo.tokens_changed(&setup.url).unwrap();
    wait_until_live(&doc);
    setup.server = None;
    let is_offline = || matches!(status(&doc), ServerStatus::Offline(_));
    wait_until("the server is gone", is_offline);
    add(&doc, "from alice");
    // Also after the program was started again
    drop((doc, repo, logins));
    setup.start();

    let (repo, logins) = setup.program("user");
    logins.log_out(&setup.url).unwrap();
    setup.log_in(&logins, &info, "bob").unwrap();
    let doc = repo.open(&setup.url).unwrap();
    let is_refused = || matches!(status(&doc), ServerStatus::Failed(_));
    wait_until("bob can't send it", is_refused);
    assert!(doc.has_unsaved_changes());

    setup.log_in(&logins, &info, "alice").unwrap();
    repo.tokens_changed(&setup.url).unwrap();
    wait_until_live(&doc);
    assert_eq!(authors(&doc), ["alice"]);

    // Now nothing is waiting
    setup.log_in(&logins, &info, "bob").unwrap();
    repo.tokens_changed(&setup.url).unwrap();
    wait_until_live(&doc);
    add(&doc, "from bob");
    wait_until("both are there", || authors(&doc) == ["alice", "bob"]);
}

#[test]
fn unsafe_places() {
    let setup = Setup::new();
    let (_, logins) = setup.program("user");
    let login = setup.config.login.clone().unwrap();
    let info = |issuer: &str| LoginInfo {
        issuer: issuer.to_string(),
        client_id: login.client_id.clone(),
        scopes: login.scopes.clone(),
        audience: login.audience.clone(),
    };
    let start = |server: &str, issuer: &str| logins.start_browser(server, &info(issuer)).err();
    // Others could read the token on its way to the server
    let error = start("binc://example.com/a", &login.issuer);
    assert!(matches!(error, Some(Error::Server(_))));
    // Or on its way from the provider
    let error = start(&setup.url, "http://example.com");
    assert!(matches!(error, Some(Error::Provider(_))));
    // The provider has another name than this
    let error = start(&setup.url, &format!("{}/", login.issuer));
    assert!(matches!(error, Some(Error::Provider(_))));
    assert_eq!(start(&setup.url, &login.issuer), None);

    // Nobody but the provider knows the state
    let login = logins
        .start_browser(&setup.url, &info(&login.issuer))
        .unwrap();
    let url = reqwest::Url::parse(login.url()).unwrap();
    let mut pairs = url.query_pairs();
    let back = pairs
        .find(|(n, _)| n == "redirect_uri")
        .unwrap()
        .1
        .into_owned();
    let is_cancelled = Arc::new(AtomicBool::new(false));
    let waiting = std::thread::spawn({
        let is_cancelled = is_cancelled.clone();
        move || login.finish(&is_cancelled)
    });
    let answer = reqwest::blocking::get(format!("{back}?code=x&state=y")).unwrap();
    assert_eq!(answer.status(), 404);
    assert!(!waiting.is_finished());
    is_cancelled.store(true, Ordering::Relaxed);
    assert_eq!(waiting.join().unwrap(), Err(Error::Cancelled));
}

#[test]
fn private_folders() {
    let mut setup = Setup::new();
    let start = |setup: &Setup, person: &str| {
        let repo = Repo::new().with_storage(setup.folder.join(person));
        repo.set_token(&setup.provider.token(person));
        // The server has to know the name before it can have rights
        repo.list(&setup.url.replace("a.binc", "")).unwrap();
        repo
    };
    let (alice, bob) = (start(&setup, "alice"), start(&setup, "bob"));
    let url = setup.url.clone();
    let at = |path: &str| url.replace("a.binc", path);
    let person = |name: &str| Who::Person(name.to_string());
    let only_alice = Rights(vec![(person("alice"), Right::Manage)]);
    let folder = at("private");
    assert_eq!(alice.rights(&folder).unwrap(), None);
    alice.set_rights(&folder, &only_alice).unwrap();
    assert_eq!(alice.rights(&folder).unwrap(), Some(only_alice.clone()));
    let private = at("private/p.binc");
    let doc = alice.create();
    add(&doc, "x");
    doc.upload(&private).unwrap();
    let doc = alice.open(&private).unwrap();
    wait_until_live(&doc);
    assert_eq!(doc.right(), Some(Right::Manage));

    let names = |repo: &Repo, path: &str| {
        let entries = repo.list(&at(path)).unwrap();
        entries.into_iter().map(|e| e.name).collect::<Vec<_>>()
    };
    assert_eq!(names(&bob, ""), ["a.binc"]);
    assert_eq!(bob.rights(&folder).unwrap(), None);
    let error = bob.set_rights(&folder, &only_alice).unwrap_err();
    assert!(matches!(error, binc_repo::Error::NoRight(_)), "{error:?}");
    let error = bob.open(&private).unwrap().wait(LIMIT).unwrap_err();
    assert!(matches!(error, binc_repo::Error::NotFound(_)), "{error:?}");

    // Everybody in the group of both may read it
    let mut rights = only_alice.clone();
    rights.0.push((Who::Group("binc".to_string()), Right::Read));
    alice.set_rights(&folder, &rights).unwrap();
    assert_eq!(names(&bob, ""), ["a.binc", "private"]);
    let seen = bob.open(&private).unwrap();
    wait_until_live(&seen);
    assert!(!seen.can_edit());
    let error = seen.transact(|tx| tx.set_name(ROOT, "no")).unwrap_err();
    assert!(matches!(error, binc_repo::Error::NoRight(_)), "{error:?}");
    let error = bob.set_rights(&folder, &rights).unwrap_err();
    assert!(matches!(error, binc_repo::Error::NoRight(_)), "{error:?}");

    let events = seen.subscribe();
    rights.0.push((person("Bob"), Right::Write));
    alice.set_rights(&folder, &rights).unwrap();
    wait_until("bob may write", || seen.can_edit());
    assert!(events.try_iter().any(|e| e == Event::Right));
    add(&seen, "from bob");
    wait_until_live(&seen);
    // Nobody has this name yet, so anybody could take it
    rights.0.push((person("Carol"), Right::Write));
    let error = alice.set_rights(&folder, &rights).unwrap_err();
    assert!(error.to_string().contains("Carol"), "{error}");

    // After the next start of the server it is the same
    setup.server = None;
    setup.start();
    seen.retry();
    wait_until_live(&seen);
    assert_eq!(seen.right(), Some(Right::Write));
    alice.set_rights(&folder, &only_alice).unwrap();
    wait_until("bob is out", || seen.right() == Some(Right::None));
    assert!(matches!(status(&seen), ServerStatus::Failed(_)));
    assert!(!seen.is_gone() && !seen.can_edit());
    assert_eq!(names(&bob, ""), ["a.binc"]);

    // Who may manage everything is in the settings
    setup.server = None;
    setup.config.rights.manager_users = vec![fake_provider::person_id("bob")];
    setup.start();
    let bob = start(&setup, "bob");
    assert_eq!(names(&bob, "private"), ["p.binc"]);
}
