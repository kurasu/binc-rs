use crate::alias::{IdKind, defined_name};
use crate::array::{Array, Data, Splice};
use crate::attributes::AttributeValue;
use crate::comments::{Comment, CommentId};
use crate::error::{Error, InvalidOperation};
use crate::new_node::NewNode;
use crate::node_id::NodeId;
use crate::node_ref::Span;
use crate::node_store::NodeStore;
use crate::operation::Operation;
use crate::place::{Place, place_of, set_index};
use crate::reverse::{
    ArrayStep, Before, Position, Step, changed_node, comments_on, has_same_content,
    has_text_between, is_same_value, is_still_set, reverse,
};
use crate::source::Source;
use crate::text::{Formats, Inherit, Selection, Text, TextId};
use crate::unit::{Decimal, Unit};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use uuid::Uuid;

type Result<T> = std::result::Result<T, Error>;

/// Edits that are made together. Created by `Document::transact`.
///
/// Every edit is applied right away, so later edits in the transaction can build on it. Types, attributes
/// and tags are given by name, and are defined when they are first used.
pub struct Transaction<'a> {
    nodes: &'a mut NodeStore,
    pub(crate) operations: Vec<Operation>,
    /// The places of nodes that are added or moved. Only recorded in a `Replica`.
    places: Vec<Place>,
    /// Which of the places is that of a new node
    new_places: BTreeMap<NodeId, usize>,
    recording: Option<Recording>,
    selection: Option<Selection>,
}

/// How to reverse a transaction
struct Recording {
    /// The steps that reverse each edit, in the order of the edits. `None` if an edit can't be reversed.
    steps: Option<Vec<Vec<Step>>>,
    /// The nodes that were added, and which of the steps removes them. Reversing that is enough, whatever else was
    /// done with their content.
    added: BTreeMap<NodeId, usize>,
}

impl Recording {
    /// Remember what the content of an added node is, which is final now
    fn finish_node(&mut self, id: NodeId, nodes: &NodeStore) {
        if let Some(index) = self.added.remove(&id)
            && let Some(Step::Remove { node, comments, .. }) = self
                .steps
                .as_mut()
                .and_then(|steps| steps.get_mut(index))
                .and_then(|steps| steps.first_mut())
            && let Some(now) = nodes.get(id)
        {
            *node = now.clone();
            *comments = comments_on(nodes, id);
        }
    }
}

impl<'a> Transaction<'a> {
    /// With `record`, `into_parts` also returns how to reverse the transaction
    pub(crate) fn new(nodes: &'a mut NodeStore, record: bool) -> Self {
        Transaction {
            nodes,
            operations: vec![],
            places: vec![],
            new_places: BTreeMap::new(),
            recording: record.then(|| Recording {
                steps: Some(vec![]),
                added: BTreeMap::new(),
            }),
            selection: None,
        }
    }

    pub(crate) fn with_selection(self, selection: Option<Selection>) -> Self {
        let selection = selection.and_then(|s| s.within(self.nodes));
        Transaction { selection, ..self }
    }

    /// What the user has selected in a text, or where the cursor is. It is the one from before this transaction, but
    /// after all changes by others, also those that aren't on the screen yet.
    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// How to reverse operations that are valid from the state `nodes` on. `None` if there is nothing to reverse,
    /// or if that is not possible.
    pub(crate) fn reverse(nodes: &mut NodeStore, operations: &[Operation]) -> Option<Vec<Step>> {
        let mut transaction = Transaction::new(nodes, true);
        for operation in operations.iter().filter(|o| o.is_edit()) {
            transaction.apply(operation.clone()).ok()?;
        }
        transaction.into_parts().1
    }

    /// The places of nodes that were added or moved
    pub(crate) fn take_places(&mut self) -> Vec<Place> {
        std::mem::take(&mut self.places)
    }

    /// The operations, and the steps that reverse them. There are no steps if there is nothing to
    /// reverse, or if that is not possible.
    pub(crate) fn into_parts(mut self) -> (Vec<Operation>, Option<Vec<Step>>) {
        if let Some(recording) = &mut self.recording {
            for id in recording.added.keys().copied().collect::<Vec<_>>() {
                recording.finish_node(id, self.nodes);
            }
        }
        let steps = self.recording.and_then(|r| r.steps);
        let steps = steps.map(|s| s.into_iter().rev().flatten().collect::<Vec<_>>());
        (self.operations, steps.filter(|s| !s.is_empty()))
    }

    fn record(&mut self, reverse: Option<Vec<Step>>) {
        if let Some(recording) = &mut self.recording
            && let Some(steps) = &mut recording.steps
        {
            match reverse {
                Some(reverse) => steps.push(reverse),
                None => recording.steps = None,
            }
        }
    }

