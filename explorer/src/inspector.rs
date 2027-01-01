//! The selected node: its name, type and tags, and then a form if its type has one, or else all of its values

use crate::calendar;
use crate::comments::Comments;
use crate::conventions;
use crate::fields::{Fields, LONGEST, Slot, bound_field};
use crate::forms::{self, FormType};
use crate::icons::Icon;
use crate::overlays::{Choice, Parts};
use crate::pictures::{Pictures, State};
use crate::references::{Wanted, reference_editor, source_notices};
use crate::store::{ROOT, Store, StoreEvent};
use crate::table::{Grid, GridEvent};
use crate::theme::Theme;
use crate::tree::node_icon;
use crate::values;
use crate::widgets::{Marked, chip, heading, icon, icon_button, switched, text_button, tooltip};
use binc::attributes::{AttributeValue, attribute_type};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::View;
use binc_view::search::Query;
use binc_view::units::{describe_unit, digits_of, unit_of};
use gpui::{
    AnyElement, App, Context, Entity, IntoElement, ScrollHandle, SharedString, Subscription,
    Window, div, img, prelude::*, px,
};

pub struct Inspector {
    pub parts: Parts,
    pub fields: Entity<Fields>,
    pub pictures: Entity<Pictures>,
    comments: Entity<Comments>,
    /// The tables of the selected node, and whether they were shown the last time
    tables: Vec<(Entity<Grid>, bool)>,
    /// Show all values also of nodes that have a form
    pub shows_values: bool,
    scroll: ScrollHandle,
    /// A field that is only there after the next frame, for a value that was just added
    pub focus_next: Option<(NodeId, Slot)>,
    _subscriptions: Vec<Subscription>,
}

impl Inspector {
    pub fn new(parts: Parts, window: &mut Window, cx: &mut Context<Self>) -> Inspector {
        let fields = cx.new(|cx| Fields::new(parts.store.clone(), cx));
        let pictures = cx.new(|_| Pictures::default());
        let comments = cx.new(|cx| Comments::new(parts.clone(), window, cx));
        let subscriptions = vec![
            cx.observe(&parts.store, |_, _, cx| cx.notify()),
            cx.observe(&fields, |_, _, cx| cx.notify()),
            cx.observe(&pictures, |_, _, cx| cx.notify()),
            cx.subscribe(&parts.store, |this, _, event, cx| match event {
                StoreEvent::Opened | StoreEvent::Selected => {
                    this.finish_all(cx);
                    this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                }
                StoreEvent::Moved => {}
            }),
        ];
        Inspector {
            parts,
            fields,
            pictures,
            comments,
            tables: vec![],
            shows_values: false,
            scroll: ScrollHandle::new(),
            focus_next: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn store<'a>(&self, cx: &'a App) -> &'a Store {
        self.parts.store.read(cx)
    }

    /// Before the window closes or the document is saved
    pub fn finish_all(&mut self, cx: &mut Context<Self>) {
        self.fields.update(cx, |fields, cx| fields.finish_all(cx));
        for (table, _) in &self.tables {
            table.update(cx, |table, cx| _ = table.commit(cx));
        }
    }

    /// The table for an array, which is made when it is shown for the first time
    pub fn table(&mut self, id: NodeId, name: &str, cx: &mut Context<Self>) -> Entity<Grid> {
        let mut known = self.tables.iter_mut();
        if let Some((table, is_used)) = known.find(|(t, _)| t.read(cx).is_for(id, name, cx)) {
            *is_used = true;
            return table.clone();
        }
        let parts = self.parts.clone();
        let table = cx.new(|cx| Grid::new(parts, id, name.to_string(), cx));
        cx.subscribe(&table, |_, _, _: &GridEvent, cx| cx.notify())
            .detach();
        self.tables.push((table.clone(), true));
        table
    }

    /// The table that takes the place of the tree
    pub fn large_table(&self, cx: &App) -> Option<&Entity<Grid>> {
        let tables = self.tables.iter().map(|(table, _)| table);
        let mut tables = tables.filter(|t| t.read(cx).is_large() && t.read(cx).is_shown(cx));
        tables.next()
    }

