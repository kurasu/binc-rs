//! Who wants to hear about changes in directories (SP26)

use crate::message::{Details, Entry};
use crate::moves::is_below;
use crate::server::ConnectionId;
use std::collections::{BTreeMap, BTreeSet};

/// A connection, and the request id of its `Follow`
pub(crate) type FollowId = (ConnectionId, u64);

/// In milliseconds. Somebody who types changes a document many times in a second.
pub(crate) const INTERVAL: u64 = 1000;

/// A connection can't have more
pub(crate) const MAX_FOLLOWS: usize = 100;

pub(crate) struct Follow {
    /// The directory. An empty path is the top.
    pub path: String,
    /// Also what is in the directories there
    pub below: bool,
    pub details: Details,
    /// Directories that were moved away or removed. What is there now is new, and comes after them.
    gone: BTreeSet<String>,
    /// What may have changed. Only when the client is told, somebody looks at what it is now.
    changed: BTreeSet<String>,
    /// Directories that were moved here. Somebody has to find out what is in them.
    appeared: BTreeSet<String>,
    /// What was found in those
    found: Vec<Entry>,
    /// What somebody is making a list of. Nothing is sent before that.
    listing: Option<String>,
    /// That directory has gone since
    is_outdated: bool,
    /// When the client was told something
    last: Option<u64>,
}

/// What a client has to be told
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct News {
    /// First
    pub gone: BTreeSet<String>,
    /// What was in directories that appeared. The names are whole paths.
    pub found: Vec<Entry>,
    /// Last, as it is now
    pub changed: BTreeSet<String>,
}

impl Follow {
    fn new(path: String, below: bool, details: Details) -> Follow {
        Follow {
            path,
            below,
            details,
            gone: BTreeSet::new(),
            changed: BTreeSet::new(),
            appeared: BTreeSet::new(),
            found: vec![],
            listing: None,
            is_outdated: false,
            last: None,
        }
    }

    /// The path from the directory on. `None` if it is hidden there, such as the trash at the top, or not below it.
    fn inside<'a>(&self, path: &'a str) -> Option<&'a str> {
        let inside = match self.path.as_str() {
            "" => path,
            directory => path.strip_prefix(directory)?.strip_prefix('/')?,
        };
        let is_hidden = inside.split('/').any(|name| name.starts_with('.'));
        let is_wanted = self.below || !inside.contains('/');
        (!is_hidden && is_wanted).then_some(inside)
    }

    fn is_waiting(&self) -> bool {
        self.listing.is_none()
            && !(self.gone.is_empty()
                && self.changed.is_empty()
                && self.appeared.is_empty()
                && self.found.is_empty())
    }

    /// Whether enough time has passed. The clock can also be set back.
    fn is_due(&self, now: u64) -> bool {
        self.last
            .is_none_or(|last| now < last || now - last >= INTERVAL)
    }

    /// `is_known` tells whether the client may know that there was anything (SP27)
    fn set_gone(&mut self, path: &str, is_known: bool) {
        self.changed.retain(|p| !is_below(p, path));
        self.appeared.retain(|p| !is_below(p, path));
        self.found.retain(|e| !is_below(&e.name, path));
        self.is_outdated |= self.listing.as_ref().is_some_and(|l| is_below(l, path));
        if is_known {
            self.gone.insert(path.to_string());
        }
    }
}

#[derive(Default)]
pub(crate) struct Follows {
    all: BTreeMap<FollowId, Follow>,
    /// So that it doesn't matter for a change how many follow something else
    by_path: BTreeMap<String, BTreeSet<FollowId>>,
    waiting: BTreeSet<FollowId>,
}

impl Follows {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn get(&self, id: FollowId) -> Option<&Follow> {
        self.all.get(&id)
    }

    /// Start with a list of everything. Returns false if the connection has too many, or uses a request id again.
    pub fn add(&mut self, id: FollowId, path: &str, below: bool, details: Details) -> bool {
        let count = self.all.range((id.0, 0)..=(id.0, u64::MAX)).count();
        if count >= MAX_FOLLOWS || self.all.contains_key(&id) {
            return false;
        }
        let mut follow = Follow::new(path.to_string(), below, details);
        follow.listing = Some(path.to_string());
        self.all.insert(id, follow);
        self.by_path.entry(path.to_string()).or_default().insert(id);
        true
    }

    pub fn remove(&mut self, id: FollowId) {
        if let Some(follow) = self.all.remove(&id)
            && let Some(others) = self.by_path.get_mut(&follow.path)
        {
            others.remove(&id);
            if others.is_empty() {
                self.by_path.remove(&follow.path);
            }
        }
        self.waiting.remove(&id);
    }