    /// Make the steps of undoing or redoing a transaction
    pub(crate) fn apply_steps(&mut self, steps: impl IntoIterator<Item = Step>) -> Result<()> {
        let mut left_out: Vec<ArrayStep> = vec![];
        // Attributes that others have changed. What the edit had set there before could be the same as their value.
        let mut changed = BTreeSet::new();
        // Nodes whose text stays there
        let mut kept = BTreeSet::new();
        let steps: Vec<_> = steps.into_iter().collect();
        // The text of a paragraph that comes back is in another one now, and it goes behind that. Others may have split what was
        // in front of it. Without its text, it doesn't come back.
        let mut sources = BTreeMap::new();
        let mut missing = BTreeSet::new();
        for step in &steps {
            match step {
                Step::MoveText { from, to, .. } => {
                    sources
                        .entry(self.nodes.resolve(to.node))
                        .or_insert(from.node);
                }
                Step::Keep { to, .. } => _ = missing.insert(self.nodes.resolve(*to)),
                _ => {}
            }
        }
        // Something else of its text can still be moved back, if several steps do that
        missing.retain(|id| !sources.contains_key(id));
        for mut step in steps {
            if let Step::Add {
                operations,
                position,
            } = &mut step
                && let Some(Operation::AddNode { id, .. }) = operations.first()
            {
                let id = self.nodes.resolve(*id);
                if missing.contains(&id) {
                    continue;
                }
                if let Some(source) = sources.get(&id)
                    && let Some(now) = Position::of(self.nodes, *source)
                    && now.parent == self.nodes.resolve(position.parent)
                {
                    position.previous = Some(*source);
                }
            }
            if let Step::Array(step) = &mut step
                && left_out.iter().any(|other| step.relies_on(other))
            {
                step.give_up();
            }
            let kept_node = match &step {
                Step::Remove { node, .. } => Some(node.id),
                Step::SetAttribute { node, to: None, .. } => Some(*node),
                _ => None,
            };
            if kept_node.is_some_and(|id| kept.contains(&self.nodes.resolve(id))) {
                continue;
            }
            let source = match &step {
                Step::MoveText { from, .. } => Some(from.node),
                Step::Keep { from, .. } => Some(*from),
                _ => None,
            };
            let attribute = match &step {
                Step::SetAttribute {
                    node, attribute, ..
                }
                | Step::SetUnit {
                    node, attribute, ..
                } => Some((
                    self.nodes.resolve(*node),
                    self.nodes.resolve_id(IdKind::Attribute, *attribute),
                )),
                _ => None,
            };
            if attribute.is_some_and(|attribute| changed.contains(&attribute)) {
                continue;
            }
            let count = self.operations.len();
            let array = match &step {
                Step::Array(step) => Some(step.clone()),
                _ => None,
            };
            self.apply_step(step)?;
            if self.operations.len() == count {
                left_out.extend(array);
                changed.extend(attribute);
                kept.extend(source.map(|id| self.nodes.resolve(id)));
            }
        }
        Ok(())
    }

    /// Make a step of undoing or redoing. It is left out if others have changed the same thing since, or if they
    /// made it impossible.
    fn apply_step(&mut self, step: Step) -> Result<()> {
        let count = self.operations.len();
        match self.try_step(step) {
            // Nothing was changed
            Err(Error::Invalid(_)) if self.operations.len() == count => Ok(()),
            result => result,
        }
    }

