//! Edits that reverse other edits. Used to undo in a shared document, where the journal can only grow.

use crate::alias::{AliasMap, IdKind, defined_name};
use crate::array::{Array, Data, Splice};
use crate::attributes::{AttributeEntry, AttributeValue};
use crate::comments::CommentId;
use crate::moved::Moved;
use crate::node_id::NodeId;
use crate::node_store::{Node, NodeStore};
use crate::operation::Operation;
use crate::place::Place;
use crate::shift::{Movable, Shift, cross, is_same};
use crate::source::Source;
use crate::text::Text;

/// A step of undoing or redoing a transaction. It can be made much later than it was planned, when the document
/// has also been changed by others. So each step knows what the transaction did, and is only made as long as
/// that is still there: undo never overwrites a later change by someone else.
#[derive(Debug, Clone)]
pub(crate) enum Step {
    /// Set a name or a type, unless it is not what `undoes` has set any more
    Set {
        operation: Operation,
        undoes: Operation,
    },
    /// Set or remove an attribute, unless its value is not `from` any more
    SetAttribute {
        node: NodeId,
        attribute: usize,
        to: Option<AttributeValue>,
        from: Option<AttributeValue>,
    },
    Array(ArrayStep),
    /// Replace characters of a text. Others may have changed it since, and then the position is moved past that, so this only
    /// removes what is still there of what the transaction inserted.
    SpliceText {
        node: NodeId,
        attribute: usize,
        start: usize,
        remove: usize,
        insert: Text,
    },
    /// Set a format of characters of a text, where it is still `from`
    FormatText {
        node: NodeId,
        attribute: usize,
        start: usize,
        length: usize,
        format: usize,
        to: Option<AttributeValue>,
        from: Option<AttributeValue>,
    },
    /// Set or remove a tag. There is nothing to do if somebody else has done that since.
    SetTag {
        node: NodeId,
        tag: usize,
        is_set: bool,
    },
    Move {
        id: NodeId,
        to: Position,
        from: Position,
    },
    /// Remove a node that was added, unless others changed it, put something into it, or wrote a comment. This has the node as
    /// the transaction left it.
    Remove {
        node: Node,
        /// Those on the node that are not removed
        comments: Vec<CommentId>,
        parent: NodeId,
    },
    /// Add a node that was removed, with everything below it
    Add {
        operations: Vec<Operation>,
        position: Position,
    },
    /// Set the time and the text of a comment, unless somebody else has done that since
    SetCommentText {
        id: CommentId,
        to: (u64, String),
        from: (u64, String),
    },
    ResolveComment {
        id: CommentId,
        is_resolved: bool,
    },
    /// Remove or restore a comment. The text is what it had when it was added or removed, and it is only removed while
    /// it still has that.
    RemoveComment {
        id: CommentId,
        is_removed: bool,
        text: String,
    },
}

impl Movable for Step {
    fn shift(&self, aliases: &AliasMap) -> Option<Shift> {
        let Step::SpliceText {
            node,
            attribute,
            start,
            remove,
            insert,
        } = self
        else {
            return None;
        };
        let mut shift = Shift {
            node: *node,
            attribute: *attribute,
            start: *start,
            remove: *remove,
            insert: insert.len(),
        };
        shift.resolve(aliases);
        Some(shift)
    }

    fn replaces(&self, shift: &Shift, aliases: &AliasMap) -> bool {
        match self {
            Step::SetAttribute {
                node, attribute, ..
            } => is_same(shift, *node, *attribute, aliases),
            _ => false,
        }
    }

    fn is_in(&self, shift: &Shift, aliases: &AliasMap) -> bool {
        match self {
            Step::SpliceText {
                node, attribute, ..
            }
            | Step::FormatText {
                node, attribute, ..
            } => is_same(shift, *node, *attribute, aliases),
            _ => false,
        }
    }