    pub fn remove_all(&mut self, connection: ConnectionId) {
        let ids = self.all.range((connection, 0)..=(connection, u64::MAX));
        for id in ids.map(|(id, _)| *id).collect::<Vec<_>>() {
            self.remove(id);
        }
    }

    fn change(&mut self, ids: Vec<FollowId>, change: impl Fn(&mut Follow)) {
        for id in ids {
            let follow = self.all.get_mut(&id).expect("it was just found");
            change(follow);
            if follow.is_waiting() {
                self.waiting.insert(id);
            }
        }
    }

    /// Those who hear about something at a path, because they follow a directory above it. Nothing is above the top.
    pub fn above(&self, path: &str) -> Vec<FollowId> {
        let ends = path.match_indices('/').map(|(i, _)| i);
        let directories = std::iter::once("").chain(ends.map(|end| &path[..end]));
        let directories = directories.filter(|_| !path.is_empty());
        let found = directories.filter_map(|directory| self.by_path.get(directory));
        let found = found.flatten().copied();
        found
            .filter(|id| self.all[id].inside(path).is_some())
            .collect()
    }

    /// Those who follow a directory, or one below it
    pub fn inside(&self, path: &str) -> Vec<FollowId> {
        if path.is_empty() {
            return self.all.keys().copied().collect();
        }
        // Between the two, there can be names such as `a.b` for `a`
        let found = self.by_path.range(path.to_string()..);
        let found = found.take_while(|(p, _)| p.starts_with(path));
        let found = found.filter(|(p, _)| is_below(p, path));
        found.flat_map(|(_, ids)| ids).copied().collect()
    }

    /// Something was added, changed or removed. Only for a directory if nothing is in it.
    pub fn changed(&mut self, path: &str) {
        self.change(self.above(path), |f| _ = f.changed.insert(path.to_string()));
    }

    /// The same for one who follows
    pub fn changed_for(&mut self, id: FollowId, path: &str) {
        if self.all.contains_key(&id) {
            self.change(vec![id], |f| _ = f.changed.insert(path.to_string()));
        }
    }

    /// A directory isn't there any more, with everything in it. Only those hear of it for whom `is_known` is true.
    pub fn directory_gone(&mut self, path: &str, is_known: impl Fn(FollowId) -> bool) {
        for id in self.above(path) {
            self.gone_for(id, path, is_known(id));
        }
        for id in self.inside(path) {
            let path = self.all[&id].path.clone();
            self.gone_for(id, &path, is_known(id));
        }
    }

    /// The same for one who follows
    pub fn gone_for(&mut self, id: FollowId, path: &str, is_known: bool) {
        if self.all.contains_key(&id) {
            self.change(vec![id], |f| f.set_gone(path, is_known));
        }
    }

    /// A directory is there now, with everything in it
    pub fn directory_appeared(&mut self, path: &str) {
        self.change(self.above(path), |f| {
            f.changed.insert(path.to_string());
            if f.below {
                f.appeared.insert(path.to_string());
            }
        });
        self.change(self.inside(path), |f| {
            f.appeared.insert(f.path.clone());
        });
    }

    /// The next directory that somebody has to look into
    pub fn next_list(&mut self) -> Option<(FollowId, String)> {
        let id = self
            .waiting
            .iter()
            .find(|id| !self.all[id].appeared.is_empty())?;
        let id = *id;
        let follow = self.all.get_mut(&id)?;
        let path = follow.appeared.pop_first()?;
        follow.listing = Some(path.clone());
        follow.is_outdated = false;
        self.waiting.remove(&id);
        Some((id, path))
    }

    /// What was found, with whole paths. Returns false if nobody wants to know any more.
    pub fn listed(&mut self, id: FollowId, entries: Vec<Entry>) {
        if let Some(follow) = self.all.get_mut(&id) {
            follow.listing = None;
            if !follow.is_outdated {
                follow.found.extend(entries);
            }
            if follow.is_waiting() {
                self.waiting.insert(id);
            }
        }
    }

    /// Those who have to be told something now
    pub fn due(&self, now: u64) -> Vec<FollowId> {
        let waiting = self.waiting.iter().copied();
        let is_due = |id: &FollowId| {
            let follow = &self.all[id];
            follow.appeared.is_empty() && follow.is_due(now)
        };
        waiting.filter(is_due).collect()
    }

    /// When somebody has to be told something next
    pub fn next_time(&self, now: u64) -> Option<u64> {
        let times = self.waiting.iter().map(|id| {
            let follow = &self.all[id];
            let last = follow.last.filter(|_| !follow.is_due(now));
            last.map_or(now, |last| last + INTERVAL)
        });
        times.min()
    }

