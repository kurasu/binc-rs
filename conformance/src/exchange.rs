//! Recorded messages between clients and a server. The format is described in `conformance/README.md`.

use crate::{Result, parse_hex};
use binc::summary::Summary;
use binc_protocol::directory::names_in;
use binc_protocol::frame;
use binc_protocol::message::{Change, Details, Entry, FileInfo, Kind, ServerMessage};
use binc_protocol::moves::{Deleted, Moves, TRASH, after_move, is_below};
use binc_protocol::people::People;
use binc_protocol::rights::RIGHTS;
use binc_protocol::server::{Action, ConnectionId, ListRequest, Server, Storage};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

/// How the server has to be set up
pub const TOKEN: &str = "secret";
pub const MAX_MESSAGE: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A client sends a message on the connection with this number
    Send(u64, Vec<u8>),
    /// The client on this connection gets a message
    Receive(u64, Vec<u8>),
    /// The server closes the connection
    Closed(u64),
}

type Files = BTreeMap<String, Vec<u8>>;

#[derive(Debug, Default)]
pub struct Exchange {
    /// The files on the server before and after
    pub before: Files,
    pub after: Files,
    pub steps: Vec<Step>,
}

impl Exchange {
    pub fn parse(text: &str) -> Result<Exchange> {
        let mut exchange = Exchange::default();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let (first, rest) = line.split_once(' ').ok_or("a line with one word")?;
            let (second, hex) = rest.split_once(' ').unwrap_or((rest, ""));
            let bytes = parse_hex(hex)?;
            match (first, second) {
                ("file", path) => _ = exchange.before.insert(path.to_string(), bytes),
                ("stored", path) => _ = exchange.after.insert(path.to_string(), bytes),
                (n, ">") => exchange.steps.push(Step::Send(n.parse()?, bytes)),
                (n, "<") => exchange.steps.push(Step::Receive(n.parse()?, bytes)),
                (n, "closed") => exchange.steps.push(Step::Closed(n.parse()?)),
                _ => return Err(format!("unknown line: {line}").into()),
            }
        }
        Ok(exchange)
    }
}

#[derive(Default)]
struct Memory(Files, Moves, People, bool);

impl Memory {
    fn entries(&self, path: &str, below: bool) -> io::Result<Vec<Entry>> {
        let names = names_in(self.0.keys().map(String::as_str), path, below);
        if !path.is_empty() && !self.0.keys().any(|p| is_below(p, path)) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let entry = |(name, is_directory): (String, bool)| {
            let full = match path {
                "" => name.clone(),
                path => format!("{path}/{name}"),
            };
            Entry {
                name,
                ..entry(self.0.get(&full).filter(|_| !is_directory))
            }
        };
        Ok(names.into_iter().map(entry).collect())
    }
}

/// For a file with these contents, or for a directory
fn entry(data: Option<&Vec<u8>>) -> Entry {
    let mut entry = Entry {
        is_directory: data.is_none(),
        file: Some(FileInfo::default()),
        ..Entry::default()
    };
    if let Some(data) = data {
        entry.file = Some(FileInfo {
            size: data.len() as u64,
            time: 0,
        });
        entry.kind = Some(match Summary::read(io::Cursor::new(data)) {
            Ok(Some(summary)) => {
                entry.last_change = Some(summary.last_change);
                Kind::Document {
                    id: summary.id,
                    document_type: summary.document_type,
                }
            }
            _ => Kind::Other,
        });
    }
    entry
}

impl Storage for Memory {
    fn list(&mut self, list: &ListRequest) -> Option<io::Result<Vec<Entry>>> {
        Some(self.entries(&list.path, list.below))
    }

    fn create(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        if self.0.contains_key(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.0.insert(path.to_string(), data.to_vec());
        Ok(())
    }

    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        let file = self.0.get(path).cloned();
        file.ok_or(io::ErrorKind::NotFound.into())
    }