    fn try_step(&mut self, step: Step) -> Result<()> {
        match step {
            Step::Set { operation, undoes } => {
                if !is_still_set(&undoes, self.nodes) {
                    return Ok(());
                }
                // The old name may have been given to another id since, which keeps it
                if let Some((kind, id, name)) = defined_name(&operation) {
                    let user = self.nodes.names(kind).and_then(|n| n.get_index(name));
                    if user.is_some_and(|user| user != self.nodes.resolve_id(kind, id)) {
                        return Ok(());
                    }
                }
                self.apply(operation)
            }
            Step::SetAttribute {
                node,
                attribute,
                to,
                from,
                to_unit,
                from_unit,
            } => {
                let node = self.nodes.resolve(node);
                let attribute = self.nodes.resolve_id(IdKind::Attribute, attribute);
                let content = self.nodes.get(node);
                let content = content.ok_or(InvalidOperation::NodeNotFound(node))?;
                // The ids in a reference may have been confirmed since
                let from = from.map(|value| self.resolve_value(node, attribute, value));
                let is_same = is_same_value(content.get_attribute(attribute), from.as_ref());
                if !is_same || content.attributes.unit(attribute) != from_unit.as_ref() {
                    return Ok(());
                }
                self.apply(match to {
                    Some(value) => Operation::SetAttribute {
                        node,
                        attribute,
                        value,
                    },
                    None => Operation::RemoveAttribute { node, attribute },
                })?;
                // Also if it still has it, because others can remove the attribute, or set both, before they get this
                match to_unit {
                    Some(unit) => self.apply(Operation::SetUnit {
                        node,
                        attribute,
                        unit,
                    }),
                    None => Ok(()),
                }
            }
            Step::SetUnit {
                node,
                attribute,
                to,
                from,
                value,
            } => {
                let node = self.nodes.resolve(node);
                let attribute = self.nodes.resolve_id(IdKind::Attribute, attribute);
                let content = self.nodes.get(node);
                let content = content.ok_or(InvalidOperation::NodeNotFound(node))?;
                let now = content.get_attribute(attribute);
                let is_same = is_same_value(now.filter(|v| v.can_have_unit()), value.as_ref())
                    && content.attributes.unit(attribute) == from.as_ref();
                if !is_same {
                    return Ok(());
                }
                // Also if it is the same as before. The edit has set it together with the number, so undo does that as well,
                // or somebody who changes both at the same time would get only one of them.
                self.apply(Operation::SetUnit {
                    node,
                    attribute,
                    unit: to.unwrap_or_default(),
                })
            }
            Step::Keep { .. } => Ok(()),
            Step::Array(step) => match step.operation(self.nodes) {
                Some(operation) => self.apply(operation),
                None => Ok(()),
            },
            Step::MoveText {
                from,
                start,
                length,
                to,
                at,
                is_next,
            } => {
                // Others have put a paragraph there since, maybe with text that was behind this one. The order would change.
                if is_next && has_text_between(self.nodes, from, to) == Some(true) {
                    return Ok(());
                }
                self.apply(Operation::MoveText {
                    from,
                    start,
                    length,
                    to,
                    at,
                })
            }
            Step::SpliceText {
                text,
                start,
                remove,
                insert,
            } => {
                if remove == 0 && insert.is_empty() {
                    return Ok(());
                }
                self.apply(Operation::SpliceText {
                    text,
                    start,
                    remove,
                    insert: insert.to_string(),
                    inherit: Inherit::None,
                })?;
                for (range, formats) in insert.runs() {
                    for (format, value) in formats.iter() {
                        self.apply(Operation::FormatText {
                            text,
                            start: start + range.start,
                            length: range.len(),
                            format,
                            value: Some(value.clone()),
                        })?;
                    }
                }
                Ok(())
            }
            Step::FormatText {
                mut text,
                start,
                length,
                format,
                to,
                from,
            } => {
                text.for_each_id(|kind, id| *id = self.nodes.resolve_id(kind, *id));
                let format = self.nodes.resolve_id(IdKind::Attribute, format);
                let from = from.map(|value| self.resolve_value(text.node, format, value));
                let part = self.nodes.text_part(text, start, length)?;
                for (range, formats) in part.runs() {
                    if is_same_value(formats.get(format), from.as_ref()) {
                        self.apply(Operation::FormatText {
                            text,
                            start: start + range.start,
                            length: range.len(),
                            format,
                            value: to.clone(),
                        })?;
                    }
                }
                Ok(())
            }
            Step::SetTag { node, tag, is_set } => {
                let node = self.nodes.resolve(node);
                let tag = self.nodes.resolve_id(IdKind::Tag, tag);
                let content = self.nodes.get(node);
                let content = content.ok_or(InvalidOperation::NodeNotFound(node))?;
                if content.tags.contains(&tag) == is_set {
                    return Ok(());
                }
                self.apply(match is_set {
                    true => Operation::SetTag { node, tag },
                    false => Operation::RemoveTag { node, tag },
                })
            }
            Step::Move { id, to, from } => {
                if !from.is_still(self.nodes, id) {
                    return Ok(());
                }
                let operation = Operation::MoveNode {
                    id,
                    new_parent: to.parent,
                    index_in_new_parent: to.index,
                };
                self.apply_at(operation, id, &to)
            }
            Step::Remove {
                node,
                comments,
                parent,
            } => {
                let id = self.nodes.resolve(node.id);
                let now = self.nodes.get(id);
                let now = now.ok_or(InvalidOperation::NodeNotFound(id))?;
                let is_unchanged = now.children.is_empty()
                    && now.parent == Some(self.nodes.resolve(parent))
                    && has_same_content(&node, now, self.nodes)
                    && comments_on(self.nodes, id).iter().all(|now| {
                        let mut before = comments.iter();
                        before.any(|id| self.nodes.resolve_comment(*id) == *now)
                    });
                if is_unchanged {
                    self.apply(Operation::RemoveNode { id })?;
                }
                Ok(())
            }
            Step::Add {
                operations,
                position,
            } => {
                let mut operations = operations.into_iter();
                if let Some(first) = operations.next()
                    && let Operation::AddNode { id, .. } = first
                {
                    self.apply_at(first, id, &position)?;
                }
                operations.try_for_each(|operation| self.apply(operation))
            }
            Step::SetCommentText { id, to, from } => {
                let now = self.comment(id)?;
                if (now.edited, &now.text) != (from.0, &from.1) {
                    return Ok(());
                }
                let (time, text) = to;
                self.apply(Operation::SetCommentText { id, time, text })
            }
            Step::ResolveComment { id, is_resolved } => self.resolve_comment(id, is_resolved),
            Step::RemoveComment {
                id,
                is_removed,
                text,
            } => {
                let now = self.comment(id)?;
                if now.is_removed == is_removed || (is_removed && now.text != text) {
                    return Ok(());
                }
                self.apply(Operation::RemoveComment { id, is_removed })?;
                // Others can change the text of a removed comment, which must not be removed with it later
                if let Some(recording) = &mut self.recording
                    && let Some(steps) = recording.steps.as_mut().and_then(|s| s.last_mut())
                    && let [Step::RemoveComment { text: original, .. }] = steps.as_mut_slice()
                {
                    *original = text;
                }
                Ok(())
            }
        }
    }