    pub fn take_news(&mut self, id: FollowId, now: u64) -> News {
        self.waiting.remove(&id);
        let Some(follow) = self.all.get_mut(&id) else {
            return News::default();
        };
        follow.last = Some(now);
        News {
            gone: std::mem::take(&mut follow.gone),
            found: std::mem::take(&mut follow.found),
            changed: std::mem::take(&mut follow.changed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn entry(path: &str) -> Entry {
        Entry {
            name: path.to_string(),
            ..Entry::default()
        }
    }

    fn start(follows: &mut Follows, id: FollowId, path: &str, below: bool) {
        assert!(follows.add(id, path, below, Details::NONE));
        follows.listed(id, vec![]);
    }

    #[test]
    fn who_hears_what() {
        let mut follows = Follows::default();
        let (top, deep, team, trash) = ((1, 1), (1, 2), (1, 3), (1, 4));
        start(&mut follows, top, "", false);
        start(&mut follows, deep, "", true);
        start(&mut follows, team, "team", true);
        start(&mut follows, trash, ".trash", true);
        for (path, expected) in [
            ("a.binc", vec![top, deep]),
            ("team", vec![top, deep]),
            ("team/a.binc", vec![deep, team]),
            ("teams/a.binc", vec![deep]),
            ("team/x/y/a.binc", vec![deep, team]),
            ("team/.x/a.binc", vec![]),
            (".trash/1/team/a.binc", vec![trash]),
        ] {
            follows.changed(path);
            assert_eq!(follows.due(0), expected, "{path}");
            for id in expected {
                let news = follows.take_news(id, 0);
                assert_eq!(news.changed, set(&[path]));
            }
            // So that the next one is due at once
            follows.all.values_mut().for_each(|f| f.last = None);
        }
        follows.remove_all(1);
        assert!(follows.is_empty() && follows.by_path.is_empty());
    }

    #[test]
    fn directories() {
        let mut follows = Follows::default();
        let (deep, flat, inner) = ((1, 1), (1, 2), (2, 1));
        start(&mut follows, deep, "", true);
        start(&mut follows, flat, "", false);
        start(&mut follows, inner, "a/b", false);
        // What happened there before doesn't matter any more
        follows.changed("a/x.binc");
        follows.directory_gone("a", |_| true);
        follows.changed("a/new.binc");
        follows.directory_appeared("c");
        assert_eq!(follows.next_list(), Some((deep, "c".to_string())));
        assert_eq!(follows.next_list(), None);
        assert_eq!(follows.due(0), [flat, inner]);
        follows.listed(deep, vec![entry("c/x.binc")]);
        let news = follows.take_news(deep, 0);
        assert_eq!(
            news,
            News {
                gone: set(&["a"]),
                found: vec![entry("c/x.binc")],
                changed: set(&["a/new.binc", "c"]),
            }
        );
        let news = follows.take_news(flat, 0);
        assert_eq!((news.gone, news.changed), (set(&["a"]), set(&["c"])));
        assert_eq!(follows.take_news(inner, 0).gone, set(&["a/b"]));

        // It goes while somebody makes a list of it
        follows.directory_appeared("a");
        assert_eq!(follows.next_list(), Some((deep, "a".to_string())));
        assert_eq!(follows.next_list(), Some((inner, "a/b".to_string())));
        follows.directory_gone("a", |_| true);
        follows.listed(deep, vec![entry("a/x")]);
        follows.listed(inner, vec![entry("a/b/x")]);
        for (id, path) in [(deep, "a"), (inner, "a/b")] {
            let news = follows.take_news(id, 0);
            assert_eq!((news.gone, news.found), (set(&[path]), vec![]));
            assert!(news.changed.is_empty());
        }
    }

    #[test]
    fn not_too_often() {
        let mut follows = Follows::default();
        let id = (1, 1);
        assert!(follows.add(id, "", true, Details::NONE));
        // Not before the first list
        follows.changed("a");
        assert_eq!((follows.due(0), follows.next_time(0)), (vec![], None));
        follows.listed(id, vec![]);
        assert_eq!(follows.next_time(5000), Some(5000));
        assert_eq!(follows.take_news(id, 5000).changed, set(&["a"]));
        assert_eq!(follows.next_time(5000), None);
        follows.changed("a");
        follows.changed("b");
        follows.changed("a");
        assert_eq!(
            (follows.due(5999), follows.next_time(5999)),
            (vec![], Some(6000))
        );
        assert_eq!(follows.due(6000), [id]);
        // The clock was set back
        assert_eq!(follows.due(4000), [id]);
        assert_eq!(follows.take_news(id, 6000).changed, set(&["a", "b"]));

        assert!(!follows.add(id, "x", true, Details::NONE));
        for request in 2..=MAX_FOLLOWS as u64 {
            assert!(follows.add((1, request), "", true, Details::NONE));
        }
        assert!(!follows.add((1, 1000), "", true, Details::NONE));
        assert!(follows.add((2, 1), "", true, Details::NONE));
    }
}
