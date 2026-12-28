//! The nodes of the document, as a tree or in columns. Only the rows that are visible are drawn.

use crate::conventions::{self, TASK};
use crate::editing::{Step, Zone, drop_position};
use crate::field::{Field, FieldEvent, bind};
use crate::icons::Icon;
use crate::overlays::{Entry, Parts, Run};
use crate::services::now;
use crate::store::{ROOT, Store};
use crate::theme::Theme;
use crate::widgets::{Marked, chip, icon, tooltip};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::View;
use binc_view::tree::title;
use gpui::{
    AnyElement, App, Bounds, Context, DragMoveEvent, Entity, FocusHandle, Focusable, KeyBinding,
    MouseButton, MouseDownEvent, Pixels, Point, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, uniform_list,
};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

pub const ROW_HEIGHT: f32 = 24.;
const COLUMN_WIDTH: f32 = 240.;

actions!(
    tree,
    [
        SelectUp,
        SelectDown,
        SelectLeft,
        SelectRight,
        PageUp,
        PageDown,
        SelectFirst,
        SelectLast,
        ToggleExpanded,
        Rename,
        AddNode,
        AddNodeInside,
        RemoveNode,
        MoveUp,
        MoveDown,
        MoveIn,
        MoveOut,
        ExpandAll,
        CollapseAll,
    ]
);

pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    let context = Some("Tree");
    vec![
        bind("up", SelectUp, context, cx),
        bind("down", SelectDown, context, cx),
        bind("left", SelectLeft, context, cx),
        bind("right", SelectRight, context, cx),
        bind("pageup", PageUp, context, cx),
        bind("pagedown", PageDown, context, cx),
        bind("home", SelectFirst, context, cx),
        bind("end", SelectLast, context, cx),
        bind("space", ToggleExpanded, context, cx),
        bind("enter", Rename, context, cx),
        bind("secondary-enter", AddNode, context, cx),
        bind("secondary-shift-enter", AddNodeInside, context, cx),
        bind("backspace", RemoveNode, context, cx),
        bind("delete", RemoveNode, context, cx),
        bind("alt-up", MoveUp, context, cx),
        bind("alt-down", MoveDown, context, cx),
        bind("alt-right", MoveIn, context, cx),
        bind("alt-left", MoveOut, context, cx),
    ]
}

/// The node that is being dragged
struct Dragged {
    id: NodeId,
    title: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        div()
            .max_w(px(260.))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.accent)
            .bg(theme.background)
            .text_color(theme.text)
            .text_sm()
            .truncate()
            .child(self.title.clone())
    }
}

pub struct Tree {
    parts: Parts,
    pub is_in_columns: bool,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    columns: HashMap<NodeId, UniformListScrollHandle>,
    columns_scroll: gpui::ScrollHandle,
    /// The name that is being edited in its row
    renaming: Option<(NodeId, Entity<Field>, Subscription)>,
    /// Where the dragged node would go
    drop: Option<(NodeId, Zone)>,
    /// The node that was last scrolled to
    revealed: Option<NodeId>,
    _subscription: Subscription,
}

impl Focusable for Tree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// What a node is called, also if it has no name
pub fn node_title(view: &View, node: &Node) -> SharedString {
    // The first text in it is the id of the document
    if node.id == ROOT && node.get_name().is_none_or(str::is_empty) {
        return "Document".into();
    }
    // The status or the place of a single time says less than when it is
    if node.get_name().is_none_or(str::is_empty)
        && conventions::has_type(view.nodes(), node, conventions::EVENT_CHANGE)
        && let Some(of) = conventions::time(view.nodes(), node.id, "of")
    {
        return crate::events::show_time(of).into();
    }
    // Whatever else is known, such as a description, says less than the address
    let is_bookmark = conventions::has_type(view.nodes(), node, conventions::BOOKMARK);
    let url = conventions::text(view.nodes(), node.id, conventions::URL);
    let url = url.filter(|_| is_bookmark && node.get_name().is_none_or(str::is_empty));
    if let Some(title) = url.or_else(|| title(node)) {
        // One line, and not a whole book
        let line = title.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        return line.chars().take(200).collect::<String>().into();
    }
    match node.type_id {
        Some(id) => format!("({})", view.type_name(Some(id))).into(),
        None => format!("Node {}", node.id).into(),
    }
}