    fn moved(self, shift: &Shift) -> Vec<Step> {
        match self {
            Step::SpliceText {
                node,
                attribute,
                start,
                remove,
                insert,
            } => {
                let own = Shift {
                    start,
                    remove,
                    insert: insert.len(),
                    ..*shift
                };
                let mut insert = Some(insert);
                let parts = own.past(shift, true).into_iter();
                let steps = parts.map(|part| Step::SpliceText {
                    node,
                    attribute,
                    start: part.start,
                    remove: part.remove,
                    insert: insert.take_if(|_| part.has_insert).unwrap_or_default(),
                });
                let is_something = |step: &Step| match step {
                    Step::SpliceText { remove, insert, .. } => *remove > 0 || !insert.is_empty(),
                    _ => true,
                };
                steps.filter(is_something).collect()
            }
            Step::FormatText {
                node,
                attribute,
                start,
                length,
                format,
                to,
                from,
            } => {
                let range = shift.range(start..start + length);
                if range.is_empty() {
                    return vec![];
                }
                vec![Step::FormatText {
                    node,
                    attribute,
                    start: range.start,
                    length: range.len(),
                    format,
                    to,
                    from,
                }]
            }
            other => vec![other],
        }
    }
}

/// Put back what was in a part of an array
#[derive(Debug, Clone)]
pub(crate) struct ArrayStep {
    node: NodeId,
    attribute: usize,
    /// The axis for a splice, and `None` for an update
    axis: Option<usize>,
    start: Vec<usize>,
    to: Array,
    from: Array,
    /// The size of the whole array after the edit
    size: Vec<usize>,
    /// Whether somebody else has moved elements of the array since, so the position is not known any more
    is_lost: bool,
}

/// Give up the steps whose positions are not known any more after others have changed arrays or replaced texts
pub(crate) fn forget_positions<'a>(
    steps: impl IntoIterator<Item = &'a mut Step>,
    moved: &Moved,
    resolve: impl Fn(IdKind, usize) -> usize,
) {
    for step in steps {
        let is_moved = |node: NodeId, attribute: usize| {
            let node = NodeId::new(resolve(IdKind::Node, node.index()));
            moved.contains(node, resolve(IdKind::Attribute, attribute))
        };
        match step {
            Step::Array(step) => step.is_lost |= is_moved(step.node, step.attribute),
            Step::SpliceText {
                node,
                attribute,
                remove,
                insert,
                ..
            } if is_moved(*node, *attribute) => (*remove, *insert) = (0, Text::new()),
            Step::FormatText {
                node,
                attribute,
                length,
                ..
            } if is_moved(*node, *attribute) => *length = 0,
            _ => {}
        }
    }
}

/// Move the positions in the steps of several transactions past changes that others have made. The steps are in the order
/// in which they are going to be made. Returns what becomes of the changes if they are made after all of that instead.
pub(crate) fn shift_steps<'a, S: StepList + 'a>(
    transactions: impl IntoIterator<Item = &'a mut S>,
    shifts: &[Shift],
    aliases: &AliasMap,
) -> Vec<Shift> {
    let mut shifts = shifts.to_vec();
    for transaction in transactions {
        if shifts.is_empty() {
            break;
        }
        if let Some(steps) = transaction.steps() {
            shifts = cross(steps, shifts, aliases);
        }
    }
    shifts
}

/// Steps are left out if they are not possible any more. Those of earlier transactions, which come next, have positions in
/// texts and arrays as if all had been made, so they have to be corrected or given up.
pub(crate) struct Difference {
    planned: Vec<Shift>,
    done: Vec<Shift>,
    /// The arrays in which elements should have been inserted or removed
    arrays: Vec<(NodeId, usize)>,
    arrays_done: Vec<(NodeId, usize)>,
}

impl Difference {
    pub fn new(steps: &[Step], aliases: &AliasMap) -> Difference {
        let array = |step: &Step| match step {
            Step::Array(step) if step.moves_elements() => {
                let node = aliases.resolve(IdKind::Node, step.node.index());
                let attribute = aliases.resolve(IdKind::Attribute, step.attribute);
                Some((NodeId::new(node), attribute))
            }
            _ => None,
        };
        Difference {
            planned: steps.iter().filter_map(|s| s.shift(aliases)).collect(),
            done: vec![],
            arrays: steps.iter().filter_map(array).collect(),
            arrays_done: vec![],
        }
    }

