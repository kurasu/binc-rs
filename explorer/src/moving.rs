//! Renaming, deleting and restoring documents and folders on a server (SP18)

use crate::app::Explorer;
use crate::browser::Wish;
use crate::overlays::{Input, Run};
use crate::places::Place;
use crate::reasons::of_error;
use crate::store::{Store, StoreEvent};
use binc_repo::{DocHandle, Error, Repo, TRASH};
use binc_view::moving::Target;
use gpui::{App, AppContext, Context, SharedString, Window};
use std::rc::Rc;

impl Store {
    /// The open document, if it is on a server
    fn target(&self) -> Option<Target> {
        Target::open(self.doc()?)
    }

    /// Ask the server for something. The folder at the side is read again afterwards.
    fn ask_server(
        &mut self,
        address: String,
        ask: impl FnOnce(&Repo) -> Result<Option<String>, Error> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let repo = self.services.repo.clone();
        let asking = cx.background_spawn(async move { ask(&repo) });
        // It goes on if another document is opened meanwhile
        cx.spawn(async move |this, cx| {
            let result = asking.await;
            let _ = this.update(cx, |store, cx| {
                match result {
                    Ok(None) => {}
                    Ok(Some(warning)) => store.tell(warning, cx),
                    Err(Error::LoginNeeded(_)) => {
                        store.tell("Log in to this server first, and try it again.", cx);
                    }
                    Err(e) => store.tell(of_error(&address, &e), cx),
                }
                cx.emit(StoreEvent::Moved);
                cx.notify();
            });
        })
        .detach();
    }

    /// Move something to the address that was typed, or put it back there
    pub fn move_on_server(
        &mut self,
        target: Target,
        typed: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(to) = target.destination(typed)? else {
            return Ok(());
        };
        let address = target.url.to_string();
        let ask = move |repo: &Repo| {
            let moved = target.move_to(repo, &to)?;
            Ok(moved.problem.map(|problem| {
                let name = target.name();
                format!(
                    "{name} was moved, but the addresses of other documents in it are still the old ones: {problem}"
                )
            }))
        };
        self.ask_server(address, ask, cx);
        Ok(())
    }

    pub fn delete(&mut self, target: Target, cx: &mut Context<Self>) {
        let address = target.url.to_string();
        self.ask_server(address, move |repo| target.delete(repo).map(|()| None), cx);
    }

    pub fn is_gone(&self) -> bool {
        self.doc().is_some_and(DocHandle::is_gone)
    }

    pub fn is_in_trash(&self) -> bool {
        self.doc().is_some_and(DocHandle::is_in_trash)
    }

    /// The document may have another address than this one, which is in the list of what was used last
    pub(crate) fn follow(&mut self, old: Option<Place>, cx: &mut Context<Self>) {
        let (Some(old @ Place::Server(_)), Some(new)) = (old, self.place()) else {
            return;
        };
        if old == new {
            return;
        }
        cx.emit(StoreEvent::Moved);
        // The old address leads to the trash as well, and to where it is once somebody has put it back
        if !new.is_deleted() {
            let recent = self.services.recent.clone();
            let change = move || recent.remove(&old).and_then(|()| recent.add(&new));
            cx.background_spawn(async move { change() }).detach();
        }
    }

    /// Give up the copy of a document that isn't on the server any more
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc() {
            doc.discard();
            self.close(cx);
        }
    }
}

impl Explorer {
    pub(crate) fn on_wish(&mut self, wish: &Wish, window: &mut Window, cx: &mut Context<Self>) {
        match wish {
            Wish::Open(place, in_other_window) => {
                self.open_place(place.clone(), *in_other_window, cx);
            }
            Wish::Move(target) => self.ask_where(target.clone(), window, cx),
            Wish::Delete(target) => self.ask_to_delete(target.clone(), window, cx),
        }
    }

    fn open_target(&mut self, cx: &mut Context<Self>) -> Option<Target> {
        self.finish_all(cx);
        let target = self.parts.store.read(cx).target();
        if target.is_none() {
            self.parts.store.update(cx, |store, cx| {
                store.tell("This is only for documents on a server.", cx);
            });
        }
        target
    }

    pub(crate) fn move_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.open_target(cx) {
            self.ask_where(target, window, cx);
        }
    }

    pub(crate) fn delete_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.open_target(cx) {
            self.ask_to_delete(target, window, cx);
        }
    }

    /// The trash of the server at the side, or of the open document
    pub(crate) fn show_trash(&mut self, cx: &mut Context<Self>) {
        let here = self.browser().read(cx).place().trash();
        let document = || self.parts.store.read(cx).place()?.trash();
        match here.or_else(document) {
            Some(trash) => self.show_folder(trash, cx),
            None => self.parts.store.update(cx, |store, cx| {
                store.tell("Only servers have a trash here.", cx);
            }),
        }
    }

    /// The dialog for renaming, moving and putting back
    pub(crate) fn ask_where(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.parts.store.clone();
        let name = target.name();
        let (title, action) = match target.can_restore() {
            true => (format!("Put “{name}” back"), "Put back"),
            false => (format!("Rename or move “{name}”"), "Move"),
        };
        let inputs = vec![Input::new("Path", target.path())];
        let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
            store.update(cx, |store, cx| {
                store.move_on_server(target.clone(), &texts[0], cx)
            })
        };
        let text = "The folder and the name on the server. Folders that aren't there are made. Whoever has it open keeps it \
                    open, and the old address still leads to it.";
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.dialog(title, text, inputs, action, accept, window, cx);
        });
    }

    pub(crate) fn ask_to_delete(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = target.name();
        let (title, text, answer) = match target.is_deleted() {
            true if target.url.path == TRASH => (
                format!("Empty the trash of {}?", target.url.host),
                "Everything in it is removed for good. Nobody can undo this.",
                "Empty the trash",
            ),
            true => (
                format!("Remove “{name}” for good?"),
                "Nobody can undo this.",
                "Remove for good",
            ),
            false => (
                format!("Put “{name}” into the trash?"),
                "It stays in the trash of the server, where everybody can open it and put it back.",
                "Put into the trash",
            ),
        };
        let store = self.parts.store.clone();
        let delete: Run = Rc::new(move |_, cx| {
            store.update(cx, |store, cx| store.delete(target.clone(), cx));
        });
        let answers = vec![
            (answer, delete),
            ("Cancel", Rc::new(|_: &mut Window, _: &mut App| {}) as Run),
        ];
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.ask(title, text, answers, window, cx);
        });
    }
}