pub fn node_icon(view: &View, node: &Node) -> Option<Icon> {
    let nodes = view.nodes();
    let type_name = nodes.type_name(node.type_id);
    Some(match type_name.as_str() {
        TASK => match conventions::task_status(nodes, node.id) {
            "needs-action" => Icon::Box,
            "in-process" => Icon::Started,
            "completed" => Icon::Checked,
            "cancelled" => Icon::Cancelled,
            _ => Icon::Unknown,
        },
        conventions::PERSON | conventions::PARTICIPANT => Icon::Person,
        conventions::EVENT | conventions::EVENT_CHANGE => Icon::Calendar,
        conventions::BOOKMARK => Icon::Link,
        conventions::FOLDER => Icon::Folder,
        _ => return None,
    })
}

impl Tree {
    pub fn new(parts: Parts, cx: &mut Context<Self>) -> Tree {
        let subscription = cx.observe(&parts.store, |this, store, cx| {
            let selected = store.read(cx).selected();
            if let Some((id, _, _)) = &mut this.renaming {
                *id = store.read(cx).shown().resolve(*id);
            }
            if this.revealed != Some(selected) {
                this.reveal(cx);
            }
            cx.notify();
        });
        Tree {
            parts,
            is_in_columns: false,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            columns: HashMap::new(),
            columns_scroll: gpui::ScrollHandle::new(),
            renaming: None,
            drop: None,
            revealed: None,
            _subscription: subscription,
        }
    }

    pub fn set_in_columns(&mut self, is_in_columns: bool, cx: &mut Context<Self>) {
        self.is_in_columns = is_in_columns;
        self.reveal(cx);
        cx.notify();
    }

