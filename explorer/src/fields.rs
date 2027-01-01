//! The fields for what is in the document. All of them store what was typed in the same way: texts at once, and what has
//! to be read first, such as a time, at the end.

use crate::conventions::{EVENT, TimeUse, attribute, has_type};
use crate::field::{Field, FieldEvent};
use crate::store::Store;
use crate::theme::Theme;
use crate::widgets::{Marked, field_box};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::time::Time;
use binc_conventions::edit::Moved;
use binc_view::input::parse_like;
use binc_view::units::{digits_by_name, plain_text, set_value};
use gpui::{AnyElement, App, Context, Entity, Subscription, Window, div, prelude::*};
use std::collections::HashMap;

/// What of a node is in a field
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Slot {
    Name,
    Type,
    /// An attribute with any value. It keeps its type.
    Value(String),
    /// A text, which is removed when it is empty
    Text(String),
    /// A time, which is removed when it is empty
    Time(String, TimeUse),
}

/// Longer texts are only shown in part
pub const LONGEST: usize = 100_000;

type Key = (NodeId, Slot);

struct Bound {
    field: Entity<Field>,
    /// What the document had when the field was set
    base: String,
    error: Option<String>,
    is_used: bool,
    _subscription: Subscription,
}

pub struct Fields {
    store: Entity<Store>,
    fields: HashMap<Key, Bound>,
    /// Where the cursor was the last time
    focused: Option<Key>,
    _subscription: Subscription,
}

impl Slot {
    /// The text in the document. What has the wrong type is as if it was missing.
    pub fn current(&self, nodes: &NodeStore, id: NodeId) -> String {
        match self {
            Slot::Name => nodes.get(id).and_then(|n| n.get_name()).map(str::to_string),
            Slot::Type => nodes
                .get(id)
                .and_then(|n| n.type_id)
                .map(|id| nodes.type_name(Some(id))),
            Slot::Value(name) => {
                attribute(nodes, id, name).map(|v| plain_text(v, digits_by_name(nodes, id, name)))
            }
            Slot::Text(name) => nodes.string_attribute(id, name).map(str::to_string),
            Slot::Time(name, time_use) => match attribute(nodes, id, name) {
                Some(AttributeValue::Time(time)) if time_use.accepts(time) => {
                    Some(time.to_string())
                }
                _ => None,
            },
        }
        .unwrap_or_default()
    }

    /// Whether every key is stored. That needs a text, since half a number can mean something else.
    fn is_live(&self, nodes: &NodeStore, id: NodeId) -> bool {
        match self {
            Slot::Name | Slot::Text(_) => true,
            Slot::Type | Slot::Time(..) => false,
            Slot::Value(name) => {
                matches!(attribute(nodes, id, name), Some(AttributeValue::String(_)))
            }
        }
    }

    pub fn store(
        &self,
        store: &mut Store,
        id: NodeId,
        text: &str,
        cx: &mut Context<Store>,
    ) -> Result<(), String> {
        match self {
            Slot::Name => store.edit_values(cx, |tx| tx.set_name(id, text)),
            Slot::Type => store.edit_values(cx, |tx| tx.set_type(id, text.trim())),
            Slot::Value(name) => {
                let nodes = store.shown().nodes();
                let digits = digits_by_name(nodes, id, name);
                let old = attribute(nodes, id, name).ok_or("The value is not there any more")?;
                let value = parse_like(text, old, digits)?;
                store.edit_values(cx, |tx| set_value(tx, id, name, value, Some(digits)))
            }
            Slot::Text(name) => store.edit_values(cx, |tx| match text {
                "" => tx.remove_attribute(id, name),
                text => tx.set_string(id, name, text),
            }),
            Slot::Time(name, time_use) => {
                let text = text.trim();
                if text.is_empty() {
                    return store.edit_values(cx, |tx| tx.remove_attribute(id, name));
                }
                let time = text.parse::<Time>().ok().filter(|t| time_use.accepts(t));
                let examples = time_use.examples();
                let time = time.ok_or_else(|| format!("Write it as {examples}"))?;
                let nodes = store.shown().nodes();
                if name == "start" && nodes.get(id).is_some_and(|n| has_type(nodes, n, EVENT)) {
                    let edit = Moved::new(nodes, id, &time);
                    if let Some(days) = edit.days_that_stay() {
                        return Err(format!(
                            "The rule repeats it on certain days ({days}), which would stay the same. For a start on another \
                             day, choose another rule first, such as “Every month”."
                        ));
                    }
                    return store.edit_values(cx, |tx| edit.apply(tx));
                }
                store.edit_values(cx, |tx| tx.set_attribute(id, name, time))
            }
        }
    }
}