    fn append(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let file = self.0.get_mut(path).ok_or(io::ErrorKind::NotFound)?;
        file.extend(data);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn replace(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let file = self.0.get_mut(path).ok_or(io::ErrorKind::NotFound)?;
        *file = data.to_vec();
        Ok(())
    }

    fn truncate(&mut self, path: &str, length: u64) -> io::Result<()> {
        let file = self.0.get_mut(path).ok_or(io::ErrorKind::NotFound)?;
        file.truncate(usize::try_from(length).map_err(io::Error::other)?);
        Ok(())
    }

    fn find(&mut self, path: &str, _: Details) -> io::Result<Option<Entry>> {
        let is_directory = || self.0.keys().any(|p| is_below(p, path));
        let found = self.0.get(path).map(|data| entry(Some(data)));
        Ok(found.or_else(|| is_directory().then(|| entry(None))))
    }

    fn rename(&mut self, path: &str, new: &str) -> io::Result<()> {
        if self.find(new, Details::NONE)?.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let files = std::mem::take(&mut self.0).into_iter();
        let renamed = files.map(|(p, data)| (after_move(&p, path, new).unwrap_or(p), data));
        self.0 = renamed.collect();
        self.1.add(path, new);
        Ok(())
    }

    fn remove(&mut self, path: &str) -> io::Result<()> {
        self.0.retain(|p, _| !is_below(p, path));
        Ok(())
    }

    fn moves(&self) -> &Moves {
        &self.1
    }

    fn people(&self) -> &People {
        &self.2
    }

    fn add_name(&mut self, id: &str, name: &str) -> io::Result<()> {
        self.2.add(id, name);
        Ok(())
    }

    fn trash(&mut self) -> io::Result<Vec<String>> {
        let entries = self.entries(TRASH, false).unwrap_or_default();
        Ok(entries.into_iter().map(|e| e.name).collect())
    }

    fn rights(&mut self) -> Vec<String> {
        let is_rights = |p: &&String| *p == RIGHTS || p.ends_with(&format!("/{RIGHTS}"));
        self.0.keys().filter(is_rights).cloned().collect()
    }

    fn had_rights(&self) -> bool {
        self.3
    }

    fn note_rights(&mut self) -> io::Result<()> {
        self.3 = true;
        Ok(())
    }
}

/// Let the server of binc-rs answer the messages of the clients. Returns everything that happens, and the
/// files afterwards.
pub fn answer(exchange: &Exchange) -> (Vec<Step>, Files) {
    let storage = Memory(
        exchange.before.clone(),
        Moves::default(),
        People::default(),
        false,
    );
    let mut server = Server::new(storage, "test", TOKEN, MAX_MESSAGE);
    let mut connections: BTreeMap<u64, ConnectionId> = BTreeMap::new();
    let mut steps = vec![];
    for step in &exchange.steps {
        let Step::Send(number, message) = step else {
            continue;
        };
        steps.push(step.clone());
        let id = *connections
            .entry(*number)
            .or_insert_with(|| server.connect());
        let mut actions = server.receive(id, message);
        actions.extend(server.tell());
        for action in actions {
            let number = |id| {
                connections
                    .iter()
                    .find(|(_, i)| **i == id)
                    .map_or(0, |c| *c.0)
            };
            steps.push(match action {
                Action::Send(id, message) => Step::Receive(number(id), message),
                Action::Close(id) => Step::Closed(number(id)),
                Action::Check(..) => unreachable!("this server has no login"),
            });
        }
    }
    (steps, server.into_storage().0)
}

/// Write an exchange again, with the answers of binc-rs. The lines of the clients and comments stay, and so do
/// answers that only differ in what servers may choose.
pub fn bless(text: &str) -> Result<String> {
    let old = Exchange::parse(text)?;
    let (mut steps, files) = answer(&old);
    for (step, old) in steps.iter_mut().zip(old.steps) {
        if is_same(step, &old)? {
            *step = old;
        }
    }
    let mut answers = VecDeque::from(steps);
    let mut result = String::new();
    for line in text.lines() {
        let words: Vec<&str> = line.splitn(3, ' ').collect();
        let is_answer = matches!(words[..], [_, "<" | "closed", ..] | ["stored", ..]);
        if is_answer && words[0] != "#" {
            continue;
        }
        result += &format!("{line}\n");
        if !matches!(words[..], [_, ">", _]) || words[0] == "#" {
            continue;
        }
        answers.pop_front();
        while let Some(answer) = answers.pop_front_if(|a| !matches!(a, Step::Send(..))) {
            result += &match answer {
                Step::Receive(number, message) => {
                    let about = describe(&message)?;
                    format!("{number} < {}  # {about}\n", hex(&message))
                }
                Step::Closed(number) | Step::Send(number, _) => format!("{number} closed\n"),
            };
        }
    }
    let mut result = result.trim_end().to_string() + "\n\n";
    for (path, data) in files {
        result += &format!("stored {path} {}\n", hex(&data));
    }
    Ok(result)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn describe(message: &[u8]) -> Result<String> {
    Ok(match ServerMessage::decode(message)?.1 {
        Some(ServerMessage::Connected { version, .. }) => format!("Connected, version {version}"),
        Some(ServerMessage::Listing { entries, .. }) => {
            let names = entries.iter().map(|e| match e.is_directory {
                true => format!("{}/", e.name),
                false => e.name.clone(),
            });
            format!("Listing: {}", names.collect::<Vec<_>>().join(", "))
        }
        Some(ServerMessage::Done) => "Done".to_string(),
        Some(ServerMessage::Opened {
            channel,
            start,
            current,
            ..
        }) => format!("Opened, channel {channel}, from revision {start} of {current}"),
        Some(ServerMessage::Appended {
            channel, revision, ..
        }) => format!("Appended on channel {channel}, up to revision {revision}"),
        Some(ServerMessage::Accepted { count, rejected }) => match rejected {
            Some(reason) => format!("Accepted {count}, then rejected one: {reason}"),
            None => format!("Accepted {count}"),
        },
        Some(ServerMessage::Error(e)) => match e.moved {
            Some(path) => format!("Error: {}, but it is {path} now", e.text),
            None => format!("Error: {}", e.text),
        },
        Some(ServerMessage::May { channel, right }) => {
            format!("May {} with channel {channel}", right.name())
        }
        Some(ServerMessage::Moved { channel, path }) => match path {
            Some(path) => format!("Moved: channel {channel} is {path} now"),
            None => format!("Moved: the document of channel {channel} is gone"),
        },
        Some(ServerMessage::Changed {
            follow, changes, ..
        }) => {
            let changes = changes.iter().map(|change| match change {
                Change::Is(entry) if entry.is_directory => format!("{}/", entry.name),
                Change::Is(entry) => entry.name.clone(),
                Change::Gone { path, .. } => format!("not {path:?}"),
            });
            let changes = changes.collect::<Vec<_>>().join(", ");
            format!("Changed, for request {follow}: {changes}")
        }
        Some(ServerMessage::Person {
            channel,
            person,
            presence,
        }) => match presence {
            Some(p) => format!("Person {person} on channel {channel}: {}", p.name),
            None => format!("Person {person} on channel {channel} left"),
        },
        None => return Err("an unknown message".into()),
    })
}

/// Whether a message is what is expected. What servers may choose is left out: their name, the list of operations
/// that they know, the times of files and in the trash, and texts for users.
fn matches(actual: &[u8], expected: &[u8]) -> Result<bool> {
    let simplify = |message: &[u8]| -> Result<_> {
        let (request, message) = ServerMessage::decode(message)?;
        let mut message = message.ok_or("an unknown message")?;
        match &mut message {
            ServerMessage::Connected {
                server, operations, ..
            } => {
                server.clear();
                operations.clear();
            }
            ServerMessage::Accepted { rejected, .. } => {
                rejected.iter_mut().for_each(String::clear);
            }
            ServerMessage::Error(e) => {
                e.text.clear();
                e.moved.iter_mut().for_each(remove_time);
            }
            ServerMessage::Moved { path, .. } => path.iter_mut().for_each(remove_time),
            ServerMessage::Listing { entries, .. } => {
                let files = entries.iter_mut().filter_map(|e| e.file.as_mut());
                files.for_each(|file| file.time = 0);
            }
            ServerMessage::Changed { changes, .. } => {
                for change in changes {
                    if let Change::Is(Entry {
                        file: Some(file), ..
                    }) = change
                    {
                        file.time = 0;
                    }
                }
            }
            _ => {}
        }
        Ok((request, message))
    };
    Ok(simplify(actual)? == simplify(expected)?)
}

/// Leave out when something was put into the trash
fn remove_time(path: &mut String) {
    let deleted = Deleted::read(path).map(|deleted| format!("{TRASH}/{}", deleted.path));
    if let Some(deleted) = deleted {
        *path = deleted;
    }
}

/// Like `matches`, for a step
fn is_same(actual: &Step, expected: &Step) -> Result<bool> {
    match (actual, expected) {
        (Step::Receive(a, actual), Step::Receive(b, expected)) if a == b => {
            matches(actual, expected)
        }
        _ => Ok(actual == expected),
    }
}

fn receive(connection: &mut TcpStream) -> Result<Option<Vec<u8>>> {
    let mut decoder = frame::Decoder::new(1 << 24);
    let mut byte = [0];
    loop {
        if let Some(message) = decoder.next_message()? {
            return Ok(Some(message));
        }
        // One byte at a time, so that nothing of the next message is taken
        if connection.read(&mut byte)? == 0 {
            return Ok(None);
        }
        decoder.buffer().extend(byte);
    }
}

/// Check a running server that clients reach by TCP, and that serves this directory. It needs the token `secret`, and
/// a largest message of 1000 bytes. The files of the exchange must not exist, and are removed afterwards.
pub fn check_server(exchange: &Exchange, address: SocketAddr, directory: &Path) -> Result<()> {
    let paths = exchange.before.keys().chain(exchange.after.keys());
    let files: BTreeSet<_> = paths.map(|path| directory.join(path)).collect();
    if let Some(file) = files.iter().find(|f| f.exists()) {
        return Err(format!("{} exists already", file.display()).into());
    }
    let result = run(exchange, address, directory);
    for file in &files {
        let _ = fs::remove_file(file);
    }
    for file in &files {
        let parents = file.ancestors().skip(1);
        for parent in parents.take_while(|p| *p != directory) {
            // Only works if it is empty
            let _ = fs::remove_dir(parent);
        }
    }
    result
}

fn run(exchange: &Exchange, address: SocketAddr, directory: &Path) -> Result<()> {
    for (path, data) in &exchange.before {
        let file = directory.join(path);
        fs::create_dir_all(file.parent().ok_or("no directory")?)?;
        fs::write(file, data)?;
    }

    let mut connections = BTreeMap::new();
    for (i, step) in exchange.steps.iter().enumerate() {
        let i = i + 1;
        let (Step::Send(number, _) | Step::Receive(number, _) | Step::Closed(number)) = step;
        if !connections.contains_key(number) {
            let stream = TcpStream::connect(address)?;
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            connections.insert(number, stream);
        }
        let connection = connections.get_mut(number).ok_or("no connection")?;
        match step {
            Step::Send(_, message) => connection.write_all(&frame::encode(message))?,
            Step::Receive(_, expected) => {
                let what = describe(expected)?;
                let message = receive(connection).map_err(|e| format!("step {i}, {what}: {e}"))?;
                let message = message.ok_or(format!("step {i}: closed instead of {what}"))?;
                if !matches(&message, expected)? {
                    let actual = describe(&message)?;
                    return Err(format!("step {i}: {actual} instead of {what}").into());
                }
            }
            Step::Closed(_) => {
                if let Ok(Some(message)) = receive(connection) {
                    let actual = describe(&message)?;
                    return Err(format!("step {i}: {actual} instead of closing").into());
                }
            }
        }
    }
    for (path, expected) in &exchange.after {
        if fs::read(directory.join(path))? != *expected {
            return Err(format!("{path} is different").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{files, name};
    use binc_protocol::message::ClientMessage;

    #[test]
    fn binc_rs_conforms() {
        let files = files("exchange").unwrap();
        assert!(!files.is_empty());
        for file in files {
            let text = fs::read_to_string(&file).unwrap();
            let expected = Exchange::parse(&text).unwrap();
            let (steps, after) = answer(&expected);
            assert_eq!(steps.len(), expected.steps.len(), "{}", name(&file));
            for (step, expected) in steps.iter().zip(&expected.steps) {
                assert!(
                    is_same(step, expected).unwrap(),
                    "{}: {step:?} is not {expected:?}",
                    name(&file)
                );
            }
            assert_eq!(after, expected.after, "{}", name(&file));
            for step in &steps {
                if let Step::Send(_, message) = step
                    && let Ok((request, Some(decoded))) = ClientMessage::decode(message)
                    // Nothing else is read if the version is not known
                    && !matches!(&decoded, ClientMessage::Connect { versions: (2.., _), .. })
                {
                    let encoded = decoded.encode(request);
                    assert!(
                        message.starts_with(&encoded),
                        "{}: {} is not {}",
                        name(&file),
                        hex(message),
                        hex(&encoded)
                    );
                }
            }
        }
    }
}
