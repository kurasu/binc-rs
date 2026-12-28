//! Renaming, deleting and restoring documents and folders on a server (SP18)

use super::place::Place;
use super::{App, Event, Input, Problem};
use binc_view::moving::Target;

impl App {
    /// The open document, or what is selected in a folder, if it is on a server
    fn target(&mut self) -> Option<Target> {
        self.error = None;
        self.info = None;
        let target = match (&self.document, &self.folder) {
            (Some((_, tree)), _) => Target::open(tree.document()),
            (None, Some(folder)) if folder.place != Place::Home => {
                let item = folder.selected_item()?;
                match folder.place_of(item) {
                    Place::Server(url) => Some(Target::new(url, item.id())),
                    _ => None,
                }
            }
            _ => None,
        };
        if target.is_none() {
            self.error = Some("This only works for what is on a server".to_string());
        }
        target
    }

    pub(super) fn start_renaming(&mut self) {
        let Some(target) = self.target() else { return };
        self.input = Some(match target.is_deleted() {
            true => Input::Restore(target.path(), target),
            false => Input::Rename(target.name(), target),
        });
    }

    pub(super) fn start_restoring(&mut self) {
        let Some(target) = self.target() else { return };
        match target.can_restore() {
            true => self.input = Some(Input::Restore(target.path(), target)),
            false => self.error = Some("Nobody has deleted this".to_string()),
        }
    }

    pub(super) fn start_deleting(&mut self) {
        if let Some(target) = self.target() {
            self.input = Some(Input::Delete(target));
        }
    }

    pub(super) fn open_trash(&mut self) {
        let trash = self.folder.as_ref().and_then(|f| f.place.trash());
        match trash {
            Some(trash) => self.open_folder(trash, None),
            None => self.error = Some("Only servers have a trash here".to_string()),
        }
    }

    /// Give something the name or the path that was typed
    pub(super) fn move_to(&mut self, target: Target, typed: &str) {
        let to = match target.destination(typed) {
            Ok(Some(to)) => to,
            Ok(None) => return,
            Err(e) => return self.error = Some(e),
        };
        // It keeps the selection if it is still in the folder
        if let (Some(folder), None) = (&mut self.folder, &self.document) {
            folder.select_name(&Place::Server(to.clone()).name());
        }
        self.spawn(move |sources| {
            let place = Place::Server(to.clone());
            let result = target.move_to(&sources.repo, &to);
            Event::Moved(result.map_err(Problem::from).map(|result| {
                let path = place.parts()[1..].join(" › ");
                match result.problem {
                    None => format!("It is {path} now"),
                    Some(problem) => format!(
                        "It is {path} now, but the addresses of other documents in it are still the old ones: {problem}"
                    ),
                }
            }))
        });
    }

    pub(super) fn delete(&mut self, target: Target) {
        self.spawn(move |sources| {
            let result = target.delete(&sources.repo);
            let is_forever = target.is_deleted();
            Event::Moved(result.map_err(Problem::from).map(|()| match is_forever {
                true => format!("{} is gone", target.name()),
                false => format!("{} is in the trash. T shows it", target.name()),
            }))
        });
    }

    /// Something was moved or deleted here, or not
    pub(super) fn moved(&mut self, result: Result<String, Problem>) {
        match result {
            Ok(text) => self.info = Some(text),
            Err(problem) => self.error = Some(problem.text),
        }
        if let (Some(folder), None) = (&mut self.folder, &self.document) {
            folder.load_again();
            let place = folder.place.clone();
            self.load_folder(place);
        }
    }

    /// The open document may have another address now. Returns true if that one is remembered.
    pub(super) fn follow_document(&mut self) -> bool {
        let Some((place, tree)) = &mut self.document else {
            return false;
        };
        let Some(new) = tree.moved_from(place) else {
            return false;
        };
        let old = std::mem::replace(place, new.clone());
        // Its old address leads to the trash, and also to where it is once somebody has put it back
        if new.is_deleted() {
            return false;
        }
        self.spawn(move |sources| {
            _ = sources.recent.replace(&old, &new);
            Event::Listed(
                Place::Home,
                Place::Home.list(sources).map_err(Problem::from),
            )
        });
        true
    }
}
