//! Choosing files, which works differently in a browser: nothing can wait there, and a page only sees the contents
//! of a file, not where it is.

use crate::app::Application;
use binc_repo::Error;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

// Only in browsers does everything happen on one thread
#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Task = Box<dyn FnOnce(&mut Application) -> Result<(), Error> + Send>;
#[cfg(target_arch = "wasm32")]
pub(crate) type Task = Box<dyn FnOnce(&mut Application) -> Result<(), Error>>;

/// What has to be done with the application when something has finished that it did not wait for
pub(crate) struct Tasks {
    sender: Sender<Task>,
    receiver: Receiver<Task>,
}

/// Sends tasks to the application from elsewhere
pub(crate) struct Reporter {
    pub ctx: egui::Context,
    sender: Sender<Task>,
}

impl Reporter {
    pub fn send(&self, task: Task) {
        let _ = self.sender.send(task);
        self.ctx.request_repaint();
    }
}

impl Default for Tasks {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Tasks { sender, receiver }
    }
}

impl Tasks {
    pub fn finished(&self) -> Vec<Task> {
        self.receiver.try_iter().collect()
    }

    pub fn reporter(&self, ctx: &egui::Context) -> Reporter {
        Reporter {
            ctx: ctx.clone(),
            sender: self.sender.clone(),
        }
    }

    /// Do something in the background, and then something with the application
    #[cfg(target_arch = "wasm32")]
    pub fn spawn(&self, ctx: &egui::Context, work: impl Future<Output = Option<Task>> + 'static) {
        let reporter = self.reporter(ctx);
        wasm_bindgen_futures::spawn_local(async move {
            if let Some(task) = work.await {
                reporter.send(task);
            }
        });
    }
}

/// A file that the user has chosen
pub(crate) enum Picked {
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Path(PathBuf),
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Bytes(Vec<u8>),
}

/// Ask for a file, and then do something with it
pub(crate) fn pick(
    app: &mut Application,
    ctx: &egui::Context,
    kind: &str,
    extensions: &[&str],
    then: impl FnOnce(&mut Application, Picked) -> Result<(), Error> + 'static,
) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        let dialog = rfd::FileDialog::new().add_filter(kind, extensions);
        if let Some(path) = dialog.pick_file() {
            let result = then(app, Picked::Path(path));
            app.report(result, "The file can't be opened");
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let dialog = rfd::AsyncFileDialog::new().add_filter(kind, extensions);
        app.tasks.spawn(ctx, async move {
            let file = dialog.pick_file().await?;
            let bytes = file.read().await;
            let then = move |app: &mut Application| then(app, Picked::Bytes(bytes));
            Some(Box::new(then) as Task)
        });
    }
}

/// Let the user save the document to a new file. In a browser, that is a download.
pub(crate) fn save_as(app: &mut Application, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        let dialog = rfd::FileDialog::new().add_filter("BINC files", &["binc"]);
        if let Some(path) = dialog.save_file() {
            app.add_snapshot_to_save();
            let result = app.doc().save_as(path);
            app.report(result, "The document can't be saved");
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        app.add_snapshot_to_save();
        let Some(bytes) = app.report(app.doc().to_bytes(), "The document can't be saved") else {
            return;
        };
        let dialog = rfd::AsyncFileDialog::new().set_file_name("document.binc");
        app.tasks.spawn(ctx, async move {
            let result = dialog.save_file().await?.write(&bytes).await;
            Some(Box::new(move |_: &mut Application| Ok(result?)) as Task)
        });
    }
}