    pub fn write_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.comments.update(cx, |c, cx| c.focus(window, cx));
    }

    /// The form for the selected node, unless all values are shown
    fn form(&self, view: &View, node: &Node) -> Option<&'static FormType> {
        forms::find(&view.nodes().type_name(node.type_id))
    }

    pub fn field(
        &self,
        id: NodeId,
        slot: Slot,
        placeholder: &'static str,
        is_long: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let Parts { store, overlays } = &self.parts;
        let calendar = calendar::button(store, overlays, &self.fields, id, &slot, cx);
        let field = bound_field(&self.fields, id, slot, placeholder, is_long, window, cx);
        match calendar {
            Some(calendar) => div()
                .flex_1()
                .min_w_0()
                .flex()
                .child(field)
                .child(calendar)
                .into_any_element(),
            None => field,
        }
    }

    fn header(
        &self,
        view: &View,
        node: &Node,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let id = node.id;
        let is_editable = self.store(cx).is_editable();
        let kind = node_icon(view, node).map(|kind| icon(kind, 18., theme.accent));
        let name = self.field(id, Slot::Name, "Name", false, window, cx);
        let type_field = self.field(id, Slot::Type, "No type", false, window, cx);
        let choose_type = icon_button("choose type", Icon::Down, "Types that are known here", cx)
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    this.pick_type(id, event.position(), window, cx);
                }),
            );
        let tags = node.tags.iter().map(|tag| {
            let name = view.tag_name(*tag);
            let store = self.parts.store.clone();
            let chip = chip(("tag", *tag), name.clone(), cx);
            chip.when(is_editable, |chip| {
                chip.cursor_pointer()
                    .tooltip(tooltip("Click to take this tag away"))
                    .on_click(move |_, _, cx| {
                        store.update(cx, |store, cx| store.toggle_tag(id, &name, cx));
                    })
            })
        });
        let add_tag = icon_button("add tag", Icon::Plus, "Add a tag", cx)
            .mark(|| "add tag".to_string())
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    this.pick_tag(id, event.position(), window, cx);
                }),
            );
        let count = match node.children.len() {
            0 => String::new(),
            1 => ", one node inside".to_string(),
            n => format!(", {n} nodes inside"),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_base()
                    .children(kind)
                    .child(name),
            )
            .child(row(
                "Type",
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_1()
                    .child(type_field)
                    .when(is_editable, |row| row.child(choose_type)),
                cx,
            ))
            .child(row(
                "Tags",
                div()
                    .flex_1()
                    .min_h(px(26.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .children(tags)
                    .when(is_editable, |row| row.child(add_tag)),
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(format!("Node {id}{count}")),
            )
            .into_any_element()
    }

    fn pick_type(
        &self,
        id: NodeId,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let store = self.parts.store.clone();
        let find = move |text: &str, cx: &App| {
            let nodes = store.read(cx).shown().nodes();
            let known = nodes.type_names.iter().map(|(_, name)| name.to_string());
            let mut names: Vec<_> = known.collect();
            names.extend(forms::FORMS.iter().map(|f| f.type_name.to_string()));
            names.sort();
            names.dedup();
            let store = store.clone();
            text_choices(text, names, "Use", move |name, _, cx| {
                store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| tx.set_type(id, name));
                });
            })
        };
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.pick(Some(position), "Type", find, window, cx);
        });
    }

    fn pick_tag(
        &self,
        id: NodeId,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let store = self.parts.store.clone();
        let find = move |text: &str, cx: &App| {
            let nodes = store.read(cx).shown().nodes();
            let has = |tag: usize| nodes.get(id).is_some_and(|n| n.tags.contains(&tag));
            let tags = nodes.tag_names.iter().filter(|(tag, _)| !has(*tag));
            let mut names: Vec<_> = tags.map(|(_, name)| name.to_string()).collect();
            names.sort();
            let store = store.clone();
            text_choices(text, names, "Add", move |name, _, cx| {
                store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| tx.set_tag(id, name));
                });
            })
        };
        self.parts.overlays.update(cx, |overlays, cx| {
            overlays.pick(Some(position), "Tag", find, window, cx);
        });
    }

    /// All attributes as they are in the document
    fn values(
        &mut self,
        view: &View,
        node: &Node,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_editable = self.store(cx).is_editable();
        let id = node.id;
        let add = text_button("add value", "Add value…", cx)
            .mark(|| "add value".to_string())
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    values::pick_attribute(this, id, event.position(), window, cx);
                }),
            );
        let mut rows = vec![];
        for attribute in node.attributes.iter() {
            let name = view.attribute_name(attribute.key);
            rows.push(self.value(id, attribute.key, name, &attribute.value, window, cx));
        }
        let is_empty = rows.is_empty();
        let muted = cx.global::<Theme>().muted;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading(
                "Values",
                is_editable.then(|| add.into_any_element()),
                cx,
            ))
            .when(is_empty, |list| {
                list.child(div().text_color(muted).child("There are none"))
            })
            .children(rows)
            .into_any_element()
    }

    fn value(
        &mut self,
        id: NodeId,
        key: usize,
        name: String,
        value: &AttributeValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let is_editable = self.store(cx).is_editable();
        let content = match value {
            AttributeValue::Bool(value) => {
                let (store, name, value) = (self.parts.store.clone(), name.clone(), *value);
                let kind = if value { Icon::Checked } else { Icon::Box };
                let selector = format!("field {name}");
                div()
                    .id(SharedString::from(format!("bool {name}")))
                    .mark(|| selector)
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(icon(kind, 18., theme.accent))
                    .child(value.to_string())
                    .when(is_editable, |toggle| {
                        toggle.cursor_pointer().on_click(move |_, _, cx| {
                            store.update(cx, |store, cx| {
                                let set = |tx: &mut binc::transaction::Transaction| {
                                    tx.set_bool(id, &name, !value)
                                };
                                if let Err(e) = store.edit_values(cx, set) {
                                    store.tell(e, cx);
                                }
                            });
                        })
                    })
                    .into_any_element()
            }
            AttributeValue::Reference(_) => {
                reference_editor(id, &name, Wanted::Anything, false, &self.parts, cx)
            }
            AttributeValue::Image(_) => self.picture(id, key, &name, value, cx),
            AttributeValue::Array(_) => values::array(self, id, key, &name, value, cx),
            AttributeValue::Binary(data) => values::binary(self, id, &name, data, cx),
            AttributeValue::Text(text) => div()
                .child(text.to_string().chars().take(2000).collect::<String>())
                .child(
                    div()
                        .text_color(theme.muted)
                        .child("A text with formats can't be edited here"),
                )
                .into_any_element(),
            AttributeValue::String(text) if text.len() > LONGEST => div()
                .child(text.chars().take(2000).collect::<String>())
                .child(
                    div()
                        .text_color(theme.muted)
                        .child(format!("… {} bytes, too long to edit it here", text.len())),
                )
                .into_any_element(),
            _ => {
                let is_long = matches!(value, AttributeValue::String(_));
                let slot = Slot::Value(name.clone());
                self.field(id, slot, "", is_long, window, cx)
            }
        };
        let mut kind = attribute_type(value).to_lowercase();
        let (unit, digits) = {
            let node = self.store(cx).shown().get(id);
            let unit = node.and_then(|node| unit_of(node, key));
            let unit = unit.map(|unit| describe_unit(unit).to_string());
            (unit, node.map_or(0, |node| digits_of(node, key)))
        };
        if digits > 0 {
            kind = format!("decimal {kind}");
        }
        if let Some(unit) = unit {
            kind = format!("{kind} in {unit}");
        }
        let remove = {
            let (store, name) = (self.parts.store.clone(), name.clone());
            let element_id = SharedString::from(format!("remove value {name}"));
            let selector = element_id.to_string();
            icon_button(element_id, Icon::Close, "Remove this value", cx)
                .mark(|| selector)
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| {
                        store.try_edit(cx, |tx| tx.remove_attribute(id, &name));
                    });
                })
        };
        let type_label = {
            let name = name.clone();
            div()
                .id(SharedString::from(format!("kind {name}")))
                .text_xs()
                .text_color(theme.muted)
                .child(kind)
                .when(is_editable, |label| {
                    label
                        .cursor_pointer()
                        .hover(|style| style.underline())
                        .tooltip(tooltip("Click to use another type"))
                        .on_click(
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                let position = Some(event.position());
                                values::pick_type(this, id, name.clone(), position, window, cx);
                            }),
                        )
                })
        };
        div()
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .w(px(LABEL_WIDTH))
                    .flex_none()
                    .pt(px(3.))
                    .child(
                        div()
                            .id(SharedString::from(format!("name {name}")))
                            .truncate()
                            .tooltip(tooltip(name.clone()))
                            .child(name.clone()),
                    )
                    .child(type_label),
            )
            .child(div().flex_1().min_w_0().child(content))
            .when(is_editable, |row| row.child(remove))
            .into_any_element()
    }

    /// An image, or an array that looks like one
    pub fn drawn(
        &mut self,
        id: NodeId,
        key: usize,
        value: &AttributeValue,
        largest: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        self.pictures.update(cx, |pictures, cx| {
            match pictures.get(id, key, value, cx) {
                State::Reading(_) => div()
                    .text_color(theme.muted)
                    .child("Reading…")
                    .into_any_element(),
                State::Failed(reason) => div()
                    .text_color(theme.warning)
                    .child(reason.clone())
                    .into_any_element(),
                State::Ready { image, original } => {
                    let [width, height] = original.map(|s| s.max(1) as f32);
                    // Small ones are as they are, but still big enough to see something
                    let scale = (largest / width.max(height))
                        .min(1.)
                        .max(16. / width.min(height));
                    let scale = scale.min(largest / width.max(height));
                    div()
                        .child(
                            img(image.clone())
                                .w(px(width * scale))
                                .h(px(height * scale)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted)
                                .child(format!("{} × {}", original[0], original[1])),
                        )
                        .into_any_element()
                }
            }
        })
    }

    pub fn picture(
        &mut self,
        id: NodeId,
        key: usize,
        name: &str,
        value: &AttributeValue,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drawn = self.drawn(id, key, value, 240., cx);
        let buttons = values::file_buttons(self, id, name, value, cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(drawn)
            .child(buttons)
            .into_any_element()
    }

    /// What only the root has: the type and the id of the document, and other documents
    fn document(&self, view: &View, cx: &App) -> AnyElement {
        let theme = cx.global::<Theme>();
        let nodes = view.nodes();
        let line = |label: &'static str, text: String| {
            row(label, div().flex_1().min_w_0().truncate().child(text), cx)
        };
        let kind = view.document_type().unwrap_or("Not known").to_string();
        let id = view.id().map_or("None".to_string(), |id| id.to_string());
        let sources = nodes.sources().map(|(id, source)| {
            let name = binc_view::references::source_name(nodes, id);
            div()
                .id(("source", id))
                .flex()
                .gap_2()
                .tooltip(tooltip(source.document.to_string()))
                .child(div().flex_none().child(name))
                .child(
                    div()
                        .truncate()
                        .text_color(theme.muted)
                        .child(source.address.clone()),
                )
        });
        let sources: Vec<_> = sources.collect();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(heading("Document", None, cx))
            .child(line("Type", kind))
            .child(line("Id", id))
            .child(line("Nodes", nodes.len().to_string()))
            .when(!sources.is_empty(), |list| {
                list.child(heading("Other documents that this one refers to", None, cx))
                    .children(sources)
            })
            .into_any_element()
    }
}