    /// Somebody has given up what the steps would reverse, which did `shifts` in texts. In arrays it is the same.
    pub fn instead_of(steps: &[Step], shifts: Vec<Shift>, aliases: &AliasMap) -> Difference {
        let planned = Difference::new(steps, aliases);
        Difference {
            done: shifts,
            arrays_done: planned.arrays.clone(),
            ..planned
        }
    }

    pub fn set_done(&mut self, operations: &[Operation], aliases: &AliasMap) {
        let operations = operations.iter();
        self.done = operations
            .clone()
            .filter_map(|o| o.shift(aliases))
            .collect();
        let array = |operation: &Operation| match operation {
            Operation::SpliceArray {
                node, attribute, ..
            } => {
                let node = aliases.resolve(IdKind::Node, node.index());
                let attribute = aliases.resolve(IdKind::Attribute, *attribute);
                Some((NodeId::new(node), attribute))
            }
            _ => None,
        };
        self.arrays_done = operations.filter_map(array).collect();
    }

    pub fn correct<S: StepList>(&self, earlier: &mut [S], aliases: &AliasMap) {
        let Difference { planned, done, .. } = self;
        let same = planned.iter().zip(done).take_while(|(a, b)| a == b);
        let same = same.count();
        let undone = planned[same..].iter().rev().map(|shift| shift.inverse());
        let shifts: Vec<_> = undone.chain(done[same..].iter().copied()).collect();
        shift_steps(earlier.iter_mut().rev(), &shifts, aliases);

        if self.arrays != self.arrays_done {
            let mut moved = Moved::default();
            for (node, attribute) in &self.arrays {
                moved.note_array(*node, *attribute);
            }
            let steps = earlier.iter_mut().filter_map(StepList::steps).flatten();
            forget_positions(steps, &moved, |kind, id| aliases.resolve(kind, id));
        }
    }
}

pub(crate) trait StepList {
    /// `None` if the transaction can't be reversed
    fn steps(&mut self) -> Option<&mut Vec<Step>>;
}

impl StepList for Vec<Step> {
    fn steps(&mut self) -> Option<&mut Vec<Step>> {
        Some(self)
    }
}

impl StepList for Option<Vec<Step>> {
    fn steps(&mut self) -> Option<&mut Vec<Step>> {
        self.as_mut()
    }
}

impl ArrayStep {
    fn moves_elements(&self) -> bool {
        // Also if as many are inserted, because those are others
        self.axis.is_some()
    }

    /// Whether the positions in this are not known any more if the other one is left out, which comes first
    pub fn relies_on(&self, other: &ArrayStep) -> bool {
        other.moves_elements() && (self.node, self.attribute) == (other.node, other.attribute)
    }

    pub fn give_up(&mut self) {
        self.is_lost = true;
    }

    /// `None` if the array has another size now, or other elements in this part, because somebody else has
    /// changed it since
    pub fn operation(&self, nodes: &NodeStore) -> Option<Operation> {
        let node = nodes.resolve(self.node);
        let attribute = nodes.resolve_id(IdKind::Attribute, self.attribute);
        let Some(AttributeValue::Array(now)) = nodes.get(node)?.get_attribute(attribute) else {
            return None;
        };
        let is_same = !self.is_lost
            && now.size() == self.size
            && now.element() == self.from.element()
            && now.range(&self.start, self.from.size()).ok()? == self.from;
        if !is_same {
            return None;
        }
        let element = self.to.element();
        let data = Data::pack(&self.to);
        Some(match self.axis {
            Some(axis) => Operation::SpliceArray {
                node,
                attribute,
                element,
                splice: Splice {
                    axis,
                    start: self.start[axis],
                    remove: self.from.size()[axis],
                    insert: self.to.size()[axis],
                    data,
                },
            },
            None => Operation::UpdateArray {
                node,
                attribute,
                element,
                start: self.start.clone(),
                size: self.to.size().to_vec(),
                data,
            },
        })
    }
}