    fn resolve_value(
        &self,
        node: NodeId,
        attribute: usize,
        value: AttributeValue,
    ) -> AttributeValue {
        if !matches!(value, AttributeValue::Reference(_)) {
            return value;
        }
        let mut operation = Operation::SetAttribute {
            node,
            attribute,
            value,
        };
        self.nodes.resolve_operation(&mut operation);
        match operation {
            Operation::SetAttribute { value, .. } => value,
            _ => unreachable!("it is still the same operation"),
        }
    }

    /// Add or move a node to a position, as far as that is still there
    fn apply_at(
        &mut self,
        mut operation: Operation,
        id: NodeId,
        position: &Position,
    ) -> Result<()> {
        self.nodes.resolve_operation(&mut operation);
        let place = position.place(self.nodes, id);
        set_index(&mut operation, place, self.nodes);
        self.apply(operation)
    }

    /// The nodes, including the edits made so far
    pub fn nodes(&self) -> &NodeStore {
        self.nodes
    }

    /// Whether nothing has been changed so far
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// Make a single edit
    pub fn apply(&mut self, mut operation: Operation) -> Result<()> {
        self.nodes.resolve_operation(&mut operation);
        if !operation.is_edit() {
            return Err(InvalidOperation::NotAnEdit.into());
        }
        self.nodes.check_aliases(&operation)?;
        let is_in_added =
            |r: &Recording| changed_node(&operation).is_some_and(|n| r.added.contains_key(&n));
        let before = match &self.recording {
            Some(recording) if !is_in_added(recording) => Some(Before::new(&operation, self.nodes)),
            _ => None,
        };
        if let (Operation::RemoveNode { id }, Some(recording)) = (&operation, &mut self.recording) {
            let added = recording.added.keys().copied();
            let is_below = |added: &NodeId| self.nodes.is_in_subtree(*added, *id);
            for id in added.filter(is_below).collect::<Vec<_>>() {
                recording.finish_node(id, self.nodes);
            }
        }
        if let (Operation::MoveText { from, to, .. }, Some(recording)) =
            (&operation, &mut self.recording)
        {
            // Undo moves it back, so from now on, it needs everything that is done in a new node
            for id in [from.node, to.node] {
                recording.finish_node(id, self.nodes);
            }
        }
        self.apply_checked(operation.clone())?;
        if let Some(before) = before {
            let steps = reverse(&operation, &before, self.nodes);
            self.record(steps);
        }
        if let Operation::AddNode { id, .. } = operation
            && let Some(recording) = &mut self.recording
            && let Some(steps) = &recording.steps
        {
            recording.added.insert(id, steps.len() - 1);
        }
        Ok(())
    }

    fn apply_checked(&mut self, operation: Operation) -> Result<()> {
        let is_replica = self.nodes.aliases.is_some();
        let place = is_replica.then(|| place_of(&operation, self.nodes));
        operation.apply(self.nodes)?;
        if let Some(place) = place.flatten() {
            if let Operation::AddNode { id, .. } = operation {
                self.new_places.insert(id, self.places.len());
            }
            self.places.push(place);
        }
        if let Operation::MoveText { from, to, .. } = operation
            && let Some(index) = self.new_places.get(&to.node)
            && let Some(now) = Position::of(self.nodes, to.node)
            && now.previous == Some(from.node)
        {
            // A paragraph was split. The new one belongs behind it, also if it is the last one now.
            self.places[*index] = Place::After(from.node);
        }
        self.operations.push(operation.into_stored());
        Ok(())
    }

    fn child_count(&self, parent: NodeId) -> Result<usize> {
        match self.nodes.get(parent) {
            Some(node) => Ok(node.children.len()),
            None => Err(InvalidOperation::NodeNotFound(parent).into()),
        }
    }

    /// Add a node after the existing children. An empty type name means that the type is undefined.
    pub fn add_node(&mut self, type_name: &str, parent: NodeId) -> Result<NodeId> {
        let index = self.child_count(parent)?;
        self.insert_node(type_name, parent, index)
    }