impl Fields {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Fields {
        let subscription = cx.observe(&store, |this, _, cx| this.refresh(cx));
        Fields {
            store,
            fields: HashMap::new(),
            focused: None,
            _subscription: subscription,
        }
    }

    /// The field for a part of a node, which is made when it is shown for the first time
    pub fn field(
        &mut self,
        id: NodeId,
        slot: Slot,
        placeholder: &'static str,
        is_long: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Field> {
        let key = (id, slot);
        if let Some(bound) = self.fields.get_mut(&key) {
            bound.is_used = true;
            return bound.field.clone();
        }
        let base = key.1.current(self.store.read(cx).shown().nodes(), id);
        let field = cx.new(|cx| {
            let field = Field::new(placeholder, window, cx);
            let mut field = if is_long { field.multiline() } else { field };
            field.set_text(&base, cx);
            field
        });
        let subscription = cx.subscribe(&field, Self::on_event);
        let bound = Bound {
            field: field.clone(),
            base,
            error: None,
            is_used: true,
            _subscription: subscription,
        };
        self.fields.insert(key, bound);
        field
    }

    /// Ids can change, so the field knows the way back only through this
    fn key_of(&self, field: &Entity<Field>) -> Option<Key> {
        let mut fields = self.fields.iter();
        let found = fields.find(|(_, bound)| bound.field == *field);
        found.map(|(key, _)| key.clone())
    }

    fn on_event(&mut self, field: Entity<Field>, event: &FieldEvent, cx: &mut Context<Self>) {
        let Some(key) = self.key_of(&field) else {
            return;
        };
        let nodes = self.store.read(cx).shown().nodes();
        match event {
            FieldEvent::Changed if key.1.is_live(nodes, key.0) => self.finish(&key, true, cx),
            FieldEvent::Changed => {
                if let Some(bound) = self.fields.get_mut(&key) {
                    bound.error = None;
                }
            }
            FieldEvent::Finished | FieldEvent::Left => self.finish(&key, false, cx),
            FieldEvent::Escaped => {
                let text = key.1.current(nodes, key.0);
                if let Some(bound) = self.fields.get_mut(&key) {
                    bound.error = None;
                    bound.base.clone_from(&text);
                    bound
                        .field
                        .update(cx, |field, cx| field.set_text(&text, cx));
                }
            }
        }
        cx.notify();
    }

    fn finish(&mut self, key: &Key, is_live: bool, cx: &mut Context<Self>) {
        let Some(bound) = self.fields.get_mut(key) else {
            return;
        };
        let text = bound.field.read(cx).text().clone();
        if text.as_str() == bound.base {
            bound.error = None;
            return;
        }
        let now = key.1.current(self.store.read(cx).shown().nodes(), key.0);
        if !is_live && now != bound.base && now != text.as_str() {
            // Somebody else was faster
            let now_shown: String = now.chars().take(60).collect();
            bound.error = Some(format!(
                "Somebody has changed this to “{now_shown}”. Press enter to replace it."
            ));
            bound.base = now;
            return;
        }
        let (id, slot) = key.clone();
        let result = self
            .store
            .update(cx, |store, cx| slot.store(store, id, &text, cx));
        let now = slot.current(self.store.read(cx).shown().nodes(), id);
        let Some(bound) = self.fields.get_mut(key) else {
            return;
        };
        match result {
            Ok(()) => {
                bound.error = None;
                // As the document writes it, such as a time
                if !is_live && now != text.as_str() {
                    bound.field.update(cx, |field, cx| field.set_text(&now, cx));
                }
                bound.base = now;
            }
            Err(e) => {
                bound.error = Some(e);
                // Nothing was typed in a document that can't be changed
                if is_live {
                    bound.field.update(cx, |field, cx| field.set_text(&now, cx));
                    bound.base = now;
                }
            }
        }
    }

    /// The same as if somebody types it
    pub fn set(&mut self, id: NodeId, slot: &Slot, text: &str, cx: &mut Context<Self>) {
        let key = (id, slot.clone());
        if let Some(bound) = self.fields.get(&key) {
            bound.field.clone().update(cx, |f, cx| f.set_text(text, cx));
            self.finish(&key, false, cx);
            cx.notify();
        }
    }

    /// Store everything that was typed. This has to happen before the fields disappear.
    pub fn finish_all(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.fields.keys().cloned().collect();
        for key in keys {
            self.finish(&key, false, cx);
        }
    }

    /// Show what others have changed, except where something is being typed that isn't stored yet
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let view = self.store.read(cx).shown().clone();
        let nodes = view.nodes();
        let old = std::mem::take(&mut self.fields);
        let old = old
            .into_iter()
            .map(|((id, slot), b)| ((nodes.resolve(id), slot), b));
        self.fields = old.collect();
        for ((id, slot), bound) in &mut self.fields {
            let is_typed = bound.field.read(cx).text().as_str() != bound.base;
            let now = slot.current(nodes, *id);
            if !is_typed && now != bound.base {
                bound.field.update(cx, |field, cx| field.set_text(&now, cx));
                bound.base = now;
            }
        }
        self.focused = self.focused.take().map(|(id, s)| (nodes.resolve(id), s));
        cx.notify();
    }

