use crate::alias::{IdKind, defined_name};
use crate::attributes::AttributeValue;
use crate::error::{Error, InvalidOperation};
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::operation::Operation;
use crate::place::{Place, place_of, set_index};
use crate::reverse::{
    Before, Position, Step, changed_node, has_same_content, is_same_value, is_still_set, reverse,
    unset_attribute,
};
use std::collections::BTreeMap;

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
    recording: Option<Recording>,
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
            && let Some(Step::Remove { node, .. }) = self
                .steps
                .as_mut()
                .and_then(|steps| steps.get_mut(index))
                .and_then(|steps| steps.first_mut())
            && let Some(now) = nodes.get(id)
        {
            *node = now.clone();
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
            recording: record.then(|| Recording {
                steps: Some(vec![]),
                added: BTreeMap::new(),
            }),
        }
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

    /// Make a step of undoing or redoing. It is left out if others have changed the same thing since, or if they
    /// made it impossible.
    pub(crate) fn apply_step(&mut self, step: Step) -> Result<()> {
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
            } => {
                let node = self.nodes.resolve(node);
                let attribute = self.nodes.resolve_id(IdKind::Attribute, attribute);
                let content = self.nodes.get(node);
                let content = content.ok_or(InvalidOperation::NodeNotFound(node))?;
                if !is_same_value(content.get_attribute(attribute), from.as_ref()) {
                    return Ok(());
                }
                if let Some(value) = to {
                    self.apply(Operation::SetAttribute {
                        node,
                        attribute,
                        value,
                    })?;
                    return Ok(());
                }
                let operations = unset_attribute(self.nodes, node, attribute)
                    .ok_or(InvalidOperation::RootNode)?;
                for operation in operations {
                    self.apply_checked(operation)?;
                }
                self.record(Some(vec![Step::SetAttribute {
                    node,
                    attribute,
                    to: from,
                    from: None,
                }]));
                Ok(())
            }
            Step::SetTags {
                node,
                tag,
                to,
                from,
            } => self.set_tags(node, tag, to, from),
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
            Step::Remove { node, parent } => {
                let id = self.nodes.resolve(node.id);
                let now = self.nodes.get(id);
                let now = now.ok_or(InvalidOperation::NodeNotFound(id))?;
                let is_unchanged = now.children.is_empty()
                    && now.parent == Some(self.nodes.resolve(parent))
                    && has_same_content(&node, now, self.nodes);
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

    fn set_tags(
        &mut self,
        node: NodeId,
        tag: usize,
        mut to: Vec<usize>,
        mut from: Vec<usize>,
    ) -> Result<()> {
        let node = self.nodes.resolve(node);
        let tag = self.nodes.resolve_id(IdKind::Tag, tag);
        for tag in to.iter_mut().chain(&mut from) {
            *tag = self.nodes.resolve_id(IdKind::Tag, *tag);
        }
        let now = self.nodes.get(node);
        let now = now
            .ok_or(InvalidOperation::NodeNotFound(node))?
            .tags
            .clone();
        let without =
            |tags: &[usize]| -> Vec<usize> { tags.iter().copied().filter(|t| *t != tag).collect() };
        let has = |tags: &[usize]| tags.contains(&tag);

        if now == from && without(&now) == to {
            self.apply(Operation::RemoveTag { node, tag })
        } else if now == from {
            // Set all of them again, because their order matters
            for tag in now {
                self.apply(Operation::RemoveTag { node, tag })?;
            }
            for tag in to {
                self.apply(Operation::SetTag { node, tag })?;
            }
            Ok(())
        } else if has(&now) == has(&from) && has(&to) != has(&from) {
            self.apply(match has(&to) {
                true => Operation::SetTag { node, tag },
                false => Operation::RemoveTag { node, tag },
            })
        } else {
            Ok(())
        }
    }

    /// The nodes, including the edits made so far
    pub fn nodes(&self) -> &NodeStore {
        self.nodes
    }

    /// Whether nothing has been changed so far
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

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
        self.places.extend(place.flatten());
        self.operations.push(operation);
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

    pub fn set_tag(&mut self, node: NodeId, tag: &str) -> Result<()> {
        let tag = self.tag_id(tag)?;
        self.apply(Operation::SetTag { node, tag })
    }

    pub fn remove_tag(&mut self, node: NodeId, tag: &str) -> Result<()> {
        let tag = self.tag_id(tag)?;
        self.apply(Operation::RemoveTag { node, tag })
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
