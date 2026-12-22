//! Logging in from programs: with the browser on this computer, or with a code that is entered on another device

use crate::oidc::{Attempt, DeviceAnswer, DeviceCode, Granted, Provider};
use crate::store::Store;
use crate::{Error, Inner, Logins, parse_server, server_key};
use binc_repo::LoginInfo;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use url::Url;

/// How long a login page may stay open
const PATIENCE: Duration = Duration::from_secs(600);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Run something on a thread of its own, which goes on whatever happens to the caller
pub(crate) fn run_in_background(work: impl Future<Output = ()> + Send + 'static) {
    std::thread::spawn(move || match runtime() {
        Ok(runtime) => runtime.block_on(work),
        Err(e) => log::error!("can't start: {e}"),
    });
}

fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// Works also for a caller that uses tokio itself
fn block_on<R: Send>(work: impl Future<Output = Result<R, Error>> + Send) -> Result<R, Error> {
    let run = || {
        let runtime = runtime().map_err(|e| Error::Local(e.to_string()))?;
        runtime.block_on(work)
    };
    let result = std::thread::scope(|s| s.spawn(run).join());
    result.unwrap_or_else(|_| Err(Error::Local("the login failed because of a bug".into())))
}

/// A login page that is open, or can be opened, in a browser on this computer
pub struct BrowserLogin {
    logins: Logins,
    server: String,
    info: LoginInfo,
    provider: Provider,
    attempt: Attempt,
    listener: TcpListener,
}

/// A login that the user finishes on any device
pub struct DeviceLogin {
    logins: Logins,
    server: String,
    info: LoginInfo,
    provider: Provider,
    code: DeviceCode,
}

impl Logins {
    /// The logins of this user, which all programs with binc share. With the variable `BINC_LOGIN_DIR`, they are files
    /// in that folder instead of being in the password store of the system.
    pub fn new() -> Logins {
        match std::env::var_os("BINC_LOGIN_DIR") {
            Some(folder) => Logins::with_store(Store::new(Some(folder.into()), false)),
            None => {
                let folder = dirs::config_dir().map(|f| f.join("binc").join("logins"));
                Logins::with_store(Store::new(folder, true))
            }
        }
    }

    /// Logins that are stored as files in a folder
    pub fn in_folder(folder: impl Into<PathBuf>) -> Logins {
        Logins::with_store(Store::new(Some(folder.into()), false))
    }

    fn with_store(store: Store) -> Logins {
        Logins(Arc::new(Inner {
            current: Default::default(),
            refreshing: Default::default(),
            store,
        }))
    }

    /// Prepare a login in the browser on this computer. Waits for the provider.
    pub fn start_browser(&self, server: &str, info: &LoginInfo) -> Result<BrowserLogin, Error> {
        let server = server_key(&parse_server(server)?)?;
        let provider = block_on(Provider::new(info))?;
        // The browser comes back to this program here
        let listener = TcpListener::bind(("127.0.0.1", 0)).and_then(|listener| {
            listener.set_nonblocking(true)?;
            Ok((listener.local_addr()?, listener))
        });
        let (address, listener) = listener.map_err(|e| Error::Local(e.to_string()))?;
        let attempt = provider.authorize(&format!("http://{address}/callback"))?;
        Ok(BrowserLogin {
            logins: self.clone(),
            server,
            info: info.clone(),
            provider,
            attempt,
            listener,
        })
    }

    /// Get a code that the user can enter on any device. Waits for the provider.
    pub fn start_device(&self, server: &str, info: &LoginInfo) -> Result<DeviceLogin, Error> {
        let server = server_key(&parse_server(server)?)?;
        let (provider, code) = block_on(async {
            let provider = Provider::new(info).await?;
            let code = provider.device_code().await?;
            Ok((provider, code))
        })?;
        Ok(DeviceLogin {
            logins: self.clone(),
            server,
            info: info.clone(),
            provider,
            code,
        })
    }

