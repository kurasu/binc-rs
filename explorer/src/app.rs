//! The windows of the program, and all commands

use crate::browser::Browser;
use crate::calendar;
use crate::field::{Field, FieldEvent, bind};
use crate::frame::{self, Frame, Request};
use crate::history::History;
use crate::icons::Icon;
use crate::inspector::Inspector;
use crate::overlays::{Choice, Input, Overlays, Parts, Run};
use crate::places::Place;
use crate::services::Services;
use crate::store::{ONLY_FOR_READING, Store, StoreEvent};
use crate::table;
use crate::theme::Theme;
use crate::tree::{self, Tree};
use crate::widgets::{
    Marked, enabled_if, field_box, icon, icon_button, switched, text_button, tooltip,
};
use crate::{field, overlays};
use binc::node_id::NodeId;
use binc_repo::{Location, ServerStatus};
use binc_view::search::Query;
use gpui::{
    Action, AnyElement, App, AsyncApp, Bounds, ClipboardItem, Context, Div, DragMoveEvent, Empty,
    Entity, FocusHandle, Focusable, Menu, MenuItem, MouseButton, MouseDownEvent, MouseMoveEvent,
    PathPromptOptions, SharedString, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowHandle, WindowOptions, actions, div, prelude::*, px, size,
};
use std::rc::Rc;

actions!(
    explorer,
    [
        NewDocument,
        NewWindow,
        OpenFile,
        Connect,
        Upload,
        MoveDocument,
        DeleteDocument,
        ShowTrash,
        Save,
        SaveAs,
        Import,
        LogOut,
        CloseWindow,
        Quit,
        Undo,
        Redo,
        AddSnapshot,
        WriteComment,
        Find,
        FindNext,
        FindPrevious,
        ShowPlaces,
        ShowHistory,
        ShowColumns,
        ShowValues,
        SwitchColors,
        ShowCommands,
        GoToTree,
    ]
);

struct Command {
    menu: &'static str,
    name: &'static str,
    keys: &'static str,
    action: fn() -> Box<dyn Action>,
}

macro_rules! commands {
    ($($menu:literal, $name:literal, $keys:literal, $action:expr;)*) => {
        /// Everything that can be done with a key or from the menus. The list of commands shows all of them, so it is also
        /// the help.
        const COMMANDS: &[Command] = &[$(Command {
            menu: $menu,
            name: $name,
            keys: $keys,
            action: || Box::new($action),
        }),*];
    };
}

commands! {
    "File", "New document", "secondary-n", NewDocument;
    "File", "New window", "secondary-shift-n", NewWindow;
    "File", "Open…", "secondary-o", OpenFile;
    "File", "Connect to a server…", "secondary-k", Connect;
    "File", "Upload to a server…", "", Upload;
    "File", "Rename or move on the server…", "", MoveDocument;
    "File", "Put into the trash of the server…", "", DeleteDocument;
    "File", "Save", "secondary-s", Save;
    "File", "Save as…", "secondary-shift-s", SaveAs;
    "File", "Import XML…", "", Import;
    "File", "Log out", "", LogOut;
    "File", "Close window", "secondary-w", CloseWindow;
    "Edit", "Undo", "secondary-z", Undo;
    "Edit", "Redo", "secondary-shift-z", Redo;
    "Edit", "Add node after", "", tree::AddNode;
    "Edit", "Add node inside", "", tree::AddNodeInside;
    "Edit", "Rename node", "", tree::Rename;
    "Edit", "Remove node", "", tree::RemoveNode;
    "Edit", "Move node up", "", tree::MoveUp;
    "Edit", "Move node down", "", tree::MoveDown;
    "Edit", "Move node into the one above", "", tree::MoveIn;
    "Edit", "Move node out", "", tree::MoveOut;
    "Edit", "Write a comment", "secondary-shift-m", WriteComment;
    "Edit", "Add snapshot…", "secondary-shift-k", AddSnapshot;
    "View", "Find", "secondary-f", Find;
    "View", "Find next", "secondary-g", FindNext;
    "View", "Find previous", "secondary-shift-g", FindPrevious;
    "View", "Folders and servers", "secondary-1", ShowPlaces;
    "View", "Trash of the server", "", ShowTrash;
    "View", "History", "secondary-2", ShowHistory;
    "View", "Tree or columns", "secondary-3", ShowColumns;
    "View", "Form or all values", "secondary-4", ShowValues;
    "View", "Go to the tree", "secondary-0", GoToTree;
    "View", "Expand all", "", tree::ExpandAll;
    "View", "Collapse all", "", tree::CollapseAll;
    "View", "Light or dark", "", SwitchColors;
    "View", "All commands", "secondary-shift-p", ShowCommands;
}