fn array_of(nodes: &NodeStore, node: NodeId, attribute: usize) -> Option<&Array> {
    match nodes.get(node)?.get_attribute(attribute) {
        Some(AttributeValue::Array(array)) => Some(array),
        _ => None,
    }
}

/// Where a node is. An index alone is not enough, since others can add and remove siblings.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Position {
    pub parent: NodeId,
    pub index: usize,
    pub previous: Option<NodeId>,
    pub next: Option<NodeId>,
}

impl Position {
    /// `None` for the root
    pub fn of(nodes: &NodeStore, id: NodeId) -> Option<Position> {
        let id = nodes.resolve(id);
        let parent = nodes.get(id)?.parent?;
        let siblings = &nodes.get(parent)?.children;
        let index = siblings.iter().position(|c| *c == id)?;
        Some(Position {
            parent,
            index,
            previous: index.checked_sub(1).map(|i| siblings[i]),
            next: siblings.get(index + 1).copied(),
        })
    }

    /// Next to a sibling that it had. `None` if both are gone, and then the index counts.
    pub fn place(&self, nodes: &NodeStore, id: NodeId) -> Option<Place> {
        let siblings = &nodes.get(self.parent)?.children;
        let find = |sibling: Option<NodeId>| {
            let sibling = nodes.resolve(sibling?);
            siblings.iter().position(|c| *c == sibling)
        };
        if self.previous.is_none() {
            return Some(Place::First);
        }
        if let Some(index) = find(self.previous) {
            return Some(Place::After(siblings[index]));
        }
        let before = &siblings[..find(self.next)?];
        let id = nodes.resolve(id);
        let previous = before.iter().rev().find(|c| **c != id);
        Some(previous.map_or(Place::First, |c| Place::After(*c)))
    }

    /// Whether a node has not been moved since it was here. Then it has the same parent, and also a neighbour
    /// that it had, unless others added or removed some on both sides.
    pub fn is_still(&self, nodes: &NodeStore, id: NodeId) -> bool {
        let same = |a: Option<NodeId>, b: Option<NodeId>| {
            a.map(|id| nodes.resolve(id)) == b.map(|id| nodes.resolve(id))
        };
        Position::of(nodes, id).is_some_and(|now| {
            now.parent == nodes.resolve(self.parent)
                && (same(now.previous, self.previous) || same(now.next, self.next))
        })
    }
}

/// The steps for two single edits of the same thing that were merged into one: undo goes back to before the
/// first, as long as the result of the second is still there
pub(crate) fn merge(first: &mut Option<Vec<Step>>, second: Option<Vec<Step>>) {
    if let (Some(first), Some(second)) = (first.as_mut(), second.as_ref())
        && let [Step::SpliceText { .. }] = second.as_slice()
    {
        return merge_typing(first, second[0].clone());
    }
    if let (Some([first]), Some(second)) = (first.as_deref_mut(), second)
        && let Some(second) = second.into_iter().next()
    {
        first.merge(second);
    }
}

/// Reverse the last edit of a text before the others
fn merge_typing(steps: &mut Vec<Step>, last: Step) {
    if let (
        Some(Step::SpliceText {
            node,
            attribute,
            start,
            remove,
            insert,
        }),
        Step::SpliceText {
            node: last_node,
            attribute: last_attribute,
            start: last_start,
            remove: last_remove,
            insert: last_insert,
        },
    ) = (steps.first_mut(), &last)
        && (*node, *attribute) == (*last_node, *last_attribute)
    {
        if last_insert.is_empty() && *last_start == *start + *remove {
            *remove += last_remove;
            return;
        }
        if *last_remove == 0 && *remove == 0 {
            if *start == *last_start + last_insert.len() {
                let mut joined = last_insert.clone();
                joined.append(insert);
                (*start, *insert) = (*last_start, joined);
                return;
            }
            if start == last_start {
                insert.append(last_insert);
                return;
            }
        }
    }
    steps.insert(0, last);
}

