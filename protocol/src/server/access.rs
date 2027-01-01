//! Who may do what (SP27). Whatever comes from a client or goes to one has to ask here first.

use super::{Channel, Server, Storage, error};
use crate::follow::FollowId;
use crate::message::{Details, Entry, ErrorCode, RemoteError, ServerMessage};
use crate::moves::{TRASH, is_below, is_in_trash};
use crate::rights::{Nearest, Person, Right, Rights, folder_of};
use crate::server::ConnectionId;
use binc::document::Document;
use binc::error::Problem;
use std::collections::BTreeMap;

/// Something in the trash can come from a folder that is there as well, and so on
const MAX_STEPS: usize = 10;

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// All directories above a path, except for the top
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    let ends = path.rmatch_indices('/').map(|(i, _)| i);
    ends.map(|end| &path[..end])
}

/// For each directory in the trash, where the thing in it was, and the number of the move
pub(super) type DeletedItems = BTreeMap<String, (String, u64)>;

/// The document as it is stored, as rights. If it isn't clear what it says, nobody may do anything.
fn read_rights(path: &str, storage: &mut impl Storage) -> Rights {
    let result = storage.read(path).map_err(|e| e.to_string());
    let result = result.and_then(|data| {
        let loaded = Document::load(&mut data.as_slice()).map_err(|e| e.to_string())?;
        match loaded.problem {
            None | Some(Problem::Torn) => Rights::parse(&loaded.document),
            Some(problem) => Err(problem.to_string()),
        }
    });
    result.unwrap_or_else(|e| {
        log::error!("nobody may use the folder of {path}, because it can't be read: {e}");
        Rights::default()
    })
}

/// What those who follow directories knew before something changed
pub(super) struct Views {
    /// Who knew that there is something at a path
    known: Vec<(String, BTreeMap<FollowId, bool>)>,
}

impl<S: Storage> Server<S> {
    /// Read all documents with rights
    pub(super) fn load_rights(&mut self) {
        for path in self.storage.rights() {
            let rights = read_rights(&path, &mut self.storage);
            self.rights.insert(&path, rights);
        }
        if self.rights.is_used && !self.storage.had_rights() {
            self.note_rights();
        }
        self.rights.is_used |= self.storage.had_rights();
        let deleted = self.storage.moves().deletions();
        let deleted = deleted.map(|(d, item, number)| (d.to_string(), (item.to_string(), number)));
        self.deleted = deleted.collect();
    }

    /// Nobody knows what is stored after an error of the disk
    pub(super) fn load_rights_again(&mut self) {
        for path in self.rights.all() {
            let rights = read_rights(&path, &mut self.storage);
            self.rights.insert(&path, rights);
        }
    }

    fn note_rights(&mut self) {
        if let Err(e) = self.storage.note_rights() {
            log::warn!("can't remember that this server has rights: {e}");
        }
    }

    pub(super) fn person(&self, connection: ConnectionId) -> Person {
        let person = self.connections.get(&connection);
        person.and_then(|c| c.person.clone()).unwrap_or_default()
    }

    fn exists(&mut self, path: &str) -> bool {
        matches!(self.storage.find(path, Details::NONE), Ok(Some(_)))
    }

    /// The rights that count for a path. In the trash, these are the ones of the place where something was.
    fn nearest(&mut self, path: &str) -> Nearest {
        if !self.rights.is_used || !is_in_trash(path) {
            return self.rights.nearest(path);
        }
        let mut path = path.to_string();
        for _ in 0..MAX_STEPS {
            if !is_in_trash(&path) {
                return self.rights.nearest(&path);
            }
            let Some(rest) = path.strip_prefix(TRASH).and_then(|p| p.strip_prefix('/')) else {
                return Nearest::Unknown;
            };
            let end = rest.find('/').unwrap_or(rest.len());
            let directory = path[..TRASH.len() + 1 + end].to_string();
            let deleted = self.deleted.get(&directory).cloned();
            if let Some((item, _)) = &deleted {
                let item = format!("{directory}/{item}");
                if is_below(&item, &path) {
                    // One of the directories that the trash itself needs
                    path = item;
                }
            }
            if let Some(found) = self.rights.nearest_path(&path)
                && is_below(found, &directory)
            {
                return self.rights.nearest(&path);
            }
            let Some((item, number)) = deleted else {
                return Nearest::Unknown;
            };
            let folder = parent(&item);
            if folder.is_empty() {
                return self.rights.nearest("");
            }
            // The folder itself, and not another one that has the same name now
            match self.storage.moves().follow(folder, number) {
                Some(place) if self.exists(&place) => path = place,
                _ => return Nearest::Unknown,
            }
        }
        Nearest::Unknown
    }