    /// Store a new login while no other program uses the old one
    fn add_new(&self, server: &str, info: LoginInfo, granted: Granted) -> Result<String, Error> {
        let _lock = self.0.store.lock(server);
        self.add(server, info, granted)
    }
}

impl Default for Logins {
    fn default() -> Self {
        Logins::new()
    }
}

impl BrowserLogin {
    /// The address of the login page
    pub fn url(&self) -> &str {
        &self.attempt.url
    }

    pub fn open(&self) -> Result<(), Error> {
        let result = webbrowser::open(self.url());
        result.map_err(|e| Error::Local(format!("the browser can't be opened: {e}")))
    }

    /// Wait until the user has logged in, or `is_cancelled` is set. Returns the name of the user.
    pub fn finish(self, is_cancelled: &AtomicBool) -> Result<String, Error> {
        let start = Instant::now();
        let answer = loop {
            if is_cancelled.load(Ordering::Relaxed) || start.elapsed() > PATIENCE {
                return Err(Error::Cancelled);
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = self.receive(stream) {
                        break answer;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(POLL_INTERVAL);
                }
                Err(e) => return Err(Error::Local(e.to_string())),
            }
        };
        let granted = block_on(self.provider.finish(&self.attempt, &answer))?;
        self.logins.add_new(&self.server, self.info, granted)
    }

    /// Answer a request from the browser. Returns its address if it is the one with the login.
    fn receive(&self, mut stream: TcpStream) -> Option<Url> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .ok()?;
        let mut line = String::new();
        let mut reader = BufReader::new((&stream).take(1 << 16));
        reader.read_line(&mut line).ok()?;
        // Closing the connection before everything was read could keep the answer from arriving
        while reader.read_line(&mut String::new()).is_ok_and(|n| n > 2) {}
        let path = line.strip_prefix("GET ")?.split(' ').next()?;
        let url = Url::parse("http://127.0.0.1").ok()?.join(path).ok()?;
        // Any web page can send requests here, but doesn't know the state
        let has_state = url
            .query_pairs()
            .any(|(n, v)| n == "state" && v == self.attempt.state);
        let is_answer = url.path() == "/callback" && has_state;
        let (status, text) = match is_answer {
            true if url.query_pairs().any(|(n, _)| n == "error") => (
                "200 OK",
                "You are not logged in. The program tells you why.",
            ),
            true => (
                "200 OK",
                "You can close this page and go back to the program.",
            ),
            false => ("404 Not Found", "There is nothing here."),
        };
        let length = text.len();
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
             Content-Length: {length}\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{text}"
        );
        is_answer.then_some(url)
    }
}

impl DeviceLogin {
    /// The page where the code has to be entered
    pub fn page(&self) -> &str {
        &self.code.verification_uri
    }

    /// A page that has the code already, if the provider has that
    pub fn page_with_code(&self) -> Option<&str> {
        self.code.verification_uri_complete.as_deref()
    }

    pub fn code(&self) -> &str {
        &self.code.user_code
    }

    /// Wait until the user has logged in, or `is_cancelled` is set. Returns the name of the user.
    pub fn finish(self, is_cancelled: &AtomicBool) -> Result<String, Error> {
        let start = Instant::now();
        let mut interval = Duration::from_secs(self.code.interval.unwrap_or(5).clamp(1, 60));
        let limit = Duration::from_secs(self.code.expires_in);
        let granted = loop {
            let next = Instant::now() + interval;
            while Instant::now() < next {
                if is_cancelled.load(Ordering::Relaxed) || start.elapsed() > limit {
                    return Err(Error::Cancelled);
                }
                std::thread::sleep(POLL_INTERVAL);
            }
            match block_on(self.provider.poll_device(&self.code)) {
                Ok(DeviceAnswer::Granted(granted)) => break granted,
                Ok(DeviceAnswer::SlowDown) => interval += Duration::from_secs(5),
                // The provider may be back the next time
                Ok(DeviceAnswer::Pending) | Err(Error::Provider(_)) => {}
                Err(e) => return Err(e),
            }
        };
        self.logins.add_new(&self.server, self.info, granted)
    }
}