impl Step {
    fn merge(&mut self, later: Step) {
        match (self, later) {
            (Step::Set { undoes, .. }, Step::Set { undoes: new, .. }) => *undoes = new,
            (Step::SetAttribute { from, .. }, Step::SetAttribute { from: new, .. }) => *from = new,
            (Step::Move { from, .. }, Step::Move { from: new, .. }) => *from = new,
            (Step::SetCommentText { from, .. }, Step::SetCommentText { from: new, .. }) => {
                *from = new;
            }
            _ => {}
        }
    }
}

/// The step that reverses an operation, which has been applied between the two states. `None` if that is not
/// possible, and an empty list if there is nothing to do.
///
/// A name or a source that is defined for the first time stays defined, since others may already use it.
pub(crate) fn reverse(
    operation: &Operation,
    before: &Before,
    after: &NodeStore,
) -> Option<Vec<Step>> {
    let set = |reverse| Step::Set {
        operation: reverse,
        undoes: operation.clone(),
    };
    let step = match (operation, before) {
        (Operation::AddNode { id, parent, .. }, _) => Step::Remove {
            node: after.get(*id)?.clone(),
            comments: comments_on(after, *id),
            parent: *parent,
        },
        (Operation::RemoveNode { .. }, Before::Subtree(operations, position)) => Step::Add {
            operations: operations.clone(),
            position: position.clone(),
        },
        (Operation::MoveNode { id, .. }, Before::Position(position)) => Step::Move {
            id: *id,
            to: position.clone(),
            from: Position::of(after, *id)?,
        },
        (Operation::SetType { node, .. }, Before::Type(type_id)) => set(Operation::SetType {
            node: *node,
            type_id: type_id.unwrap_or(0),
        }),
        (Operation::SetName { node, .. }, Before::Name(name)) => set(Operation::SetName {
            node: *node,
            name: name.clone().unwrap_or_default(),
        }),
        (
            Operation::SetAttribute {
                node,
                attribute,
                value,
            },
            Before::Attribute(old),
        ) => Step::SetAttribute {
            node: *node,
            attribute: *attribute,
            to: old.clone(),
            from: Some(value.clone()),
        },
        (
            Operation::SetArray {
                node, attribute, ..
            },
            Before::Attribute(old),
        ) => Step::SetAttribute {
            node: *node,
            attribute: *attribute,
            to: old.clone(),
            from: after.get(*node)?.get_attribute(*attribute).cloned(),
        },
        (
            Operation::UpdateArray {
                node,
                attribute,
                start,
                size,
                ..
            },
            Before::Elements(old),
        ) => {
            let now = array_of(after, *node, *attribute)?;
            Step::Array(ArrayStep {
                node: *node,
                attribute: *attribute,
                axis: None,
                start: start.clone(),
                to: old.clone(),
                from: now.range(start, size).ok()?,
                size: now.size().to_vec(),
                is_lost: false,
            })
        }
        (
            Operation::SpliceArray {
                node,
                attribute,
                splice,
                ..
            },
            Before::Elements(old),
        ) => {
            let now = array_of(after, *node, *attribute)?;
            let mut start = vec![0; now.size().len()];
            start[splice.axis] = splice.start;
            Step::Array(ArrayStep {
                node: *node,
                attribute: *attribute,
                axis: Some(splice.axis),
                start,
                to: old.clone(),
                from: now.slice(splice.axis, splice.start, splice.insert).ok()?,
                size: now.size().to_vec(),
                is_lost: false,
            })
        }
        (
            Operation::SpliceText {
                node,
                attribute,
                start,
                insert,
                ..
            },
            Before::Text(removed),
        ) => Step::SpliceText {
            node: *node,
            attribute: *attribute,
            start: *start,
            remove: insert.len(),
            insert: removed.clone(),
        },
        (
            Operation::FormatText {
                node,
                attribute,
                start,
                format,
                value,
                ..
            },
            Before::Text(old),
        ) => {
            let runs = old.runs().into_iter();
            let runs = runs.map(|(range, formats)| (range, formats.get(*format).cloned()));
            let changed = runs.filter(|(_, old)| !is_same_value(old.as_ref(), value.as_ref()));
            let steps = changed.map(|(range, old)| Step::FormatText {
                node: *node,
                attribute: *attribute,
                start: start + range.start,
                length: range.len(),
                format: *format,
                to: old,
                from: value.clone(),
            });
            return Some(steps.collect());
        }
        (Operation::RemoveAttribute { node, attribute }, Before::Attribute(old)) => {
            if old.is_none() {
                return Some(vec![]);
            }
            Step::SetAttribute {
                node: *node,
                attribute: *attribute,
                to: old.clone(),
                from: None,
            }
        }
        (
            Operation::SetTag { node, tag } | Operation::RemoveTag { node, tag },
            Before::Tag(was_set),
        ) => {
            if *was_set == matches!(operation, Operation::SetTag { .. }) {
                return Some(vec![]);
            }
            Step::SetTag {
                node: *node,
                tag: *tag,
                is_set: *was_set,
            }
        }
        (_, Before::DefinedName(None) | Before::Source(None)) => return Some(vec![]),
        (Operation::DefineTypeName { id, .. }, Before::DefinedName(Some(name))) => {
            set(Operation::DefineTypeName {
                id: *id,
                name: name.clone(),
            })
        }
        (Operation::DefineAttributeName { id, .. }, Before::DefinedName(Some(name))) => {
            set(Operation::DefineAttributeName {
                id: *id,
                name: name.clone(),
            })
        }
        (Operation::DefineTagName { id, .. }, Before::DefinedName(Some(name))) => {
            set(Operation::DefineTagName {
                id: *id,
                name: name.clone(),
            })
        }
        (Operation::SetSource { id, .. }, Before::Source(Some(source))) => {
            set(Operation::SetSource {
                id: *id,
                source: source.clone(),
            })
        }
        (Operation::AddComment { id, text, .. }, _) => Step::RemoveComment {
            id: *id,
            is_removed: true,
            text: text.clone(),
        },
        (Operation::SetCommentText { id, time, text }, Before::CommentText(edited, old)) => {
            Step::SetCommentText {
                id: *id,
                to: (*edited, old.clone()),
                from: (*time, text.clone()),
            }
        }
        (Operation::ResolveComment { id, is_resolved }, Before::Flag(was_resolved)) => {
            if is_resolved == was_resolved {
                return Some(vec![]);
            }
            Step::ResolveComment {
                id: *id,
                is_resolved: *was_resolved,
            }
        }
        (Operation::RemoveComment { id, is_removed }, Before::Flag(was_removed)) => {
            if is_removed == was_removed {
                return Some(vec![]);
            }
            Step::RemoveComment {
                id: *id,
                is_removed: *was_removed,
                text: after.comment(*id)?.text.clone(),
            }
        }
        _ => return None,
    };
    Some(vec![step])
}