pub const LABEL_WIDTH: f32 = 92.;

/// A line of a form
pub fn row(label: impl Into<SharedString>, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.global::<Theme>();
    div()
        .flex()
        .items_start()
        .gap_2()
        .child(
            div()
                .w(px(LABEL_WIDTH))
                .flex_none()
                .pt(px(3.))
                .text_color(theme.muted)
                .child(label.into()),
        )
        .child(content)
        .into_any_element()
}

/// Names to choose from, or a new one
pub fn text_choices(
    text: &str,
    names: Vec<String>,
    action: &str,
    run: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
) -> Vec<Choice> {
    let query = Query::new(text);
    let text = text.trim().to_string();
    let is_new = !text.is_empty() && !names.contains(&text);
    let fitting = names.into_iter().filter(|n| query.matches(n)).take(500);
    let mut choices: Vec<_> = fitting
        .map(|name| {
            let run = run.clone();
            Choice::new(name.clone(), "", None, move |window, cx| {
                run(&name, window, cx)
            })
        })
        .collect();
    if is_new {
        let title = format!("{action} “{text}”");
        choices.push(Choice::new(
            title,
            "new",
            Some(Icon::Plus),
            move |window, cx| {
                run(&text, window, cx);
            },
        ));
    }
    choices
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cx.defer_in(window, |this, window, cx| {
            this.fields.update(cx, |f, cx| f.finish_left(window, cx));
        });
        let theme = cx.global::<Theme>().clone();
        let view = self.store(cx).shown().clone();
        let selected = self.store(cx).selected();
        let Some(node) = view.get(selected) else {
            return div().into_any_element();
        };
        let form = self.form(&view, node);
        let tabs = form.map(|form| {
            let tab = |name: &'static str, shows_values: bool, cx: &mut Context<Self>| {
                let button = text_button(name, name, cx)
                    .mark(|| format!("tab {name}"))
                    .border_0();
                switched(button, self.shows_values == shows_values, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.finish_all(cx);
                        this.shows_values = shows_values;
                        cx.notify();
                    },
                ))
            };
            div()
                .flex()
                .gap_1()
                .child(tab(form.title, false, cx))
                .child(tab("All values", true, cx))
        });
        let header = self.header(&view, node, window, cx);
        let content = match form.filter(|_| !self.shows_values) {
            Some(form) => (form.render)(self, &view, node, window, cx),
            None => self.values(&view, node, window, cx),
        };
        let notices = source_notices(selected, &self.parts, cx);
        let document = (selected == ROOT).then(|| self.document(&view, cx));
        self.fields.update(cx, |fields, _| fields.sweep());
        self.pictures.update(cx, |pictures, cx| pictures.sweep(cx));
        self.tables.retain(|(_, is_used)| *is_used);
        self.tables
            .iter_mut()
            .for_each(|(_, is_used)| *is_used = false);
        if let Some((id, slot)) = self.focus_next.take() {
            let field = self
                .fields
                .update(cx, |f, cx| f.field(id, slot, "", false, window, cx));
            window.defer(cx, move |window, cx| {
                field.update(cx, |field, cx| field.focus(window, cx));
            });
        }
        let line = || div().h(px(1.)).flex_none().bg(theme.border);
        div()
            .id("inspector")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(header)
                    .children(notices)
                    .children(tabs)
                    .child(content)
                    .children(document)
                    .child(line())
                    .child(self.comments.clone()),
            )
            .into_any_element()
    }
}