    fn store<'a>(&self, cx: &'a App) -> &'a Store {
        self.parts.store.read(cx)
    }

    fn update<R>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Store, &mut Context<Store>) -> R,
    ) -> R {
        self.parts.store.update(cx, change)
    }

    /// Scroll to the selected node
    fn reveal(&mut self, cx: &mut Context<Self>) {
        let store = self.parts.store.read(cx);
        let selected = store.selected();
        self.revealed = Some(selected);
        if !self.is_in_columns {
            if let Some(row) = store.selected_row() {
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            return;
        }
        let path = self.path(cx);
        let view = store.shown();
        for pair in path.windows(2) {
            let siblings = view.get(pair[0]).map(|n| &n.children);
            let index = siblings.and_then(|s| s.iter().position(|c| *c == pair[1]));
            if let Some(index) = index {
                let scroll = self.columns.entry(pair[0]).or_default();
                scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            }
        }
        self.columns.retain(|id, _| path.contains(id));
        self.columns_scroll
            .scroll_to_item(path.len().saturating_sub(1));
    }

    /// The nodes from the root to the selected one
    fn path(&self, cx: &App) -> Vec<NodeId> {
        let store = self.store(cx);
        let above = binc_view::tree::ancestors(store.shown(), store.selected());
        let mut path: Vec<_> = std::iter::once(store.selected()).chain(above).collect();
        path.reverse();
        path
    }

    // Keys

    fn go(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        let store = self.store(cx);
        let next = if self.is_in_columns {
            let selected = store.shown().get(store.selected());
            let parent = selected.and_then(|n| store.shown().get(n.parent?));
            parent.and_then(|parent| {
                let index = parent
                    .children
                    .iter()
                    .position(|c| *c == store.selected())?;
                let last = parent.children.len() - 1;
                parent
                    .children
                    .get(index.saturating_add_signed(step).min(last))
                    .copied()
            })
        } else {
            let at = store.selected_row().unwrap_or(0);
            let last = store.rows().len().saturating_sub(1);
            let row = store.rows().get(at.saturating_add_signed(step).min(last));
            row.map(|row| row.id)
        };
        if let Some(id) = next {
            self.update(cx, |store, cx| store.select(id, cx));
        }
    }

    fn go_left(&mut self, cx: &mut Context<Self>) {
        let store = self.store(cx);
        let id = store.selected();
        let node = store.shown().get(id);
        let has_children = node.is_some_and(|n| !n.children.is_empty());
        let parent = node.and_then(|n| n.parent);
        if !self.is_in_columns && has_children && store.is_expanded(id) {
            self.update(cx, |store, cx| store.set_expanded(id, false, cx));
        } else if let Some(parent) = parent {
            self.update(cx, |store, cx| store.select(parent, cx));
        }
    }

    fn go_right(&mut self, cx: &mut Context<Self>) {
        let store = self.store(cx);
        let id = store.selected();
        let node = store.shown().get(id);
        let Some(first) = node.and_then(|n| n.children.first().copied()) else {
            return;
        };
        let is_visible = self.is_in_columns || store.is_expanded(id);
        self.update(cx, |store, cx| match is_visible {
            true => store.select(first, cx),
            false => store.set_expanded(id, true, cx),
        });
    }

    fn page(&self) -> isize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        ((height / px(ROW_HEIGHT)) as isize - 1).max(1)
    }

    fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.renaming.is_none() {
            self.update(cx, |store, cx| store.step(step, cx));
        }
    }

    pub fn add(&mut self, is_inside: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.end_renaming(window, cx);
        if let Some(id) = self.update(cx, |store, cx| store.add_node(is_inside, cx)) {
            self.rename(id, window, cx);
        }
    }

    fn remove(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if self.renaming.is_none() {
            self.update(cx, |store, cx| store.remove_node(id, cx));
        }
    }

    /// Edit the name in the row
    pub fn rename(&mut self, id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(reason) = self.store(cx).refusal() {
            return self.update(cx, |store, cx| store.tell(reason, cx));
        }
        let name = self.store(cx).shown().get(id);
        let name = name.and_then(|n| n.get_name()).unwrap_or("").to_string();
        let field = cx.new(|cx| {
            let mut field = Field::new("Name", window, cx);
            field.set_text(&name, cx);
            field.focus(window, cx);
            field
        });
        let subscription =
            cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                FieldEvent::Finished | FieldEvent::Left => this.end_renaming(window, cx),
                FieldEvent::Escaped => {
                    this.renaming = None;
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }
                FieldEvent::Changed => {}
            });
        self.renaming = Some((id, field, subscription));
        self.reveal(cx);
        cx.notify();
    }

    fn end_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, field, _)) = self.renaming.take() else {
            return;
        };
        let text = field.read(cx).text().clone();
        let node = self.store(cx).shown().get(id);
        if node.is_some_and(|n| n.get_name().unwrap_or("") != text.as_str()) {
            self.update(cx, |store, cx| {
                store.try_edit(cx, |tx| tx.set_name(id, &text));
            });
        }
        // Only if the cursor didn't go to another place by itself
        if field.read(cx).is_focused(window) {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Another application may not know what to do with these nodes, so ask first if it has none of them
    fn add_with_type(
        &mut self,
        type_name: &'static str,
        parent: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.store(cx).shown();
        let document_type = view.document_type().map(str::to_string);
        let may_add = conventions::may_add(view.nodes(), document_type.as_deref(), type_name);
        let entity = cx.entity();
        let add: Run = Rc::new(move |window, cx| {
            entity.update(cx, |this, cx| {
                let store = this.parts.store.clone();
                let new = store.update(cx, |store, cx| store.add_typed(type_name, parent, cx));
                if let Some(id) = new {
                    this.reveal(cx);
                    this.rename(id, window, cx);
                }
            });
        });
        if may_add {
            // The tree is in use until this returns
            return window.defer(cx, move |window, cx| add(window, cx));
        }
        let title = format!("Add {type_name} to a document of another application?");
        let text = format!(
            "Its type is {}, and it has no such nodes yet. The application may ignore them.",
            document_type.unwrap_or_default()
        );
        let answers = vec![
            ("Add", add),
            ("Cancel", Rc::new(|_: &mut Window, _: &mut App| {}) as Run),
        ];
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.ask(title, text, answers, window, cx);
        });
    }

    fn context_menu(
        &mut self,
        id: NodeId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.update(cx, |store, cx| store.select(id, cx));
        let entity = cx.entity();
        let act = move |act: fn(&mut Tree, NodeId, &mut Window, &mut Context<Tree>)| {
            let entity = entity.clone();
            move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| act(this, id, window, cx));
            }
        };
        let store = self.store(cx);
        let mut entries = vec![];
        if store.is_editable() {
            entries.push(Entry::new(
                "Add node inside",
                Some(Icon::Plus),
                act(|this, _, window, cx| this.add(true, window, cx)),
            ));
            if id != ROOT {
                entries.push(Entry::new(
                    "Add node after",
                    Some(Icon::Plus),
                    act(|this, _, window, cx| this.add(false, window, cx)),
                ));
            }
            for (text, icon, type_name) in [
                ("Add task inside", Icon::Box, TASK),
                ("Add person inside", Icon::Person, conventions::PERSON),
                ("Add event inside", Icon::Calendar, conventions::EVENT),
                ("Add bookmark inside", Icon::Link, conventions::BOOKMARK),
                ("Add folder inside", Icon::Folder, conventions::FOLDER),
            ] {
                let entity = cx.entity();
                entries.push(Entry::new(text, Some(icon), move |window, cx| {
                    entity.update(cx, |this, cx| {
                        this.add_with_type(type_name, id, window, cx);
                    });
                }));
            }
            entries.push(Entry::Line);
            entries.push(Entry::new(
                "Rename",
                Some(Icon::Pencil),
                act(|this, id, window, cx| this.rename(id, window, cx)),
            ));
            if id != ROOT {
                entries.push(Entry::new(
                    "Remove",
                    Some(Icon::Close),
                    act(|this, id, _, cx| this.remove(id, cx)),
                ));
            }
            entries.push(Entry::Line);
        }
        entries.push(Entry::new(
            "Expand all",
            None,
            act(|this, _, _, cx| this.update(cx, Store::expand_all)),
        ));
        entries.push(Entry::new(
            "Collapse all",
            None,
            act(|this, _, _, cx| this.update(cx, Store::collapse_all)),
        ));
        // The tags of the document, with those that the node has
        let view = store.shown();
        let tags: Vec<_> = view.nodes().tag_names.iter().collect();
        if store.is_editable() && !tags.is_empty() {
            entries.push(Entry::Line);
        }
        for (tag, name) in tags.into_iter().take(12).filter(|_| store.is_editable()) {
            let is_set = view.get(id).is_some_and(|n| n.tags.contains(&tag));
            let icon = if is_set { Icon::Checked } else { Icon::Box };
            let (store, name) = (self.parts.store.clone(), name.to_string());
            entries.push(Entry::new(
                format!("Tag “{name}”"),
                Some(icon),
                move |_, cx| store.update(cx, |store, cx| store.toggle_tag(id, &name, cx)),
            ));
        }
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.menu(position, entries, window, cx);
        });
    }

    // Dragging

    fn drag_over(&mut self, id: NodeId, event: &DragMoveEvent<Dragged>, cx: &mut Context<Self>) {
        let (at, bounds): (_, Bounds<Pixels>) = (event.event.position, event.bounds);
        if !bounds.contains(&at) {
            // Another row has it, or nothing
            if self.drop.is_some_and(|(row, _)| row == id) {
                self.drop = None;
                cx.notify();
            }
            return;
        }
        let zone = match (at.y - bounds.top()) / bounds.size.height {
            _ if id == ROOT => Zone::In,
            ..0.3 => Zone::Before,
            0.7.. => Zone::After,
            _ => Zone::In,
        };
        let dragged = event.drag(cx).id;
        let store = self.store(cx);
        let can_drop = store.is_editable()
            && drop_position(store.shown().nodes(), dragged, id, zone).is_some();
        let drop = can_drop.then_some((id, zone));
        if self.drop != drop {
            self.drop = drop;
            cx.notify();
        }
    }

    // Drawing

    /// A node, in the tree or in a column. The space at the left is for how deep it is.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        view: &View,
        node: &Node,
        left: f32,
        arrow: Option<bool>,
        is_on_path: bool,
        people: &[(NodeId, String)],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let store = self.parts.store.read(cx);
        let id = node.id;
        let is_selected = store.selected() == id;
        let title = node_title(view, node);
        let is_unnamed = binc_view::tree::title(node).is_none();
        let kind = node_icon(view, node);
        let is_done = matches!(kind, Some(Icon::Checked | Icon::Cancelled));
        let has_focus = self.focus_handle.contains_focused(window, cx);
        let comments = view
            .nodes()
            .comments_on(id)
            .filter(|c| !c.is_removed && !c.is_resolved)
            .count();
        let here = people.iter().filter(|(at, _)| *at == id);
        let here = here.map(|(_, name)| {
            div()
                .id(SharedString::from(format!("person {name}")))
                .size(px(8.))
                .flex_none()
                .rounded_full()
                .bg(theme.person(name))
                .tooltip(tooltip(name.clone()))
        });
        let drop = self
            .drop
            .filter(|(at, _)| *at == id && cx.has_active_drag());
        let line = |is_top: bool| {
            let line = div().absolute().left(px(left)).right_0().h(px(2.));
            let line = line.bg(theme.accent);
            if is_top {
                line.top_0()
            } else {
                line.bottom_0()
            }
        };
        let hover = theme.hover;
        let toggle = arrow.map(|is_open| {
            let kind = if is_open { Icon::Down } else { Icon::Right };
            let arrow = div()
                .id("arrow")
                .size(px(18.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center();
            if self.is_in_columns {
                return arrow.child(icon(kind, 12., theme.muted));
            }
            arrow
                .child(icon(kind, 12., theme.muted))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update(cx, |store, cx| store.set_expanded(id, !is_open, cx));
                }))
        });
        let toggle = toggle.map(IntoElement::into_any_element);
        let space = || div().w(px(18.)).flex_none().into_any_element();
        let is_task = has_type(view, node, TASK);
        let kind = kind.map(|kind| {
            let is_open = matches!(kind, Icon::Box | Icon::Started);
            let color = match is_done {
                true => theme.muted,
                false => theme.accent,
            };
            let mark = div().id("kind").flex_none().child(icon(kind, 15., color));
            match is_task && !matches!(kind, Icon::Unknown) {
                true => mark
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let status = if is_open { "completed" } else { "needs-action" };
                        this.update(cx, |store, cx| {
                            store.try_edit(cx, |tx| {
                                conventions::set_task_status(tx, id, status, now())
                            });
                        });
                    })),
                false => mark,
            }
        });
        let name = match &self.renaming {
            Some((renamed, field, _)) if *renamed == id => div()
                .flex_1()
                .min_w_0()
                .bg(theme.background)
                .rounded_sm()
                .border_1()
                .border_color(theme.accent)
                .px_1()
                .child(field.clone())
                .into_any_element(),
            _ => div()
                .min_w_0()
                .truncate()
                .when(is_unnamed, |name| name.text_color(theme.muted).italic())
                .when(is_done, |name| name.text_color(theme.muted).line_through())
                .child(title.clone())
                .into_any_element(),
        };
        // The name of a type that has an icon says nothing new
        let type_name = node.type_id.filter(|_| kind.is_none() && !is_unnamed);
        let type_name = type_name.map(|id| view.type_name(Some(id)));
        let tags = node.tags.iter().take(3).map(|tag| {
            let name = view.tag_name(*tag);
            chip(("tag", *tag), name, cx)
        });
        let dragged = Dragged {
            id,
            title: title.clone(),
        };
        let at_end = arrow.filter(|_| self.is_in_columns).is_some();
        let (toggle_at_start, toggle_at_end) = match (at_end, self.is_in_columns) {
            (true, _) => (None, toggle),
            (false, true) => (None, None),
            (false, false) => (Some(toggle.unwrap_or_else(space)), None),
        };
        div()
            .id(("node", id.index() as u64))
            .mark(|| format!("node {id}"))
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .pl(px(left))
            .pr_2()
            .flex()
            .items_center()
            .gap(px(5.))
            .when(is_selected && has_focus, |row| row.bg(theme.selected))
            .when(is_selected && !has_focus || is_on_path, |row| {
                row.bg(theme.selected.opacity(0.5))
            })
            .when(!is_selected, |row| row.hover(move |s| s.bg(hover)))
            .when(matches!(drop, Some((_, Zone::In))), |row| {
                row.bg(theme.selected)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if this.renaming.as_ref().is_some_and(|(at, _, _)| *at == id) {
                        return;
                    }
                    this.end_renaming(window, cx);
                    this.focus_handle.focus(window, cx);
                    // Other columns would come and go while something is dragged
                    if !this.is_in_columns {
                        this.update(cx, |store, cx| store.select(id, cx));
                    }
                    if event.click_count == 2 {
                        this.rename(id, window, cx);
                    }
                }),
            )
            .when(self.is_in_columns, |row| {
                row.on_click(cx.listener(move |this, _, _, cx| {
                    this.update(cx, |store, cx| store.select(id, cx));
                }))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.context_menu(id, event.position, window, cx);
                }),
            )
            .on_drag(dragged, |dragged, _, _, cx| {
                cx.new(|_| Dragged {
                    id: dragged.id,
                    title: dragged.title.clone(),
                })
            })
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
                    this.drag_over(id, event, cx);
                }),
            )
            .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
                if let Some((target, zone)) = this.drop.take() {
                    let id = dragged.id;
                    this.update(cx, |store, cx| store.drop_node(id, target, zone, cx));
                }
                cx.notify();
            }))
            .children(toggle_at_start)
            .children(kind)
            .child(name)
            .children(type_name.map(|name| {
                div()
                    .flex_none()
                    .max_w(px(160.))
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(name)
            }))
            .children(tags)
            .child(div().flex_1())
            .children(here)
            .when(comments > 0, |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(2.))
                        .text_xs()
                        .text_color(theme.muted)
                        .child(icon(Icon::Comment, 13., theme.muted))
                        .child(comments.to_string()),
                )
            })
            .children(toggle_at_end)
            .when(matches!(drop, Some((_, Zone::Before))), |row| {
                row.child(line(true))
            })
            .when(matches!(drop, Some((_, Zone::After))), |row| {
                row.child(line(false))
            })
            .into_any_element()
    }

    fn people(&self, cx: &App) -> Vec<(NodeId, String)> {
        let people = self.store(cx).people().iter();
        let places = people.flat_map(|person| {
            let nodes = person.nodes.iter();
            nodes.map(|id| (*id, person.name.clone()))
        });
        places.collect()
    }

    fn rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let store = self.store(cx);
        let view = store.shown().clone();
        let rows: Vec<_> = store.rows()[range.start.min(store.rows().len())..]
            .iter()
            .take(range.len())
            .map(|row| (*row, store.is_expanded(row.id)))
            .collect();
        let people = self.people(cx);
        let rows = rows.into_iter().filter_map(|(row, is_expanded)| {
            let node = view.get(row.id)?;
            let arrow = (!node.children.is_empty()).then_some(is_expanded);
            // Very deep nodes would be out of sight
            let left = 4. + 16. * row.depth.min(60) as f32;
            Some(self.row(&view, node, left, arrow, false, &people, window, cx))
        });
        rows.collect()
    }

    fn column(
        &mut self,
        parent: NodeId,
        next: Option<NodeId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let count = self.store(cx).shown().get(parent);
        let count = count.map_or(0, |n| n.children.len());
        let scroll = self.columns.entry(parent).or_default().clone();
        let list = uniform_list(
            ("column", parent.index()),
            count,
            cx.processor(move |this, range: Range<usize>, window, cx| {
                let view = this.store(cx).shown().clone();
                let people = this.people(cx);
                let children = view.get(parent).map_or(&[][..], |n| &n.children);
                let ids = children.iter().skip(range.start).take(range.len());
                let rows = ids.filter_map(|id| {
                    let node = view.get(*id)?;
                    let arrow = (!node.children.is_empty()).then_some(false);
                    let is_on_path = next == Some(*id);
                    Some(this.row(&view, node, 8., arrow, is_on_path, &people, window, cx))
                });
                rows.collect::<Vec<_>>()
            }),
        );
        div()
            .w(px(COLUMN_WIDTH))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(theme.border)
            .child(list.track_scroll(&scroll).size_full())
            .into_any_element()
    }
}