/// What an operation is about to change
pub(crate) enum Before {
    /// Nothing that `reverse` has to know, or it can't be reversed
    Nothing,
    Subtree(Vec<Operation>, Position),
    Position(Position),
    Type(Option<usize>),
    Name(Option<String>),
    Attribute(Option<AttributeValue>),
    /// The part of an array
    Elements(Array),
    /// The part of a text
    Text(Text),
    Tag(bool),
    DefinedName(Option<String>),
    Source(Option<Source>),
    /// The time of the last change, and the text
    CommentText(u64, String),
    /// Whether a comment is resolved or removed
    Flag(bool),
}

impl Before {
    pub fn new(operation: &Operation, nodes: &NodeStore) -> Before {
        Self::find(operation, nodes).unwrap_or(Before::Nothing)
    }

    fn find(operation: &Operation, nodes: &NodeStore) -> Option<Before> {
        if let Some((kind, id, _)) = defined_name(operation) {
            let name = nodes.names(kind).and_then(|n| n.get(id));
            return Some(Before::DefinedName(name.map(str::to_string)));
        }
        Some(match operation {
            Operation::RemoveNode { id } => {
                Before::Subtree(add_subtree(nodes, *id)?, Position::of(nodes, *id)?)
            }
            Operation::MoveNode { id, .. } => Before::Position(Position::of(nodes, *id)?),
            Operation::SetType { node, .. } => Before::Type(nodes.get(*node)?.type_id),
            Operation::SetName { node, .. } => Before::Name(nodes.get(*node)?.name.clone()),
            Operation::SetAttribute {
                node, attribute, ..
            }
            | Operation::SetArray {
                node, attribute, ..
            }
            | Operation::RemoveAttribute { node, attribute } => {
                Before::Attribute(nodes.get(*node)?.get_attribute(*attribute).cloned())
            }
            Operation::UpdateArray {
                node,
                attribute,
                start,
                size,
                ..
            } => {
                let array = array_of(nodes, *node, *attribute)?;
                Before::Elements(array.range(start, size).ok()?)
            }
            Operation::SpliceArray {
                node,
                attribute,
                splice,
                ..
            } => {
                let array = array_of(nodes, *node, *attribute)?;
                let removed = array.slice(splice.axis, splice.start, splice.remove);
                Before::Elements(removed.ok()?)
            }
            Operation::SpliceText {
                node,
                attribute,
                start,
                remove: length,
                ..
            }
            | Operation::FormatText {
                node,
                attribute,
                start,
                length,
                ..
            } => match nodes.get(*node)?.get_attribute(*attribute)? {
                AttributeValue::Text(text) => Before::Text(text.slice(*start, *length).ok()?),
                _ => return None,
            },
            Operation::SetTag { node, tag } | Operation::RemoveTag { node, tag } => {
                Before::Tag(nodes.get(*node)?.tags.contains(tag))
            }
            Operation::SetCommentText { id, .. } => {
                let comment = nodes.comment(*id)?;
                Before::CommentText(comment.edited, comment.text.clone())
            }
            Operation::ResolveComment { id, .. } => Before::Flag(nodes.comment(*id)?.is_resolved),
            Operation::RemoveComment { id, .. } => Before::Flag(nodes.comment(*id)?.is_removed),
            Operation::SetSource { id, .. } => Before::Source(nodes.source(*id).cloned()),
            _ => Before::Nothing,
        })
    }
}

