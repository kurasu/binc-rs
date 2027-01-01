use std::sync::mpsc::{Receiver, Sender, channel};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The document has changed, through any handle or by others
    Changed,
    Saved,
    /// The server didn't accept a change, so it is undone. The user should be told.
    Rejected {
        reason: String,
    },
    /// There are changes of which nobody can tell whether the server has them. The user has to decide, see
    /// `DocHandle::unclear`.
    Unclear,
    /// Someone else opened or closed the document, or selected something else, see `DocHandle::people`
    People,
    /// The status of the server has changed, see `DocHandle::location`
    Status,
    /// The document has another address now, see `DocHandle::location`. Somebody has renamed, moved or deleted it, see
    /// `DocHandle::is_in_trash`. Nothing else has changed.
    Moved,
    /// This person may do something else with the document than before, see `DocHandle::right`
    Right,
}

type Callback = Box<dyn FnMut() + Send>;

#[derive(Default)]
pub(crate) struct Subscribers {
    senders: Vec<Sender<Event>>,
    callbacks: Vec<Callback>,
}

impl Subscribers {
    pub fn subscribe(&mut self) -> Receiver<Event> {
        let (sender, receiver) = channel();
        self.senders.push(sender);
        receiver
    }

    pub fn add_callback(&mut self, callback: Callback) {
        self.callbacks.push(callback);
    }

    pub fn send(&mut self, event: &Event) {
        self.senders.retain(|s| s.send(event.clone()).is_ok());
        self.callbacks.iter_mut().for_each(|callback| callback());
    }
}
