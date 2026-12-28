//! What a shell suggests: files, documents on servers, and nodes. A shell waits for it, so nothing may take long.

use crate::address::{Address, NodeRef, escape_name, is_url};
use crate::text::safe;
use binc::document::Document;
use binc::node_store::NodeStore;
use binc_login::Logins;
use binc_repo::{DocumentUrl, Repo};
use clap_complete::engine::CompletionCandidate;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::path::Path;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

/// How long to wait for a server
const LIMIT: Duration = Duration::from_millis(1500);
/// Reading larger files takes too long
const LARGEST_FILE: u64 = 20_000_000;
/// Nobody reads more
const MOST: usize = 500;

/// Text that can be in a suggestion. What would control the terminal is left out.
fn candidates(texts: Vec<String>) -> Vec<CompletionCandidate> {
    let texts = texts.into_iter().filter(|text| safe(text) == *text);
    texts.take(MOST).map(CompletionCandidate::new).collect()
}

/// A folder or a document
pub fn places(current: &OsStr) -> Vec<CompletionCandidate> {
    let text = current.to_str().unwrap_or_default();
    candidates(complete_place(text))
}

/// A document, and a node in it after `#`
pub fn nodes(current: &OsStr) -> Vec<CompletionCandidate> {
    let text = current.to_str().unwrap_or_default();
    let is_file = !is_url(text) && Path::new(text).exists();
    match text.split_once('#').filter(|_| !is_file) {
        None => places(current),
        Some(_) => candidates(complete_node(text).unwrap_or_default()),
    }
}

/// Do something that can take long, and give up if it does
fn in_time<R: Send + 'static>(work: impl FnOnce() -> Option<R> + Send + 'static) -> Option<R> {
    let (sender, receiver) = channel();
    thread::spawn(move || sender.send(work()));
    receiver.recv_timeout(LIMIT).ok().flatten()
}

fn repo() -> Repo {
    crate::new_repo(&Logins::new())
}

fn complete_place(text: &str) -> Vec<String> {
    let mut found = match text.rsplit_once('/') {
        Some((folder, _)) if is_url(text) => {
            // Without a slash after it, the host isn't complete
            if folder.ends_with('/') {
                return servers(text);
            }
            let folder = format!("{folder}/");
            in_time(move || complete_on_server(&folder)).unwrap_or_default()
        }
        _ => {
            let mut found = complete_file(text).unwrap_or_default();
            if !text.is_empty() && "binc://".starts_with(text) {
                found.extend(servers(text));
            }
            found
        }
    };
    found.retain(|place| place.starts_with(text));
    found.sort();
    found
}

fn servers(text: &str) -> Vec<String> {
    let mut servers = crate::tui::servers(&Logins::new());
    // As people write them
    for server in &mut servers {
        if server.starts_with("binc://") {
            *server = server.replace(":2525/", "/");
        }
    }
    servers.retain(|server| server.starts_with(text));
    servers
}

fn complete_on_server(folder: &str) -> Option<Vec<String>> {
    let entries = repo().list(folder).ok()?.into_iter();
    let entries = entries.map(|e| {
        let slash = if e.is_directory { "/" } else { "" };
        // The name as it is in an address
        let url = DocumentUrl::parse("binc://host/").ok()?;
        let name = DocumentUrl {
            path: e.name,
            ..url
        }
        .to_string();
        let name = name.rsplit('/').next()?;
        Some(format!("{folder}{name}{slash}"))
    });
    Some(entries.flatten().collect())
}

fn complete_file(text: &str) -> Option<Vec<String>> {
    let (folder, name) = match text.rsplit_once('/') {
        Some((folder, name)) => (format!("{folder}/"), name),
        None => (String::new(), text),
    };
    let path = match folder.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()?.join(rest),
        None if folder.is_empty() => ".".into(),
        None => folder.as_str().into(),
    };
    let entries = std::fs::read_dir(path).ok()?.flatten().filter_map(|e| {
        let file = e.file_name().into_string().ok()?;
        let is_folder = e.path().is_dir();
        let is_hidden = file.starts_with('.') && !name.starts_with('.');
        let slash = if is_folder { "/" } else { "" };
        (!is_hidden).then(|| format!("{folder}{file}{slash}"))
    });
    Some(entries.collect())
}