/// Whether what an operation has set is still the same
pub(crate) fn is_still_set(operation: &Operation, nodes: &NodeStore) -> bool {
    let mut operation = operation.clone();
    nodes.resolve_operation(&mut operation);
    if let Some((kind, id, name)) = defined_name(&operation) {
        return nodes.names(kind).and_then(|n| n.get(id)) == Some(name);
    }
    match &operation {
        Operation::SetType { node, type_id } => nodes
            .get(*node)
            .is_some_and(|n| nodes.resolve_id(IdKind::Type, n.type_id.unwrap_or(0)) == *type_id),
        Operation::SetName { node, name } => nodes
            .get(*node)
            .is_some_and(|n| n.name.as_deref().unwrap_or_default() == name),
        Operation::SetSource { id, source } => nodes.source(*id) == Some(source),
        _ => false,
    }
}

/// Compares the bytes, because NaN is not equal to itself
pub(crate) fn is_same_value(a: Option<&AttributeValue>, b: Option<&AttributeValue>) -> bool {
    if let (Some(AttributeValue::Array(a)), Some(AttributeValue::Array(b))) = (a, b) {
        // Compressing them would take long
        return a == b;
    }
    if let (Some(AttributeValue::Text(a)), Some(AttributeValue::Text(b))) = (a, b) {
        return a == b;
    }
    let encode = |value: Option<&AttributeValue>| {
        let set = |value: &AttributeValue| Operation::SetAttribute {
            node: NodeId::ROOT_NODE,
            attribute: 0,
            value: value.clone(),
        };
        value.map(|v| set(v).encode())
    };
    encode(a) == encode(b)
}

/// The comments on a node that are not removed
pub(crate) fn comments_on(nodes: &NodeStore, node: NodeId) -> Vec<CommentId> {
    let comments = nodes.comments_on(node).filter(|c| !c.is_removed);
    comments.map(|c| c.id).collect()
}