/// Once for the program
pub fn init(services: Services, cx: &mut App) {
    cx.set_global(services);
    cx.set_global(Theme::for_window(cx.window_appearance()));
    let mut keys = field::key_bindings(cx);
    keys.extend(overlays::key_bindings(cx));
    keys.extend(tree::key_bindings(cx));
    keys.extend(table::key_bindings(cx));
    keys.extend(calendar::key_bindings(cx));
    for command in COMMANDS.iter().filter(|c| !c.keys.is_empty()) {
        let action = (command.action)();
        let context =
            Some("Explorer").map(|c| gpui::KeyBindingContextPredicate::parse(c).expect(c).into());
        let binding = gpui::KeyBinding::load(command.keys, action, context, false, None, cx);
        keys.push(binding.expect(command.keys));
    }
    keys.push(bind("secondary-y", Redo, Some("Explorer"), cx));
    keys.push(bind("secondary-q", Quit, None, cx));
    cx.bind_keys(keys);
    let menu = |name: &'static str| {
        let commands = COMMANDS.iter().filter(move |c| c.menu == name);
        let items = commands.map(|c| MenuItem::Action {
            name: c.name.into(),
            action: (c.action)(),
            os_action: None,
            checked: false,
            disabled: false,
        });
        Menu::new(name).items(items)
    };
    let first = Menu::new("Binc Explorer").items([MenuItem::action("Quit", Quit)]);
    cx.set_menus(vec![first, menu("File"), menu("Edit"), menu("View")]);
    cx.on_action(|_: &Quit, cx| quit(cx));
    // Without any window
    cx.on_action(|_: &NewWindow, cx| open_window(cx, |_, _| {}));
}

/// Ask about changes that would be lost first, one window after the other
fn quit(cx: &mut App) {
    for window in explorers(cx) {
        let is_asked = window.update(cx, |this, window, cx| {
            let may_close = this.may_close(window, cx);
            if !may_close {
                window.activate_window();
            }
            !may_close
        });
        if is_asked.unwrap_or(false) {
            return;
        }
    }
    cx.quit();
}

fn explorers(cx: &App) -> Vec<WindowHandle<Explorer>> {
    let windows = cx.windows().into_iter();
    windows.filter_map(|w| w.downcast::<Explorer>()).collect()
}