/// The nodes of a document. A file is only read, and not opened, so that nobody else has to wait for it.
fn read_nodes(document: &str) -> Option<NodeStore> {
    if is_url(document) {
        let document = document.to_string();
        return in_time(move || {
            let doc = repo().open(document).ok()?;
            doc.wait(LIMIT).ok()?;
            Some(doc.view().nodes().clone())
        });
    }
    let mut file = File::open(document).ok()?;
    if file.metadata().ok()?.len() > LARGEST_FILE {
        return None;
    }
    Some(Document::load(&mut file).ok()?.document.nodes)
}

fn complete_node(text: &str) -> Option<Vec<String>> {
    // Up to the last slash that isn't in a name
    let is_end = |(i, _): &(usize, &str)| !text[..*i].ends_with('\\');
    let hash = text.rfind('#')?;
    let end = text
        .rmatch_indices('/')
        .filter(|(i, _)| *i > hash)
        .find(is_end);
    let Some((end, _)) = end else {
        return text.ends_with('#').then(|| vec![format!("{text}/")]);
    };
    let address = Address::parse(&text[..=end]).ok()?;
    let nodes = read_nodes(&address.document)?;
    let parent = address.node.unwrap_or_else(NodeRef::default);
    let parent = nodes.get(parent.find(&nodes, &HashMap::new()).ok()?)?;
    // Two nodes with the same name can't be told apart by it, but what is in them can
    let mut seen = HashSet::new();
    let mut found = vec![];
    for child in parent.children.iter().filter_map(|id| nodes.get(*id)) {
        let Some(name) = child.get_name() else {
            continue;
        };
        let path = format!("{}/{}", &text[..end], escape_name(name));
        // With both, a shell doesn't go on to the next word, so that what is in the node can follow
        let inner = (!child.children.is_empty()).then(|| format!("{path}/"));
        for path in [Some(path), inner].into_iter().flatten() {
            if path.starts_with(text) && seen.insert(path.clone()) {
                found.push(path);
            }
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::node_id::NodeId;

    #[test]
    fn files_and_nodes() {
        let folder = std::env::temp_dir().join(format!("binc-completion-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        let path = folder.join("a b.binc");
        let doc = Repo::new().create();
        doc.transact(|tx| {
            for name in ["Soups", "Soups", "Salads", "a/b", "\x1b[31m"] {
                let node = tx.add_node("", NodeId::ROOT_NODE)?;
                tx.set_name(node, name)?;
            }
            let node = tx.add_node("", NodeId::new(3))?;
            tx.set_name(node, "Greek")
        })
        .unwrap();
        doc.save_as(&path).unwrap();
        // It is locked, which doesn't matter here
        let top = folder.to_str().unwrap();
        let complete = |text: &str| {
            let all = nodes(format!("{top}/{text}").as_ref());
            let all = all.iter().map(|c| c.get_value().to_str().unwrap());
            let all: Vec<_> = all.map(|t| t[top.len() + 1..].to_string()).collect();
            all
        };
        for (text, expected) in [
            ("", vec!["a b.binc", "inner/"]),
            ("a", vec!["a b.binc"]),
            ("a b.binc", vec!["a b.binc"]),
            ("a b.binc#", vec!["a b.binc#/"]),
            (
                "a b.binc#/S",
                vec!["a b.binc#/Soups", "a b.binc#/Salads", "a b.binc#/Salads/"],
            ),
            ("a b.binc#/a", vec!["a b.binc#/a\\/b"]),
            ("a b.binc#/a\\/", vec!["a b.binc#/a\\/b"]),
            ("a b.binc#/Salads/", vec!["a b.binc#/Salads/Greek"]),
            ("a b.binc#3/G", vec!["a b.binc#3/Greek"]),
            ("a b.binc#/x/", vec![]),
            ("missing/a", vec![]),
        ] {
            assert_eq!(complete(text), expected, "{text}");
        }
        // The one that would control the terminal isn't there
        assert_eq!(complete("a b.binc#/").len(), 4);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