    pub fn insert_node(&mut self, type_name: &str, parent: NodeId, index: usize) -> Result<NodeId> {
        let node_type = self.type_id(type_name)?;
        let id = self.nodes.next_node_id();
        self.apply(Operation::AddNode {
            id,
            node_type,
            parent,
            index_in_parent: index,
        })?;
        Ok(id)
    }

    /// Add a node with everything that belongs to it, or only with a type. If that fails, there is no node.
    ///
    /// ```
    /// # use binc::{document::Document, new_node::NewNode, node_id::ROOT};
    /// # Document::default().transact(|tx| {
    /// let list = tx.add(ROOT, "list")?;
    /// tx.add(list, NewNode::new("item").name("Bread").set("amount", 2u8).tag("urgent"))?;
    /// # Ok(())
    /// # })?;
    /// # Ok::<(), binc::error::Error>(())
    /// ```
    pub fn add(&mut self, parent: NodeId, node: impl Into<NewNode>) -> Result<NodeId> {
        let node = node.into();
        let id = match node.index {
            Some(index) => self.insert_node(&node.type_name, parent, index)?,
            None => self.add_node(&node.type_name, parent)?,
        };
        if let Err(error) = self.fill(id, node) {
            self.remove_node(id)?;
            return Err(error);
        }
        Ok(id)
    }

    fn fill(&mut self, id: NodeId, node: NewNode) -> Result<()> {
        if !node.name.is_empty() {
            self.set_name(id, &node.name)?;
        }
        for (attribute, value) in node.attributes {
            self.set_attribute(id, &attribute, value)?;
        }
        for (attribute, unit) in node.units {
            self.set_unit(id, &attribute, unit)?;
        }
        for (attribute, number, unit) in node.decimals {
            self.set_decimal(id, &attribute, number, &unit)?;
        }
        node.tags.iter().try_for_each(|tag| self.set_tag(id, tag))
    }

    /// Move a node. The index is the final position of the node.
    pub fn move_node(&mut self, id: NodeId, new_parent: NodeId, index: usize) -> Result<()> {
        self.apply(Operation::MoveNode {
            id,
            new_parent,
            index_in_new_parent: index,
        })
    }

    pub fn remove_node(&mut self, id: NodeId) -> Result<()> {
        self.apply(Operation::RemoveNode { id })
    }

    pub fn set_name(&mut self, node: NodeId, name: &str) -> Result<()> {
        let name = name.to_string();
        self.apply(Operation::SetName { node, name })
    }

    pub fn set_type(&mut self, node: NodeId, type_name: &str) -> Result<()> {
        let type_id = self.type_id(type_name)?;
        self.apply(Operation::SetType { node, type_id })
    }

    /// Set the value of an attribute as it is stored. If it has a unit, that stays.
    ///
    /// **An integer doesn't get the digits behind the point that the attribute has:** if there are two, 20 is 0.20. Use
    /// [`set_decimal`](Self::set_decimal) for attributes with exact numbers (SP24).
    pub fn set_attribute(
        &mut self,
        node: NodeId,
        attribute: &str,
        value: impl Into<AttributeValue>,
    ) -> Result<()> {
        let attribute = self.attribute_id(attribute)?;
        self.apply(Operation::SetAttribute {
            node,
            attribute,
            value: value.into(),
        })
    }

    pub fn set_string(&mut self, node: NodeId, attribute: &str, value: &str) -> Result<()> {
        self.set_attribute(node, attribute, value)
    }

    pub fn set_bool(&mut self, node: NodeId, attribute: &str, value: bool) -> Result<()> {
        self.set_attribute(node, attribute, value)
    }

    /// Set a text from pieces with formats, which is the opposite of [`NodeRef::spans`](crate::node_ref::NodeRef::spans).
    /// It replaces the whole text, also what others are typing there, so use `splice_text` and `format_text` to
    /// change a part of it.
    ///
    /// ```
    /// # use binc::{document::Document, node_id::ROOT, node_ref::Span};
    /// # Document::default().transact(|tx| {
    /// let note = tx.add(ROOT, "note")?;
    /// let train = Span::new("train").with("strong", true);
    /// tx.set_spans(note, "text", ["Take the ".into(), train, " there".into()])?;
    /// # Ok(())
    /// # })?;
    /// # Ok::<(), binc::error::Error>(())
    /// ```
    pub fn set_spans(
        &mut self,
        node: NodeId,
        attribute: &str,
        spans: impl IntoIterator<Item = impl Into<Span>>,
    ) -> Result<()> {
        let mut text = Text::new();
        for span in spans {
            let span = span.into();
            let mut formats = Formats::default();
            for (format, value) in span.formats {
                formats.set(self.attribute_id(&format)?, Some(value));
            }
            text.push(&span.text, formats);
        }
        self.set_attribute(node, attribute, text)
    }