/// Used by forms for the smaller parts of a node
pub fn remove_button(id: NodeId, says: &'static str, parts: &Parts, cx: &App) -> AnyElement {
    let store = parts.store.clone();
    icon_button(("remove", id.index()), Icon::Close, says, cx)
        .mark(|| format!("remove {id}"))
        .on_click(move |_, _, cx| {
            store.update(cx, |store, cx| {
                store.try_edit(cx, |tx| tx.remove_node(id));
            });
        })
        .into_any_element()
}

/// A value in a field of a form that isn't what belongs there. It stays, so the user should know.
pub fn unknown_value(view: &View, id: NodeId, slot: &Slot, cx: &App) -> Option<AnyElement> {
    let name = match slot {
        Slot::Text(name) | Slot::Time(name, _) => name,
        _ => return None,
    };
    let value = conventions::attribute(view.nodes(), id, name)?;
    if matches!((slot, value), (Slot::Text(_), AttributeValue::String(_)))
        || !slot.current(view.nodes(), id).is_empty()
    {
        return None;
    }
    Some(wrong_value(value, cx))
}

pub fn wrong_value(value: &AttributeValue, cx: &App) -> AnyElement {
    let text: String = value.to_string().chars().take(100).collect();
    let warning = cx.global::<Theme>().warning;
    let text = format!("“{text}” is not what belongs here");
    div()
        .text_xs()
        .text_color(warning)
        .child(text)
        .into_any_element()
}