    /// What somebody may do with something. Documents with rights can only be read by those who may not manage.
    pub(super) fn right_of(&mut self, person: &Person, path: &str) -> Right {
        let nearest = self.nearest(path);
        let right = self.rights.right(person, &nearest, self.storage.people());
        match right {
            Right::Write if folder_of(path).is_some() => Right::Read,
            right => right,
        }
    }

    /// Whether somebody may know that there is a directory: they may read it, or something in it that has other rights
    pub(super) fn can_see(&mut self, person: &Person, directory: &str) -> bool {
        directory.is_empty()
            || directory == TRASH
            || self.right_of(person, directory) >= Right::Read
            || self.may_below(person, directory, |right| right >= Right::Read)
    }

    /// Whether any of the rights in the directories there is like that
    fn may_below(
        &self,
        person: &Person,
        directory: &str,
        is_wanted: impl Fn(Right) -> bool,
    ) -> bool {
        let below = self.rights.below(directory);
        let mut below = below.iter().filter_map(|path| self.rights.get(path));
        below.any(|rights| {
            let rights = Nearest::Rights(rights.clone());
            is_wanted(self.rights.right(person, &rights, self.storage.people()))
        })
    }

    /// Fails if somebody may not do something with what is at a path, and everything below it. Call it when it is clear that there is
    /// something.
    pub(super) fn check_right(
        &mut self,
        person: &Person,
        path: &str,
        need: Right,
    ) -> Result<(), RemoteError> {
        if self.right_of(person, path) < need {
            return Err(no_right("you may not change this"));
        }
        if self.may_below(person, path, |right| right < need) {
            return Err(no_right(
                "there is something in this folder that you may not change",
            ));
        }
        Ok(())
    }

    /// Whether somebody may remove something in the trash for good. As long as nobody has set any rights, everybody can.
    pub(super) fn check_removal(&mut self, person: &Person, path: &str) -> Result<(), RemoteError> {
        let rights = &self.rights;
        let is_open = !rights.has_managers() && rights.config.default >= Right::Write;
        if rights.is_manager(person) || (is_open && !rights.is_used) {
            return Ok(());
        }
        if path == TRASH {
            return Err(no_right("you may not empty the trash"));
        }
        if is_open && self.nearest(path) == Nearest::Nothing && self.rights.below(path).is_empty() {
            return Ok(());
        }
        self.check_right(person, path, Right::Manage)
    }

    /// Whether somebody may make something at a path, or move it there
    pub(super) fn check_new_place(
        &mut self,
        person: &Person,
        path: &str,
    ) -> Result<(), RemoteError> {
        let Some(folder) = folder_of(path) else {
            return match self.right_of(person, path) >= Right::Write {
                true => Ok(()),
                false => Err(no_right("you may not add anything here")),
            };
        };
        // A folder that isn't there yet belongs to whoever makes it
        let (place, need) = match folder.is_empty() || self.exists(folder) {
            true => (folder, Right::Manage),
            false => (parent(folder), Right::Write),
        };
        match self.right_of(person, place) >= need {
            true => Ok(()),
            false => Err(no_right("you may not decide who can use this folder")),
        }
    }

    /// Leave out what somebody may not know about. `directory` is where the names start.
    pub(super) fn leave_out(&mut self, person: &Person, directory: &str, entries: &mut Vec<Entry>) {
        if self.rights.is_manager(person)
            || (!self.rights.is_used && self.rights.config.default >= Right::Read)
        {
            return;
        }
        // Most are in the same directories
        let mut known = BTreeMap::new();
        entries.retain(|entry| {
            let path = match directory {
                "" => entry.name.clone(),
                directory => format!("{directory}/{}", entry.name),
            };
            self.is_visible(person, &path, entry.is_directory, &mut known)
        });
    }

    /// `known` has the directories in which this person may read documents
    pub(super) fn is_visible(
        &mut self,
        person: &Person,
        path: &str,
        is_directory: bool,
        known: &mut BTreeMap<String, bool>,
    ) -> bool {
        // In the trash, documents in the same directory may have been deleted in different ones
        if is_directory || is_in_trash(path) {
            return self.can_see(person, path);
        }
        let directory = parent(path);
        if let Some(can_read) = known.get(directory) {
            return *can_read;
        }
        let can_read = self.right_of(person, path) >= Right::Read;
        known.insert(directory.to_string(), can_read);
        can_read
    }