    fn array(&self, node: NodeId, attribute: usize) -> Result<&Array> {
        let content = self.nodes.get(node);
        let content = content.ok_or(InvalidOperation::NodeNotFound(node))?;
        match content.get_attribute(attribute) {
            Some(AttributeValue::Array(array)) => Ok(array),
            _ => Err(InvalidOperation::NotAnArray.into()),
        }
    }

    /// The text or the string in an attribute
    fn text_id(&self, node: NodeId, attribute: &str) -> TextId {
        let (attribute, _) = self.find_or_next(IdKind::Attribute, attribute);
        TextId::attribute(self.nodes.resolve(node), attribute)
    }

    /// Remove characters of a [`Text`] or a string, and insert others there. Positions are in bytes. The attribute must
    /// have been set before.
    pub fn splice_text(
        &mut self,
        node: NodeId,
        attribute: &str,
        start: usize,
        remove: usize,
        insert: &str,
        inherit: Inherit,
    ) -> Result<()> {
        let text = self.text_id(node, attribute);
        self.splice(text, start, remove, insert, inherit)
    }

    /// Remove characters of the name of a node, and insert others there. Unlike with `set_name`, several people can do that
    /// at the same time.
    pub fn splice_name(
        &mut self,
        node: NodeId,
        start: usize,
        remove: usize,
        insert: &str,
    ) -> Result<()> {
        let text = TextId::name(self.nodes.resolve(node));
        self.splice(text, start, remove, insert, Inherit::None)
    }

    fn splice(
        &mut self,
        text: TextId,
        start: usize,
        remove: usize,
        insert: &str,
        inherit: Inherit,
    ) -> Result<()> {
        self.nodes.text_part(text, start, remove)?;
        if remove == 0 && insert.is_empty() {
            return Ok(());
        }
        self.apply(Operation::SpliceText {
            text,
            start,
            remove,
            insert: insert.to_string(),
            inherit,
        })
    }

    /// Move characters to the same attribute of another node, which gets an empty text first if it has none. What
    /// others type in that range at the same time goes along.
    ///
    /// This is how to split and join paragraphs that are nodes. To split one, add a node after it, and move everything from the
    /// cursor on. To join it with the one before, move everything to the end of that, and then remove the node.
    pub fn move_text(
        &mut self,
        from: NodeId,
        attribute: &str,
        start: usize,
        length: usize,
        to: NodeId,
        at: usize,
    ) -> Result<()> {
        let (from, to) = (self.text_id(from, attribute), self.text_id(to, attribute));
        self.nodes.text_part(from, start, length)?;
        self.apply(Operation::MoveText {
            from,
            start,
            length,
            to,
            at,
        })
    }

    /// Like `move_text`, for the names of nodes
    pub fn move_name(
        &mut self,
        from: NodeId,
        start: usize,
        length: usize,
        to: NodeId,
        at: usize,
    ) -> Result<()> {
        let [from, to] = [from, to].map(|node| TextId::name(self.nodes.resolve(node)));
        self.apply(Operation::MoveText {
            from,
            start,
            length,
            to,
            at,
        })
    }

    /// Set a format of characters of a text, or remove it. Does nothing if all of them have that already.
    pub fn format_text(
        &mut self,
        node: NodeId,
        attribute: &str,
        start: usize,
        length: usize,
        format: &str,
        value: Option<AttributeValue>,
    ) -> Result<()> {
        let text = self.text_id(node, attribute);
        let part = self.nodes.text_part(text, start, length)?;
        let (id, exists) = self.find_or_next(IdKind::Attribute, format);
        let is_set = |formats: &Formats| exists && formats.get(id).is_some();
        let is_done = part.runs().iter().all(|(_, formats)| match &value {
            Some(value) => is_set(formats) && is_same_value(formats.get(id), Some(value)),
            None => !is_set(formats),
        });
        if is_done {
            return Ok(());
        }
        let format = self.attribute_id(format)?;
        self.apply(Operation::FormatText {
            text,
            start,
            length,
            format,
            value,
        })
    }

    /// Replace the elements of an array from a position on, in every dimension. The new elements have the same
    /// type and number of dimensions. In a shared document, everything that is in one operation has to fit into a
    /// message, so set a large array to zeros first, and then fill it in several transactions.
    pub fn update_array(
        &mut self,
        node: NodeId,
        attribute: &str,
        start: &[usize],
        elements: &Array,
    ) -> Result<()> {
        let (attribute, _) = self.find_or_next(IdKind::Attribute, attribute);
        let node = self.nodes.resolve(node);
        self.array(node, attribute)?;
        self.apply(Operation::UpdateArray {
            node,
            attribute,
            element: elements.element(),
            start: start.to_vec(),
            size: elements.size().to_vec(),
            data: Data::pack(elements),
        })
    }

