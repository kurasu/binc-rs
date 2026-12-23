//! A connection to a server for lists of what is in its directories. It stays open for some time, so that going
//! through many directories doesn't connect and log in every time.

use crate::Error;
use crate::remote::{Session, no_connection, refused_at};
use crate::tokens::Access;
use binc_protocol::client;
use binc_protocol::message::{Details, Entry};
use binc_protocol::transport::SILENCE;
use binc_protocol::url::DocumentUrl;
use std::collections::VecDeque;
use std::future::pending;
use std::sync::mpsc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

/// An unused connection is closed after this time
const IDLE: Duration = Duration::from_secs(300);

type ListResult = Result<Vec<Entry>, Error>;

struct Job {
    path: String,
    details: Details,
    reply: mpsc::Sender<ListResult>,
}

/// The connection to one server, on a thread that ends when this is dropped
#[derive(Clone)]
pub(crate) struct Lists {
    jobs: UnboundedSender<Job>,
}

impl Lists {
    /// Only the server of the address matters
    pub fn new(server: DocumentUrl, access: Access) -> Result<Lists, Error> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (sender, jobs) = unbounded_channel();
        std::thread::Builder::new()
            .name("binc lists".to_string())
            .spawn(move || runtime.block_on(run(server, access, jobs)))?;
        Ok(Lists { jobs: sender })
    }

    /// Wait for a list. Several threads can do that at the same time.
    pub fn get(&self, path: &str, details: Details) -> ListResult {
        self.ask(path, details).get()
    }

    /// Ask for a list, and wait for it later
    pub fn ask(&self, path: &str, details: Details) -> Answer {
        let (reply, result) = mpsc::channel();
        let path = path.trim_matches('/').to_string();
        let _ = self.jobs.send(Job {
            path,
            details,
            reply,
        });
        Answer(result)
    }
}

pub(crate) struct Answer(mpsc::Receiver<ListResult>);

impl Answer {
    pub fn get(self) -> ListResult {
        let stopped = || {
            Err(Error::Server(
                "the request failed because of a bug".to_string(),
            ))
        };
        self.0.recv().unwrap_or_else(|_| stopped())
    }
}

async fn run(server: DocumentUrl, access: Access, mut jobs: UnboundedReceiver<Job>) {
    // Those that have no answer
    let mut waiting = VecDeque::new();
    loop {
        if waiting.is_empty() {
            match jobs.recv().await {
                Some(job) => waiting.push_back(job),
                None => return,
            }
        }
        let mut session = match Session::open(&server, &access).await {
            Ok(session) => session,
            Err(e) => {
                fail(&mut waiting, &mut jobs, e);
                continue;
            }
        };
        let (error, was_answered) = follow(&server, &mut session, &mut waiting, &mut jobs).await;
        match error {
            None => session.writer.close().await,
            // It may only have been too old, such as after the server was restarted. So they are tried again, but
            // not for ever.
            Some(_) if was_answered || waiting.is_empty() => {}
            Some(e) => fail(&mut waiting, &mut jobs, e),
        }
    }
}

/// Tell everybody who waits now
fn fail(waiting: &mut VecDeque<Job>, jobs: &mut UnboundedReceiver<Job>, error: Error) {
    waiting.extend(std::iter::from_fn(|| jobs.try_recv().ok()));
    for job in waiting.drain(..) {
        let error = match &error {
            Error::LoginNeeded(login) => Error::LoginNeeded(login.clone()),
            Error::NoConnection(reason) => Error::NoConnection(reason.clone()),
            other => Error::Server(other.to_string()),
        };
        let _ = job.reply.send(Err(error));
    }
}

/// Answer until the connection is lost, or not needed any more. Also returns whether anything was answered.
async fn follow(
    server: &DocumentUrl,
    session: &mut Session,
    waiting: &mut VecDeque<Job>,
    jobs: &mut UnboundedReceiver<Job>,
) -> (Option<Error>, bool) {
    let mut was_answered = false;
    let mut is_open = true;
    let mut last = Instant::now();
    for job in waiting.iter() {
        session.client.list(&job.path, job.details);
    }
    loop {
        if let Err(e) = session.send().await {
            return (Some(e), was_answered);
        }
        while let Some(event) = session.client.next_event() {
            let client::Event::Listing {
                path,
                details,
                result,
            } = event
            else {
                continue;
            };
            let is_same = |job: &Job| job.path == path && job.details == details;
            if let Some(job) = waiting.iter().position(is_same) {
                let job = waiting.remove(job).expect("it was just found");
                let result = result.map_err(|e| refused_at(server, e));
                let _ = job.reply.send(result);
                was_answered = true;
            }
        }
        if !is_open && waiting.is_empty() {
            return (None, was_answered);
        }
        let deadline = last + if waiting.is_empty() { IDLE } else { SILENCE };
        let next_job = async {
            match is_open {
                true => jobs.recv().await,
                false => pending().await,
            }
        };
        tokio::select! {
            job = next_job => match job {
                Some(job) => {
                    session.client.list(&job.path, job.details);
                    waiting.push_back(job);
                    last = Instant::now();
                }
                None => is_open = false,
            },
            received = session.receive() => match received {
                // A ping doesn't mean that the connection is in use
                Ok(()) if waiting.is_empty() => {}
                Ok(()) => last = Instant::now(),
                Err(e) => return (Some(e), was_answered),
            },
            () = sleep_until(deadline) => {
                let silent = || no_connection("the server doesn't answer");
                return ((!waiting.is_empty()).then(silent), false);
            }
        }
    }
}