    /// Tell a client when it may do something else with its documents than before. Those that it may not read any more are closed.
    pub(super) fn check_channels(&mut self) {
        let mut channels = vec![];
        for (connection, state) in &self.connections {
            let all = state.channels.iter();
            channels.extend(all.map(|(number, c)| (*connection, *number, c.clone())));
        }
        for (connection, number, channel) in channels {
            self.check_channel(connection, number, &channel);
        }
    }

    /// Returns false if it was closed
    pub(super) fn check_channel(
        &mut self,
        connection: ConnectionId,
        channel: u64,
        known: &Channel,
    ) -> bool {
        let person = self.person(connection);
        let right = self.right_of(&person, &known.path);
        if right == known.right {
            return true;
        }
        self.send(connection, 0, ServerMessage::May { channel, right });
        let state = self.connections.get_mut(&connection);
        let channels = state.map(|state| &mut state.channels);
        if right == Right::None {
            channels.map(|c| c.remove(&channel));
            self.unfollow(connection, channel, &known.path);
            return false;
        }
        if let Some(found) = channels.and_then(|c| c.get_mut(&channel)) {
            found.right = right;
        }
        true
    }

    /// Remember who knows what, before something changes at these paths. Hand it to `directory_gone` and `update_views`.
    pub(super) fn views(&mut self, paths: &[&str]) -> Views {
        let mut views = Views { known: vec![] };
        if self.follows.is_empty() {
            return views;
        }
        for path in paths {
            // Otherwise somebody could find out that something will be there which they may not read
            let exists = path.is_empty() || self.exists(path);
            let mut known = BTreeMap::new();
            for id in self.follows.above(path) {
                known.insert(id, exists && self.knows(id, path));
            }
            for id in self.follows.inside(path) {
                let directory = self.follows.get(id).map(|f| f.path.clone());
                let knows = self.knows(id, &directory.unwrap_or_default());
                known.insert(id, exists && knows);
            }
            views.known.push((path.to_string(), known));
            for directory in ancestors(path) {
                let above = self.follows.above(directory).into_iter();
                let known = above.map(|id| (id, self.knows(id, directory)));
                let known = known.collect();
                views.known.push((directory.to_string(), known));
            }
        }
        views
    }

    fn knows(&mut self, follow: FollowId, path: &str) -> bool {
        let person = self.person(follow.0);
        self.can_see(&person, path)
    }

    /// Tell everybody about the directories above a change that they see only now, or not any more
    pub(super) fn update_views(&mut self, views: &Views, paths: &[&str]) {
        for (path, known) in &views.known {
            if paths.contains(&path.as_str()) {
                continue;
            }
            for (id, was_known) in known {
                match (*was_known, self.knows(*id, path)) {
                    (true, false) => self.follows.gone_for(*id, path, true),
                    (false, true) => self.follows.changed_for(*id, path),
                    _ => {}
                }
            }
        }
    }

    /// The documents with the rights for these folders are others than before. Tell everybody what that means for them.
    pub(super) fn folders_changed(&mut self, views: &Views, folders: &[&str]) {
        for folder in folders {
            self.follows
                .directory_gone(folder, |id| views.knew(folder, id));
            self.follows.directory_appeared(folder);
        }
        self.update_views(views, folders);
        self.rights_changed();
    }

    /// Everything that depends on rights elsewhere
    pub(super) fn rights_changed(&mut self) {
        if !self.rights.is_used {
            return;
        }
        // What is in the trash has the rights of where it was
        self.follows.directory_gone(TRASH, |_| true);
        self.follows.directory_appeared(TRASH);
        self.check_channels();
    }

    /// Check a document that has rights, before anybody hears of it
    pub(super) fn check_rights(&self, path: &str, document: &Document) -> Result<Rights, String> {
        let nothing = Rights::default();
        let old = self.rights.get(path).map_or(&nothing, |rights| rights);
        Rights::check(document, old, self.storage.people())
    }

    /// There will be a document with rights
    pub(super) fn use_rights(&mut self) {
        if !self.rights.is_used {
            self.rights.is_used = true;
            self.note_rights();
        }
    }
}

impl Views {
    pub fn knew(&self, path: &str, id: FollowId) -> bool {
        let mut found = self.known.iter().filter(|(p, _)| p == path);
        found.any(|(_, known)| known.get(&id).is_some_and(|k| *k))
    }
}

pub(super) fn no_right(text: &str) -> RemoteError {
    error(ErrorCode::NoRight, text)
}