    /// Store what was typed in a field that the cursor has left. This doesn't wait for the event from the field, which
    /// never comes if the field isn't drawn any more.
    pub fn finish_left(&mut self, window: &Window, cx: &mut Context<Self>) {
        let is_focused = |b: &Bound| b.field.read(cx).is_focused(window);
        let now = self.fields.iter().find(|(_, b)| is_focused(b));
        let now = now.map(|(key, _)| key.clone());
        let before = std::mem::replace(&mut self.focused, now.clone());
        if let Some(key) = before.filter(|key| now.as_ref() != Some(key)) {
            self.finish(&key, false, cx);
        }
    }

    /// Forget those that were not shown since the last time
    pub fn sweep(&mut self) {
        self.fields.retain(|_, bound| bound.is_used);
        self.fields.values_mut().for_each(|b| b.is_used = false);
    }

    fn error(&self, id: NodeId, slot: &Slot) -> Option<String> {
        self.fields.get(&(id, slot.clone()))?.error.clone()
    }
}

/// A field with its frame, and what is wrong with the text below it
pub fn bound_field(
    fields: &Entity<Fields>,
    id: NodeId,
    slot: Slot,
    placeholder: &'static str,
    is_long: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let field = fields.update(cx, |fields, cx| {
        fields.field(id, slot.clone(), placeholder, is_long, window, cx)
    });
    let error = fields.read(cx).error(id, &slot);
    let warning = cx.global::<Theme>().warning;
    let error = error.map(|e| div().text_xs().text_color(warning).child(e));
    let name = match &slot {
        Slot::Name => "name",
        Slot::Type => "type",
        Slot::Value(name) | Slot::Text(name) | Slot::Time(name, _) => name,
    };
    let name = format!("field {name}");
    div()
        .flex_1()
        .min_w_0()
        .child(field_box(&field, window, cx).mark(|| name))
        .children(error)
        .into_any_element()
}