    /// Remove elements of an array along one dimension, the axis, and insert others there. Those have the size of
    /// the array in all other dimensions.
    pub fn splice_array(
        &mut self,
        node: NodeId,
        attribute: &str,
        axis: usize,
        start: usize,
        remove: usize,
        elements: &Array,
    ) -> Result<()> {
        let (attribute, _) = self.find_or_next(IdKind::Attribute, attribute);
        let node = self.nodes.resolve(node);
        let array = self.array(node, attribute)?;
        let sizes = array.size().iter().zip(elements.size()).enumerate();
        let has_same_size = array.size().len() == elements.size().len()
            && sizes.into_iter().all(|(i, (a, b))| i == axis || a == b);
        if !has_same_size || axis >= elements.size().len() {
            let reason = "the new elements don't have the same size in the other dimensions";
            return Err(InvalidOperation::Array(reason).into());
        }
        self.apply(Operation::SpliceArray {
            node,
            attribute,
            element: elements.element(),
            splice: Splice {
                axis,
                start,
                remove,
                insert: elements.size()[axis],
                data: Data::pack(elements),
            },
        })
    }

    /// Remove elements of an array along one dimension, the axis. With 0, these are rows.
    pub fn cut_array(
        &mut self,
        node: NodeId,
        attribute: &str,
        axis: usize,
        range: Range<usize>,
    ) -> Result<()> {
        let (id, _) = self.find_or_next(IdKind::Attribute, attribute);
        let array = self.array(self.nodes.resolve(node), id)?;
        let mut size = array.size().to_vec();
        let is_inside = |size: &usize| range.start <= range.end && range.end <= *size;
        if !size.get(axis).is_some_and(is_inside) {
            return Err(InvalidOperation::Array("the range is outside of the array").into());
        }
        if range.is_empty() {
            return Ok(());
        }
        size[axis] = 0;
        let nothing = Array::zeros(array.element(), &size)?;
        self.splice_array(node, attribute, axis, range.start, range.len(), &nothing)
    }

    /// Does nothing if the node doesn't have the attribute
    pub fn remove_attribute(&mut self, node: NodeId, attribute: &str) -> Result<()> {
        let (attribute, exists) = self.find_or_next(IdKind::Attribute, attribute);
        let node = self.nodes.resolve(node);
        let content = self.nodes.get(node);
        let content = content.ok_or(InvalidOperation::NodeNotFound(node))?;
        if !exists || content.get_attribute(attribute).is_none() {
            return Ok(());
        }
        self.apply(Operation::RemoveAttribute { node, attribute })
    }

    /// Set a number together with what it is measured in (SP21). **Use this for every change of a number that has a unit,** also
    /// if that stays the same: if two people change it at once, the later one wins with both. Otherwise, one's number could
    /// end up with the other's unit.
    pub fn set_attribute_with_unit(
        &mut self,
        node: NodeId,
        attribute: &str,
        value: impl Into<AttributeValue>,
        unit: impl Into<Unit>,
    ) -> Result<()> {
        self.set_attribute(node, attribute, value)?;
        self.set_unit(node, attribute, unit)
    }

    /// Set an exact number, such as an amount of money, together with what it is measured in (SP24). The number is stored as
    /// a whole one, and the unit says how many digits are behind the point. `unit` can be empty.
    ///
    /// ```
    /// use binc::document::Document;
    /// use binc::node_id::ROOT;
    /// use binc::unit::Decimal;
    ///
    /// let mut doc = Document::default();
    /// doc.transact(|tx| tx.set_decimal(ROOT, "price", "19.99".parse().unwrap(), "EUR"))?;
    /// let root = doc.nodes.node(ROOT).unwrap();
    /// assert_eq!(root.get::<Decimal>("price").unwrap().to_string(), "19.99");
    /// assert_eq!(root.get::<f64>("price"), Some(19.99));
    /// # Ok::<(), binc::error::Error>(())
    /// ```
    pub fn set_decimal(
        &mut self,
        node: NodeId,
        attribute: &str,
        number: Decimal,
        unit: &str,
    ) -> Result<()> {
        let value = number.to_value().ok_or(InvalidOperation::TooLarge)?;
        self.set_attribute_with_unit(node, attribute, value, Unit::new(unit, number.digits()))
    }

    /// Say what a number or an array is measured in (SP21): a code of [UCUM](https://ucum.org/ucum) such as `kg`, `Cel` or
    /// `m/s`, or of ISO 4217 for money, such as `EUR`. An empty one is none. The attribute must have been set before, and the
    /// unit stays when it is set again. The number isn't converted.
    pub fn set_unit(&mut self, node: NodeId, attribute: &str, unit: impl Into<Unit>) -> Result<()> {
        let (attribute, exists) = self.find_or_next(IdKind::Attribute, attribute);
        let node = self.nodes.resolve(node);
        let content = self.nodes.get(node);
        let content = content.ok_or(InvalidOperation::NodeNotFound(node))?;
        if !exists || content.get_attribute(attribute).is_none() {
            return Err(InvalidOperation::AttributeNotFound(attribute).into());
        }
        self.apply(Operation::SetUnit {
            node,
            attribute,
            unit: unit.into(),
        })
    }