/// Opens a window, and does something in it once it is there
pub fn open_window(
    cx: &mut App,
    start: impl FnOnce(&mut Explorer, &mut Context<Explorer>) + 'static,
) {
    let bounds = Bounds::centered(None, size(px(1180.), px(780.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(640.), px(400.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Binc Explorer".into()),
            ..Default::default()
        }),
        window_decorations: frame::wanted(),
        ..Default::default()
    };
    let window = cx.open_window(options, |window, cx| {
        cx.new(|cx| {
            let mut explorer = Explorer::new(window, cx);
            start(&mut explorer, cx);
            explorer
        })
    });
    window.detach_and_log_err(cx);
}

/// Show a document, and a node in it. A window that has it already comes to the front.
pub fn show(place: Place, node: Option<NodeId>, cx: &mut App) {
    // The window that asks for this may be in use now. `defer` would do nothing while the program starts.
    let showing = async move |cx: &mut AsyncApp| cx.update(|cx| show_now(place, node, cx));
    cx.spawn(showing).detach();
}

fn show_now(place: Place, node: Option<NodeId>, cx: &mut App) {
    let windows = explorers(cx);
    let has_it = |w: &&WindowHandle<Explorer>| {
        let store = w.read(cx).ok().map(|e| e.parts.store.read(cx));
        store.is_some_and(|s| s.place().as_ref() == Some(&place))
    };
    if let Some(window) = windows.iter().find(has_it).copied() {
        let _ = window.update(cx, |this, window, cx| {
            window.activate_window();
            if let Some(node) = node {
                this.parts
                    .store
                    .update(cx, |store, cx| store.select(node, cx));
            }
        });
        return;
    }
    let is_unused = |w: &WindowHandle<Explorer>| {
        let explorer = w.read(cx).ok();
        explorer.is_some_and(|e| e.parts.store.read(cx).is_unused())
    };
    let open = move |this: &mut Explorer, cx: &mut Context<Explorer>| {
        this.change(cx, |store, cx| store.open(place, node, cx));
    };
    match windows.into_iter().find(is_unused) {
        Some(window) => _ = window.update(cx, |this, _, cx| open(this, cx)),
        None => open_window(cx, open),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Places,
    History,
}

/// One window
pub struct Explorer {
    pub parts: Parts,
    tree: Entity<Tree>,
    inspector: Entity<Inspector>,
    browser: Entity<Browser>,
    history: Option<Entity<History>>,
    search: Entity<Field>,
    /// For the keys while no part of the window has the cursor
    focus_handle: FocusHandle,
    side: Option<Side>,
    side_width: f32,
    inspector_width: f32,
    /// What the user has chosen, instead of what the system has
    is_dark: Option<bool>,
    /// The mouse is down on the toolbar, and moves the window next
    moves_window: bool,
    _subscriptions: Vec<Subscription>,
}

/// The line between two parts of the window that is being moved
#[derive(Clone, Copy, PartialEq, Eq)]
enum Border {
    Side,
    Inspector,
}

impl Render for Border {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Explorer {
        let services = cx.global::<Services>().clone();
        let parts = Parts {
            store: cx.new(|_| Store::new(services)),
            overlays: cx.new(Overlays::new),
        };
        let tree = cx.new(|cx| Tree::new(parts.clone(), cx));
        let inspector = cx.new(|cx| Inspector::new(parts.clone(), window, cx));
        let browser = cx.new(|cx| Browser::new(parts.clone(), cx));
        let search = cx.new(|cx| Field::new("Find", window, cx));
        let subscriptions = vec![
            cx.observe_in(&parts.store, window, |this, store, window, cx| {
                let store = store.read(cx);
                window.set_window_title(&store.title());
                window.set_window_edited(store.has_unsaved_changes());
                if this.side == Some(Side::History) && store.doc().is_none() {
                    this.side = None;
                }
                cx.notify();
            }),
            cx.subscribe_in(&parts.store, window, |this, _, event, window, cx| {
                if let StoreEvent::Opened = event {
                    this.tree.focus_handle(cx).focus(window, cx);
                }
            }),
            cx.observe(&parts.overlays, |_, _, cx| cx.notify()),
            cx.subscribe_in(&browser, window, |this, _, wish, window, cx| {
                this.on_wish(wish, window, cx);
            }),
            cx.subscribe_in(
                &search,
                window,
                |this, field, event, window, cx| match event {
                    FieldEvent::Changed => {
                        let text = field.read(cx).text().clone();
                        this.parts
                            .store
                            .update(cx, |store, cx| store.search(&text, cx));
                    }
                    FieldEvent::Finished => this.find(1, cx),
                    FieldEvent::Escaped => {
                        field.update(cx, |field, cx| field.set_text("", cx));
                        this.parts
                            .store
                            .update(cx, |store, cx| store.search("", cx));
                        this.tree.focus_handle(cx).focus(window, cx);
                    }
                    FieldEvent::Left => {}
                },
            ),
            cx.on_focus_lost(window, |this, window, cx| {
                match this.store(cx).doc().is_some() {
                    true => this.tree.focus_handle(cx).focus(window, cx),
                    false => this.focus_handle.focus(window, cx),
                }
            }),
            cx.observe_button_layout_changed(window, |_, _, cx| cx.notify()),
            cx.observe_window_appearance(window, |this, window, cx| {
                if this.is_dark.is_none() {
                    cx.set_global(Theme::for_window(window.appearance()));
                    cx.refresh_windows();
                }
            }),
        ];
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let may_close = this.update(cx, |this, cx| this.may_close(window, cx));
            may_close.unwrap_or(true)
        });
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Explorer {
            parts,
            tree,
            inspector,
            browser,
            history: None,
            search,
            focus_handle,
            side: Some(Side::Places),
            side_width: 270.,
            inspector_width: 420.,
            is_dark: None,
            moves_window: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn tree(&self) -> &Entity<Tree> {
        &self.tree
    }

    pub fn inspector(&self) -> &Entity<Inspector> {
        &self.inspector
    }

    pub(crate) fn browser(&self) -> &Entity<Browser> {
        &self.browser
    }

    fn store<'a>(&self, cx: &'a App) -> &'a Store {
        self.parts.store.read(cx)
    }

    fn change(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Store, &mut Context<Store>)) {
        self.parts.store.update(cx, change);
    }

    /// Text that was typed but not stored, before anything happens that would lose it
    pub(crate) fn finish_all(&self, cx: &mut Context<Self>) {
        self.inspector.update(cx, |i, cx| i.finish_all(cx));
    }

    // Documents

    pub(crate) fn open_place(
        &mut self,
        place: Place,
        in_other_window: bool,
        cx: &mut Context<Self>,
    ) {
        self.finish_all(cx);
        let is_open = self.store(cx).place().as_ref() == Some(&place);
        if in_other_window || is_open || self.store(cx).would_lose_changes() {
            show(place, None, cx);
        } else {
            self.change(cx, |store, cx| store.open(place, None, cx));
        }
    }

    /// Ask if changes would be lost, and return false until that is decided
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.finish_all(cx);
        if !self.store(cx).would_lose_changes() {
            return true;
        }
        let title = format!("Save the changes in “{}”?", self.store(cx).title());
        let this = cx.entity();
        let save: Run = Rc::new(move |window, cx| {
            this.update(cx, |this, cx| this.save(true, window, cx));
        });
        let discard: Run = Rc::new(|window, _| window.remove_window());
        let answers = vec![
            ("Save", save),
            ("Don't save", discard),
            ("Cancel", Rc::new(|_: &mut Window, _: &mut App| {}) as Run),
        ];
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.ask(title, "They are lost otherwise.", answers, window, cx);
        });
        false
    }

    fn save(&mut self, closes: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_all(cx);
        let is_saving = self.parts.store.update(cx, Store::save);
        if !is_saving {
            self.save_as(closes, window, cx);
        } else if closes {
            self.close_when_saved(window, cx);
        }
    }

    fn save_as(&mut self, closes: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_all(cx);
        if self.store(cx).doc().is_none() {
            return;
        }
        let (folder, name) = match self.store(cx).place() {
            Some(Place::Local(path)) => (
                path.parent().map(Into::into),
                path.file_name().map(|n| n.to_string_lossy().into_owned()),
            ),
            Some(place) => (None, Some(place.name())),
            None => (None, None),
        };
        let folder = folder.or_else(dirs::home_dir).unwrap_or_default();
        let name = name.unwrap_or("New document.binc".to_string());
        let path = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = path.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.change(cx, |store, cx| store.save_as(path, cx));
                    if closes {
                        this.close_when_saved(window, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// Saving takes a moment, and can fail
    fn close_when_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = Rc::new(std::cell::Cell::new(None));
        let own = subscription.clone();
        subscription.set(Some(cx.observe_in(
            &self.parts.store,
            window,
            move |_, store, window, cx| {
                let store = store.read(cx);
                if store.busy().is_none() {
                    if !store.has_unsaved_changes() {
                        window.remove_window();
                    }
                    drop(own.take());
                }
            },
        )));
    }

    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| {
                    for path in paths {
                        this.open_place(Place::Local(path), false, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    this.change(cx, |store, cx| {
                        if store.doc().is_none() {
                            store.create(cx);
                        }
                        store.import(path, cx);
                    });
                });
            }
        })
        .detach();
    }

    /// The address is that of a server, a folder or a document
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.store(cx).services.clone();
        let this = cx.entity();
        let user = services.user.clone();
        let mut token = Input::new("Token", "");
        token.is_secret = true;
        let inputs = vec![
            Input::new("Address", "binc://"),
            Input::new("Your name", user),
            token,
        ];
        let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
            let place = Place::parse(&texts[0]).map_err(|e| e.to_string())?;
            this.update(cx, |this, cx| {
                this.change(cx, |store, _| {
                    store.services.user = texts[1].trim().to_string();
                    if !texts[2].trim().is_empty() {
                        store.services.repo.set_token(texts[2].trim());
                    }
                });
                let services = this.store(cx).services.clone();
                cx.set_global(services.clone());
                if place.is_document() {
                    this.open_place(place, false, cx);
                } else {
                    // So that it is in the list the next time
                    let _ = services.recent.add(&place);
                    this.show_folder(place, cx);
                }
                cx.notify();
            });
            Ok(())
        };
        let text = "A document, such as binc://localhost/team/tasks.binc, or a server or folder to look around. \
                    Only some servers want a token.";
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.dialog("Connect", text, inputs, "Open", accept, window, cx);
        });
    }

    fn upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_all(cx);
        if self.store(cx).doc().is_none() {
            return;
        }
        let store = self.parts.store.clone();
        let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
            let place = Place::parse(&texts[0]).map_err(|e| e.to_string())?;
            match place {
                Place::Server(url) if place_is_document(&url) => {
                    store.update(cx, |store, cx| store.upload(url, cx));
                    Ok(())
                }
                _ => Err(
                    "Write the address of a new document, such as binc://localhost/team/tasks.binc"
                        .to_string(),
                ),
            }
        };
        let name = match self.store(cx).place() {
            Some(place) => place.name(),
            None => "new.binc".to_string(),
        };
        let inputs = vec![Input::new("Address", format!("binc://localhost/{name}"))];
        let text = "A copy of this document is put on the server, and opened here. It never replaces another one.";
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.dialog("Upload", text, inputs, "Upload", accept, window, cx);
        });
    }

    fn add_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_all(cx);
        if let Some(reason) = self.store(cx).refusal() {
            return self.change(cx, |store, cx| store.tell(reason, cx));
        }
        let store = self.parts.store.clone();
        let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
            store.update(cx, |store, cx| store.add_snapshot(texts[0].trim(), cx));
            Ok(())
        };
        let inputs = vec![Input::new("Name", "")];
        let text = "Marks this version, so that it is easy to find in the history. It doesn't need a name.";
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.dialog("Snapshot", text, inputs, "Add", accept, window, cx);
        });
    }

    // Views

    fn find(&mut self, step: isize, cx: &mut Context<Self>) {
        self.change(cx, |store, cx| store.next_match(step, cx));
    }

    pub fn show_side(&mut self, side: Side, cx: &mut Context<Self>) {
        self.side = (self.side != Some(side)).then_some(side);
        if side == Side::History && self.side.is_some() {
            let parts = self.parts.clone();
            self.history = Some(cx.new(|cx| History::new(parts, cx)));
        } else {
            // It would be brought up to date without anybody looking at it
            self.history = None;
            self.change(cx, Store::back_to_now);
        }
        cx.notify();
    }

    pub fn show_folder(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.side != Some(Side::Places) {
            self.show_side(Side::Places, cx);
        }
        self.browser.update(cx, |b, cx| b.go_to(place, cx));
    }

    /// Show the tree again, if a table is in its place
    fn close_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.inspector.read(cx).large_table(cx).cloned();
        if let Some(table) = table {
            table.update(cx, |table, cx| table.enlarge(false, window, cx));
        }
    }

    fn show_columns(&mut self, cx: &mut Context<Self>) {
        self.tree
            .update(cx, |tree, cx| tree.set_in_columns(!tree.is_in_columns, cx));
        cx.notify();
    }

    fn switch_colors(&mut self, cx: &mut Context<Self>) {
        self.set_dark(!cx.global::<Theme>().is_dark, cx);
    }

    pub fn set_dark(&mut self, is_dark: bool, cx: &mut Context<Self>) {
        self.is_dark = Some(is_dark);
        cx.set_global(Theme::new(is_dark));
        cx.refresh_windows();
    }

    fn show_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.tree.focus_handle(cx);
        let find = move |text: &str, _: &App| {
            let query = Query::new(text);
            let commands = COMMANDS.iter().filter(|c| query.matches(c.name));
            let choices = commands.map(|command| {
                let tree = tree.clone();
                let keys = keys_of(command);
                Choice::new(command.name, keys, None, move |window, cx| {
                    // Many of them are for the selected node
                    tree.focus(window, cx);
                    let action = (command.action)();
                    window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
                })
            });
            choices.collect()
        };
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.pick(None, "What do you want to do?", find, window, cx);
        });
    }

    // Drawing

    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let store = self.store(cx);
        let (can_undo, can_redo) = (store.can_undo(), store.can_redo());
        let is_editable = store.is_editable();
        let has_document = store.doc().is_some();
        let title = store.title();
        let is_unsaved = store.has_unsaved_changes();
        let people: Vec<_> = store.people().iter().map(|p| p.name.clone()).collect();
        let found = store.search.found.len();
        let at = store.search.found.iter();
        let at = at.clone().position(|id| *id == store.selected());
        let matches = match (store.search.text.trim().is_empty(), at) {
            _ if store.is_searching() => "Looking…".to_string(),
            (true, _) => String::new(),
            (false, Some(at)) => format!("{} of {found}", at + 1),
            (false, None) => format!("{found} found"),
        };
        let button = |id: &'static str, kind, says: &str, cx: &App| {
            icon_button(id, kind, says.to_string(), cx).mark(|| format!("button {id}"))
        };
        let act = |action: fn() -> Box<dyn Action>| {
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                window.dispatch_action(action(), cx);
            }
        };
        let places = button("places", Icon::Places, "Folders and servers", cx);
        let places = switched(places, self.side == Some(Side::Places), cx)
            .on_click(cx.listener(|this, _, _, cx| this.show_side(Side::Places, cx)));
        let undo = enabled_if(
            button("undo", Icon::Undo, "Undo", cx),
            can_undo,
            act(|| Box::new(Undo)),
        );
        let redo = enabled_if(
            button("redo", Icon::Redo, "Redo", cx),
            can_redo,
            act(|| Box::new(Redo)),
        );
        let add = enabled_if(
            button("add", Icon::Plus, "Add a node after the selected one", cx),
            is_editable,
            cx.listener(|this, _, window, cx| {
                this.tree.update(cx, |tree, cx| tree.add(false, window, cx));
            }),
        );
        let in_columns = self.tree.read(cx).is_in_columns;
        let (kind, says) = match in_columns {
            true => (Icon::Tree, "Show the tree"),
            false => (Icon::Columns, "Show columns"),
        };
        let columns = button("columns", kind, says, cx)
            .on_click(cx.listener(|this, _, _, cx| this.show_columns(cx)));
        let history = button("history", Icon::History, "History", cx);
        let history = switched(history, self.side == Some(Side::History), cx);
        let history = enabled_if(
            history,
            has_document,
            cx.listener(|this, _, _, cx| this.show_side(Side::History, cx)),
        );
        let kind = if theme.is_dark { Icon::Sun } else { Icon::Moon };
        let colors = button("colors", kind, "Light or dark", cx)
            .on_click(cx.listener(|this, _, _, cx| this.switch_colors(cx)));
        let menu = button("menu", Icon::Menu, "All commands", cx)
            .on_click(cx.listener(|this, _, window, cx| this.show_commands(window, cx)));
        let next = |id, kind, says: &str, step: isize, cx: &mut Context<Self>| {
            button(id, kind, says, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.find(step, cx)))
        };
        let steps = (found > 0).then(|| {
            div()
                .flex()
                .child(next("find previous", Icon::Up, "The one before", -1, cx))
                .child(next("find next", Icon::Down, "The next one", 1, cx))
        });
        let mut names: Vec<_> = people.into_iter().map(SharedString::from).collect();
        names.sort();
        names.dedup();
        let people = names.into_iter().take(8).map(|name| {
            let start: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
            div()
                .id(SharedString::from(format!("person {name}")))
                .size(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme.person(&name))
                .text_color(theme.background)
                .text_xs()
                .tooltip(tooltip(format!("{name} has this document open")))
                .child(start)
        });
        let frame = Frame::of(window, cx);
        let this = cx.weak_entity();
        let close = move |window: &mut Window, cx: &mut App| {
            let may_close = this.update(cx, |this, cx| this.may_close(window, cx));
            if may_close.unwrap_or(true) {
                window.remove_window();
            }
        };
        let (at_left, at_right) = frame.buttons(close, cx);
        let bar = frame.round_top(div(), frame::INSIDE);
        let bar = bar.when(frame.is_ours(), |bar| self.move_with(bar, frame, cx));
        bar.h(px(38.))
            .flex_none()
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.panel)
            .mark(|| "toolbar".to_string())
            .children(at_left)
            .child(places)
            .child(undo)
            .child(redo)
            .child(add)
            .child(
                div()
                    .min_w_0()
                    .px_2()
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(if is_unsaved {
                        format!("{title} •")
                    } else {
                        title
                    }),
            )
            .child(div().flex_1())
            .children(people)
            .when(has_document, |bar| {
                bar.child(icon(Icon::Search, 14., theme.muted))
                    .child(
                        field_box(&self.search, window, cx)
                            .flex_none()
                            .w(px(180.))
                            // Selecting text doesn't move the window
                            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                            .mark(|| "search".to_string()),
                    )
                    .child(div().text_xs().text_color(theme.muted).child(matches))
                    .children(steps)
            })
            .child(columns)
            .child(history)
            .child(colors)
            .child(menu)
            .children(at_right)
            .into_any_element()
    }

    /// The toolbar moves the window where there is no other title bar
    fn move_with(&self, bar: Div, frame: Frame, cx: &mut Context<Self>) -> Div {
        let pressed = cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            this.moves_window = event.click_count == 1;
            if event.click_count == 2 && frame.can_maximize() {
                frame::ask(Request::Maximize, window, cx);
            }
        });
        // Not before the mouse moves, or there would be no second click
        let moved = cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            if this.moves_window && event.dragging() {
                this.moves_window = false;
                frame::ask(Request::Move, window, cx);
            }
        });
        bar.on_mouse_down(MouseButton::Left, pressed)
            .on_mouse_move(moved)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.moves_window = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.moves_window = false),
            )
            .on_mouse_down(MouseButton::Right, |event, window, cx| {
                frame::ask(Request::Menu(event.position), window, cx);
            })
    }

    /// What the user should know or decide, below the toolbar
    fn notices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = self.store(cx);
        let mut result = vec![];
        let theme = cx.global::<Theme>().clone();
        let line_with =
            |text: SharedString, detail: Option<String>, buttons: Vec<AnyElement>, cx: &App| {
                let copied = match &detail {
                    Some(detail) => format!("{text} ({detail})"),
                    None => text.to_string(),
                };
                let copy = icon_button(
                    SharedString::from(format!("copy {text}")),
                    Icon::Copy,
                    "Copy the text",
                    cx,
                )
                .mark(|| "copy message".to_string())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                });
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.panel)
                    .child(
                        div()
                            .id(text.clone())
                            .flex_1()
                            .min_w_0()
                            .text_color(theme.warning)
                            .when_some(detail, |line, detail| line.tooltip(tooltip(detail)))
                            .child(text),
                    )
                    .child(copy)
                    .children(buttons)
                    .into_any_element()
            };
        let line = |text, buttons, cx: &App| line_with(text, None, buttons, cx);
        let button = |name: &'static str,
                      act: fn(&mut Self, &mut Window, &mut Context<Self>),
                      cx: &mut Context<Self>| {
            text_button(name, name, cx)
                .mark(|| format!("notice {name}"))
                .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
                .into_any_element()
        };
        let messages: Vec<_> = store.messages.iter().cloned().enumerate().collect();
        let (failed, unclear) = (store.failed.clone(), store.unclear());
        let is_past = store.earlier().is_some();
        let is_gone = store.is_gone();
        let is_in_trash = store.is_in_trash() && !is_gone;
        let is_unknown = store.doc().is_some() && !store.shown().can_edit();
        let status = store.status();
        // Otherwise the status says more
        let is_live = status.as_ref().is_some_and(|s| s.text.is_empty());
        let is_only_for_reading = store.is_only_for_reading() && is_live;
        let login = store.login().map(|l| (l.server.clone(), l.page.clone()));

        for (i, message) in messages {
            let close = icon_button(("close message", i), Icon::Close, "Close", cx).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.change(cx, |store, cx| {
                        if i < store.messages.len() {
                            store.messages.remove(i);
                        }
                        cx.notify();
                    });
                }),
            );
            result.push(line(message.into(), vec![close.into_any_element()], cx));
        }
        if let Some((place, reason)) = failed {
            let again = button(
                "Try again",
                |this, _, cx| {
                    let place = this.store(cx).failed.clone();
                    if let Some((place, _)) = place {
                        this.change(cx, |store, cx| store.open(place, None, cx));
                    }
                },
                cx,
            );
            let text = format!("{place} can't be opened: {reason}");
            result.push(line(text.into(), vec![again], cx));
        }
        if let Some((server, page)) = login {
            let host = Place::Server(server).to_string();
            let text = match &page {
                Some(_) => format!("Log in for {host} on the page in your browser."),
                None => format!("Looking for the login page of {host}…"),
            };
            let copy = page.map(|page| {
                text_button("copy page", "Copy the address of the page", cx)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(page.clone()));
                    })
                    .into_any_element()
            });
            let cancel = button(
                "Cancel",
                |this, _, cx| this.change(cx, Store::cancel_login),
                cx,
            );
            result.push(line(
                text.into(),
                copy.into_iter().chain([cancel]).collect(),
                cx,
            ));
        } else if let Some(status) = status.filter(|s| !s.text.is_empty()) {
            let buttons = match status.server {
                ServerStatus::LoginNeeded(_) => vec![button(
                    "Log in",
                    |this, _, cx| {
                        this.change(cx, |store, cx| {
                            let info = store.status().map(|s| s.server);
                            if let (Some(server), Some(ServerStatus::LoginNeeded(info))) =
                                (store.server(), info)
                            {
                                store.log_in(server, *info, cx);
                            }
                        });
                    },
                    cx,
                )],
                ServerStatus::Failed(_) if is_gone => {
                    let discard = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                        this.change(cx, Store::discard);
                    };
                    vec![
                        button("Put it back", Self::move_document, cx),
                        button("Discard it", discard, cx),
                    ]
                }
                ServerStatus::Offline(_) | ServerStatus::Failed(_) => {
                    let again = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                        this.change(cx, Store::retry);
                    };
                    vec![button("Try again", again, cx)]
                }
                _ => vec![],
            };
            result.push(line_with(status.text.into(), status.detail, buttons, cx));
        }
        if is_in_trash {
            let text = "Somebody has deleted this document. It is in the trash of the server.";
            let back = button("Put it back", Self::move_document, cx);
            result.push(line(text.into(), vec![back], cx));
        }
        if unclear > 0 {
            let text = match unclear {
                1 => "Nobody can tell whether the server has one of your changes, since the connection broke at that moment.".to_string(),
                n => format!("Nobody can tell whether the server has {n} of your changes, since the connection broke at that moment."),
            };
            let send = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.change(cx, |store, cx| store.resolve_unclear(true, cx));
            };
            let discard = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.change(cx, |store, cx| store.resolve_unclear(false, cx));
            };
            let buttons = vec![
                button("Send again", send, cx),
                button("Discard", discard, cx),
            ];
            result.push(line(text.into(), buttons, cx));
        }
        if is_past {
            let text = "This is an earlier state, which can't be changed.";
            let back = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.change(cx, Store::back_to_now);
            };
            result.push(line(text.into(), vec![button("Back to now", back, cx)], cx));
        } else if is_only_for_reading {
            result.push(line(ONLY_FOR_READING.into(), vec![], cx));
        } else if is_unknown {
            let text =
                "This document has changes that this version doesn't know, so it can only be read.";
            result.push(line(text.into(), vec![], cx));
        }
        result
    }

    /// Without a document
    fn start(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.global::<Theme>().muted;
        let busy = self.store(cx).busy().map(str::to_string);
        let button = |name: &'static str, action: fn() -> Box<dyn Action>, cx: &App| {
            text_button(name, name, cx)
                .mark(|| format!("start {name}"))
                .on_click(move |_, window, cx| window.dispatch_action(action(), cx))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(match busy {
                Some(text) => div().child(text),
                None => div()
                    .text_color(muted)
                    .child("Open a document at the left, or make a new one."),
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button("New", || Box::new(NewDocument), cx))
                    .child(button("Open…", || Box::new(OpenFile), cx))
                    .child(button("Connect…", || Box::new(Connect), cx)),
            )
            .into_any_element()
    }

    fn status_bar(&self, frame: Frame, cx: &App) -> AnyElement {
        let theme = cx.global::<Theme>();
        let store = self.store(cx);
        let place = store.place().map(|p| p.to_string()).unwrap_or_default();
        let nodes = store.doc().map_or(0, |_| store.shown().nodes().len());
        let count = match nodes {
            0 => String::new(),
            1 => "1 node".to_string(),
            n => format!("{n} nodes"),
        };
        let login = store
            .login_name()
            .map(|name| format!("Logged in as {name}"));
        let state = match (store.location(), store.busy()) {
            (_, Some(text)) => text.to_string(),
            (
                Location::Server {
                    status: ServerStatus::Live,
                    pending: 0,
                    ..
                },
                _,
            ) => "Connected".to_string(),
            (
                Location::Server {
                    status: ServerStatus::Live,
                    ..
                },
                _,
            ) => "Sending…".to_string(),
            _ => String::new(),
        };
        let kind = store.shown().document_type().unwrap_or("").to_string();
        frame
            .round_bottom(div(), frame::INSIDE)
            .h(px(24.))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .gap_4()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.panel)
            .text_xs()
            .text_color(theme.muted)
            .child(div().min_w_0().truncate().child(place))
            .child(div().flex_1())
            .child(state)
            .children(login)
            .child(kind)
            .child(count)
            .into_any_element()
    }

    /// The line between two parts, which can be moved
    fn border(&self, border: Border, cx: &App) -> AnyElement {
        let theme = cx.global::<Theme>();
        let accent = theme.accent;
        let id = match border {
            Border::Side => "side border",
            Border::Inspector => "inspector border",
        };
        div()
            .id(id)
            .w(px(5.))
            .h_full()
            .flex_none()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .hover(move |style| style.bg(accent.opacity(0.3)))
            .child(div().w(px(1.)).h_full().bg(theme.border))
            .on_drag(border, |border, _, _, cx| cx.new(|_| *border))
            .into_any_element()
    }

    fn move_border(&mut self, event: &DragMoveEvent<Border>, cx: &mut Context<Self>) {
        let (x, all) = (event.event.position.x, event.bounds);
        match event.drag(cx) {
            Border::Side => self.side_width = f32::from(x - all.left()).clamp(160., 600.),
            Border::Inspector => {
                self.inspector_width = f32::from(all.right() - x).clamp(260., 900.);
            }
        }
        cx.notify();
    }
}