/// Whether a node is as it was: its type, name, attributes and tags, but not its children
pub(crate) fn has_same_content(old: &Node, now: &Node, nodes: &NodeStore) -> bool {
    let sorted = |node: &Node| {
        let is_array = |o: &Operation| {
            matches!(
                o,
                Operation::SetAttribute {
                    value: AttributeValue::Array(_),
                    ..
                }
            )
        };
        let mut operations: Vec<Vec<u8>> = content(node)
            .filter(|o| !is_array(o))
            .chain([Operation::SetType {
                node: node.id,
                type_id: node.type_id.unwrap_or(0),
            }])
            .map(|mut operation| {
                nodes.resolve_operation(&mut operation);
                operation.encode()
            })
            .collect();
        operations.sort();
        operations
    };
    // Compressing the arrays would take long
    let arrays = |node: &Node| {
        let mut arrays: Vec<_> = node.attributes.iter().filter_map(as_array).collect();
        for (attribute, _) in &mut arrays {
            *attribute = nodes.resolve_id(IdKind::Attribute, *attribute);
        }
        arrays.sort_by_key(|(attribute, _)| *attribute);
        arrays
    };
    sorted(old) == sorted(now) && arrays(old) == arrays(now)
}

fn as_array(attribute: &AttributeEntry) -> Option<(usize, Array)> {
    match &attribute.value {
        AttributeValue::Array(array) => Some((attribute.key, array.clone())),
        _ => None,
    }
}

/// The node whose content an operation changes, if it changes nothing else
pub(crate) fn changed_node(operation: &Operation) -> Option<NodeId> {
    match operation {
        Operation::SetType { node, .. }
        | Operation::SetName { node, .. }
        | Operation::SetAttribute { node, .. }
        | Operation::SetArray { node, .. }
        | Operation::UpdateArray { node, .. }
        | Operation::SpliceArray { node, .. }
        | Operation::SpliceText { node, .. }
        | Operation::FormatText { node, .. }
        | Operation::RemoveAttribute { node, .. }
        | Operation::SetTag { node, .. }
        | Operation::RemoveTag { node, .. } => Some(*node),
        _ => None,
    }
}

/// The parent of a node, and the index in it. `None` for the root.
fn position(nodes: &NodeStore, id: NodeId) -> Option<(NodeId, usize)> {
    let parent = nodes.get(id)?.parent?;
    let index = nodes.get(parent)?.children.iter().position(|c| *c == id)?;
    Some((parent, index))
}

fn add_node(node: &Node, parent: NodeId, index_in_parent: usize) -> Operation {
    Operation::AddNode {
        id: node.id,
        node_type: node.type_id.unwrap_or(0),
        parent,
        index_in_parent,
    }
}

/// The operations that add a node as it is now, with everything below it
fn add_subtree(nodes: &NodeStore, id: NodeId) -> Option<Vec<Operation>> {
    let (parent, index) = position(nodes, id)?;
    let mut operations = vec![];
    // Not recursive, since the tree can be deeper than the stack
    let mut next = vec![(id, parent, index)];
    while let Some((id, parent, index)) = next.pop() {
        let node = nodes.get(id)?;
        operations.push(add_node(node, parent, index));
        operations.extend(content(node));
        let children = node.children.iter().enumerate().rev();
        next.extend(children.map(|(index, child)| (*child, id, index)));
    }
    Some(operations)
}

/// The operations that give a new node the same content
fn content(node: &Node) -> impl Iterator<Item = Operation> {
    let id = node.id;
    let name = node.name.iter().map(move |name| Operation::SetName {
        node: id,
        name: name.clone(),
    });
    let attributes = node
        .attributes
        .iter()
        .map(move |a| Operation::SetAttribute {
            node: id,
            attribute: a.key,
            value: a.value.clone(),
        });
    let tags = node.tags.iter();
    let tags = tags.map(move |tag| Operation::SetTag {
        node: id,
        tag: *tag,
    });
    name.chain(attributes).chain(tags)
}