fn has_type(view: &View, node: &Node, type_name: &str) -> bool {
    conventions::has_type(view.nodes(), node, type_name)
}

impl Render for Tree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if self.is_in_columns {
            let path = self.path(cx);
            let view = self.store(cx).shown().clone();
            let has_children = |id: &NodeId| view.get(*id).is_some_and(|n| !n.children.is_empty());
            let columns: Vec<_> = path
                .iter()
                .enumerate()
                .filter(|(_, id)| has_children(id))
                .map(|(i, id)| self.column(*id, path.get(i + 1).copied(), cx))
                .collect();
            div()
                .id("columns")
                .size_full()
                .flex()
                .overflow_x_scroll()
                .track_scroll(&self.columns_scroll)
                .children(columns)
                .into_any_element()
        } else {
            let count = self.store(cx).rows().len();
            uniform_list(
                "tree",
                count,
                cx.processor(|this, range, window, cx| this.rows(range, window, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        div()
            .key_context("Tree")
            .track_focus(&self.focus_handle)
            .size_full()
            .py_1()
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.go(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.go(1, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.go(-this.page(), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.go(this.page(), cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.go(isize::MIN, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.go(isize::MAX, cx)))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| this.go_left(cx)))
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| this.go_right(cx)))
            .on_action(cx.listener(|this, _: &ToggleExpanded, _, cx| {
                this.update(cx, |store, cx| {
                    let id = store.selected();
                    store.set_expanded(id, !store.is_expanded(id), cx);
                });
            }))
            .on_action(cx.listener(|this, _: &Rename, window, cx| {
                let id = this.store(cx).selected();
                this.rename(id, window, cx);
            }))
            .on_action(cx.listener(|this, _: &RemoveNode, _, cx| {
                let id = this.store(cx).selected();
                this.remove(id, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(Step::Up, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(Step::Down, cx)))
            .on_action(cx.listener(|this, _: &MoveIn, _, cx| this.step(Step::In, cx)))
            .on_action(cx.listener(|this, _: &MoveOut, _, cx| this.step(Step::Out, cx)))
            .child(content)
    }
}