fn place_is_document(url: &str) -> bool {
    url.trim_end_matches('/').ends_with(".binc")
}

/// The keys as they are written on this computer
fn keys_of(command: &Command) -> String {
    let keys = match (command.keys, command.name) {
        // Those only work in the tree
        ("", "Add node after") => "secondary-enter",
        ("", "Add node inside") => "secondary-shift-enter",
        ("", "Rename node") => "enter",
        ("", "Remove node") => "backspace",
        ("", "Move node up") => "alt-up",
        ("", "Move node down") => "alt-down",
        ("", "Move node into the one above") => "alt-right",
        ("", "Move node out") => "alt-left",
        (keys, _) => keys,
    };
    let parts = keys.split('-').filter(|p| !p.is_empty()).map(|part| {
        let is_mac = cfg!(target_os = "macos");
        match (part, is_mac) {
            ("secondary", true) => "⌘".to_string(),
            ("secondary", false) => "Ctrl+".to_string(),
            ("shift", true) => "⇧".to_string(),
            ("shift", false) => "Shift+".to_string(),
            ("alt", true) => "⌥".to_string(),
            ("alt", false) => "Alt+".to_string(),
            ("enter", true) => "↩".to_string(),
            ("backspace", true) => "⌫".to_string(),
            ("up", _) => "↑".to_string(),
            ("down", _) => "↓".to_string(),
            ("left", _) => "←".to_string(),
            ("right", _) => "→".to_string(),
            (part, _) => part.to_uppercase(),
        }
    });
    parts.collect()
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let has_document = self.store(cx).doc().is_some();
        let side = self.side.map(|side| {
            let panel = match (side, &self.history) {
                (Side::History, Some(history)) => history.clone().into_any_element(),
                _ => self.browser.clone().into_any_element(),
            };
            let panel = div()
                .w(px(self.side_width))
                .h_full()
                .flex_none()
                .child(panel);
            (panel.bg(theme.panel), self.border(Border::Side, cx))
        });
        let (side, side_border) = side.unzip();
        let middle = match self.inspector.read(cx).large_table(cx) {
            Some(table) => table.clone().into_any_element(),
            None => self.tree.clone().into_any_element(),
        };
        let main = match has_document {
            true => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .child(div().flex_1().min_w_0().h_full().child(middle))
                .child(self.border(Border::Inspector, cx))
                .child(
                    div()
                        .w(px(self.inspector_width))
                        .h_full()
                        .flex_none()
                        .child(self.inspector.clone()),
                ),
            false => div().flex_1().h_full().child(self.start(cx)),
        };
        let frame = Frame::of(window, cx);
        let content = div()
            .key_context("Explorer")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.text)
            .text_size(px(13.))
            .line_height(px(20.))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Border>, _, cx| {
                this.move_border(event, cx);
            }))
            .on_action(cx.listener(|this, _: &NewDocument, _, cx| {
                this.finish_all(cx);
                match this.store(cx).would_lose_changes() || this.store(cx).place().is_some() {
                    true => cx.defer(|cx| {
                        open_window(cx, |this, cx| this.change(cx, Store::create));
                    }),
                    false => this.change(cx, Store::create),
                }
            }))
            .on_action(cx.listener(|_, _: &NewWindow, _, cx| {
                cx.defer(|cx| open_window(cx, |_, _| {}));
            }))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| this.open_file(window, cx)))
            .on_action(cx.listener(|this, _: &Connect, window, cx| this.connect(window, cx)))
            .on_action(cx.listener(|this, _: &Upload, window, cx| this.upload(window, cx)))
            .on_action(cx.listener(|this, _: &MoveDocument, window, cx| {
                this.move_document(window, cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteDocument, window, cx| {
                this.delete_document(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowTrash, _, cx| this.show_trash(cx)))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(false, window, cx)))
            .on_action(cx.listener(|this, _: &SaveAs, window, cx| {
                this.save_as(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Import, window, cx| this.import(window, cx)))
            .on_action(cx.listener(|this, _: &LogOut, _, cx| this.change(cx, Store::log_out)))
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                if this.may_close(window, cx) {
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|this, _: &Undo, _, cx| {
                this.finish_all(cx);
                this.change(cx, Store::undo);
            }))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.change(cx, Store::redo)))
            .on_action(cx.listener(|this, _: &AddSnapshot, window, cx| {
                this.add_snapshot(window, cx);
            }))
            .on_action(cx.listener(|this, _: &WriteComment, window, cx| {
                this.inspector
                    .update(cx, |i, cx| i.write_comment(window, cx));
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.search.update(cx, |field, cx| field.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &FindNext, _, cx| this.find(1, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.find(-1, cx)))
            .on_action(cx.listener(|this, _: &ShowPlaces, _, cx| {
                this.show_side(Side::Places, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowHistory, _, cx| {
                if this.store(cx).doc().is_some() {
                    this.show_side(Side::History, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowColumns, _, cx| this.show_columns(cx)))
            .on_action(cx.listener(|this, _: &ShowValues, _, cx| {
                this.finish_all(cx);
                this.inspector.update(cx, |inspector, cx| {
                    inspector.shows_values = !inspector.shows_values;
                    cx.notify();
                });
            }))
            .on_action(cx.listener(|this, _: &SwitchColors, _, cx| this.switch_colors(cx)))
            .on_action(cx.listener(|this, _: &ShowCommands, window, cx| {
                this.show_commands(window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoToTree, window, cx| {
                this.close_table(window, cx);
                this.tree.focus_handle(cx).focus(window, cx);
            }))
            // These also work while the cursor is somewhere else
            .on_action(cx.listener(|this, _: &tree::AddNode, window, cx| {
                this.tree.update(cx, |tree, cx| tree.add(false, window, cx));
            }))
            .on_action(cx.listener(|this, _: &tree::AddNodeInside, window, cx| {
                this.tree.update(cx, |tree, cx| tree.add(true, window, cx));
            }))
            .on_action(cx.listener(|this, _: &tree::Rename, window, cx| {
                let id = this.store(cx).selected();
                this.tree.update(cx, |tree, cx| tree.rename(id, window, cx));
            }))
            .on_action(cx.listener(|this, _: &tree::ExpandAll, _, cx| {
                this.change(cx, Store::expand_all);
            }))
            .on_action(cx.listener(|this, _: &tree::CollapseAll, _, cx| {
                this.change(cx, Store::collapse_all);
            }))
            .child(self.toolbar(window, cx))
            .children(self.notices(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .children(side)
                    .children(side_border)
                    .child(main),
            )
            .child(self.status_bar(frame, cx))
            .child(self.parts.overlays.clone());
        frame.around(content, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_have_different_names_and_keys() {
        let names = COMMANDS.iter().map(|c| c.name.to_string());
        let keys = COMMANDS.iter().map(keys_of).filter(|k| !k.is_empty());
        for mut list in [names.collect::<Vec<_>>(), keys.collect()] {
            let count = list.len();
            list.sort();
            list.dedup();
            assert_eq!(list.len(), count);
        }
    }
}