    pub fn set_tag(&mut self, node: NodeId, tag: &str) -> Result<()> {
        let tag = self.tag_id(tag)?;
        self.apply(Operation::SetTag { node, tag })
    }

    pub fn remove_tag(&mut self, node: NodeId, tag: &str) -> Result<()> {
        let tag = self.tag_id(tag)?;
        self.apply(Operation::RemoveTag { node, tag })
    }

    fn comment(&self, id: CommentId) -> Result<&Comment> {
        let comment = self.nodes.comment(id);
        Ok(comment.ok_or(InvalidOperation::CommentNotFound(id))?)
    }

    /// Add a comment to a node, or to the root for the document as a whole. With a parent, it is an answer to that
    /// one, which has to be on the same node. The time is in milliseconds since 1970-01-01 UTC. If somebody has logged
    /// in to a server, that sets the author.
    pub fn add_comment(
        &mut self,
        node: NodeId,
        parent: Option<CommentId>,
        time: u64,
        author: &str,
        text: &str,
    ) -> Result<CommentId> {
        let id = CommentId::new(self.nodes.next_id(IdKind::Comment));
        self.apply(Operation::AddComment {
            id,
            node,
            parent,
            time,
            author: author.to_string(),
            text: text.to_string(),
        })?;
        Ok(id)
    }

    /// Change the text of a comment. Applications should only offer this for comments of the user.
    pub fn set_comment_text(&mut self, id: CommentId, time: u64, text: &str) -> Result<()> {
        if self.comment(id)?.text == text {
            return Ok(());
        }
        let text = text.to_string();
        self.apply(Operation::SetCommentText { id, time, text })
    }

    /// Mark a comment as settled, together with the answers below it, or open it again
    pub fn resolve_comment(&mut self, id: CommentId, is_resolved: bool) -> Result<()> {
        if self.comment(id)?.is_resolved == is_resolved {
            return Ok(());
        }
        self.apply(Operation::ResolveComment { id, is_resolved })
    }

    /// Remove a comment. Answers to it stay.
    pub fn remove_comment(&mut self, id: CommentId) -> Result<()> {
        if self.comment(id)?.is_removed {
            return Ok(());
        }
        self.apply(Operation::RemoveComment {
            id,
            is_removed: true,
        })
    }

    /// The id of the source that is another document (SP17), which is added if needed. The document is its `binc.id`. The
    /// address can be relative to that of this document. An existing source stays as it is, see `set_source`.
    ///
    /// Then `set_attribute` with a [`Reference`](crate::source::Reference) refers to a node of it.
    pub fn add_source(&mut self, document: Uuid, name: &str, address: &str) -> Result<usize> {
        if let Some(id) = self.nodes.find_source(document) {
            return Ok(id);
        }
        let id = self.nodes.next_id(IdKind::Source);
        let source = Source {
            document,
            name: name.to_string(),
            address: address.to_string(),
        };
        self.apply(Operation::SetSource { id, source })?;
        Ok(id)
    }

    /// Change the name and the address of a source
    pub fn set_source(&mut self, id: usize, name: &str, address: &str) -> Result<()> {
        let source = self.nodes.source(id);
        let source = source.ok_or(InvalidOperation::SourceNotFound(id))?;
        if (source.name.as_str(), source.address.as_str()) == (name, address) {
            return Ok(());
        }
        let source = Source {
            document: source.document,
            name: name.to_string(),
            address: address.to_string(),
        };
        self.apply(Operation::SetSource { id, source })
    }

    /// The id of a type, which is defined if needed. An empty name is the undefined type.
    pub fn type_id(&mut self, name: &str) -> Result<usize> {
        if name.is_empty() {
            return Ok(0);
        }
        let (id, exists) = self.find_or_next(IdKind::Type, name);
        if !exists {
            let name = name.to_string();
            self.apply(Operation::DefineTypeName { id, name })?;
        }
        Ok(id)
    }

    /// The id of an attribute, which is defined if needed
    pub fn attribute_id(&mut self, name: &str) -> Result<usize> {
        let (id, exists) = self.find_or_next(IdKind::Attribute, name);
        if !exists {
            let name = name.to_string();
            self.apply(Operation::DefineAttributeName { id, name })?;
        }
        Ok(id)
    }

    /// The id of a tag, which is defined if needed
    pub fn tag_id(&mut self, name: &str) -> Result<usize> {
        let (id, exists) = self.find_or_next(IdKind::Tag, name);
        if !exists {
            let name = name.to_string();
            self.apply(Operation::DefineTagName { id, name })?;
        }
        Ok(id)
    }

    /// The id with a name, or a new one, and whether it exists
    fn find_or_next(&self, kind: IdKind, name: &str) -> (usize, bool) {
        match self.nodes.names(kind).and_then(|n| n.get_index(name)) {
            Some(id) => (id, true),
            None => (self.nodes.next_id(kind), false),
        }
    }
}
