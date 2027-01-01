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
use crate::shift::{Lost, Movable, Shift, Shifts, cross};
use crate::source::Source;
use crate::text::{Field, Text, TextId};
use std::ops::Range;
use std::sync::Arc;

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
    /// Set or remove an attribute, unless its value or its unit is not `from` any more. The unit is only different if the
    /// attribute was removed.
    SetAttribute {
        node: NodeId,
        attribute: usize,
        to: Option<AttributeValue>,
        from: Option<AttributeValue>,
        to_unit: Option<Arc<str>>,
        from_unit: Option<Arc<str>>,
    },
    /// Set the unit of an attribute (SP21), unless it is not `from` any more, or somebody has changed the number since:
    /// that was meant in the unit that it has now
    SetUnit {
        node: NodeId,
        attribute: usize,
        to: Option<Arc<str>>,
        from: Option<Arc<str>>,
        /// `None` if it has a value for which units mean nothing
        value: Option<AttributeValue>,
    },
    Array(ArrayStep),
    /// Replace characters of a text. Others may have changed it since, and then the position is moved past that, so this only
    /// removes what is still there of what the transaction inserted.
    SpliceText {
        text: TextId,
        start: usize,
        remove: usize,
        insert: Text,
    },
    /// Move characters back to where they came from, with what others have typed there since. It is left out if they would go past
    /// the text of a paragraph that wasn't in between then.
    MoveText {
        from: TextId,
        start: usize,
        length: usize,
        to: TextId,
        at: usize,
        /// Whether they were at the start of the next paragraph. Then what others have typed at the start of that since stays
        /// behind them.
        is_next: bool,
    },
    /// Text should have been moved back, but that isn't possible any more. So the node where it is keeps it, and is not
    /// removed: others may have typed something there that isn't known here yet. The other node isn't added again without it.
    Keep {
        from: NodeId,
        to: NodeId,
    },
    /// Set a format of characters of a text, where it is still `from`
    FormatText {
        text: TextId,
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
        let mut shift = match self {
            Step::SpliceText {
                text,
                start,
                remove,
                insert,
            } => Shift::Splice {
                text: *text,
                start: *start,
                remove: *remove,
                insert: insert.len(),
            },
            Step::MoveText {
                from,
                start,
                length,
                to,
                at,
                ..
            } => Shift::Move {
                from: *from,
                start: *start,
                length: *length,
                to: *to,
                at: *at,
            },
            // As for the operation that it makes
            Step::SetAttribute {
                node,
                attribute,
                to: None | Some(AttributeValue::Text(_) | AttributeValue::String(_)),
                ..
            } => Shift::Replace {
                text: TextId::attribute(*node, *attribute),
            },
            Step::Set { operation, .. } => Shift::of(operation)?,
            Step::Remove { node, .. } => Shift::Remove { node: node.id },
            _ => return None,
        };
        shift.resolve(aliases);
        Some(shift)
    }

    fn range(&self, aliases: &AliasMap) -> Option<(TextId, Range<usize>)> {
        match self {
            Step::FormatText {
                text,
                start,
                length,
                ..
            } => Some((text.resolve(aliases), *start..start + length)),
            _ => None,
        }
    }

    fn with_shifts(self, parts: Vec<(Shift, bool)>) -> Vec<Step> {
        match self {
            Step::SpliceText { insert, .. } => {
                let mut insert = Some(insert);
                let parts = parts
                    .into_iter()
                    .filter_map(|(shift, has_insert)| match shift {
                        Shift::Splice {
                            text,
                            start,
                            remove,
                            ..
                        } => Some(Step::SpliceText {
                            text,
                            start,
                            remove,
                            insert: insert.take_if(|_| has_insert).unwrap_or_default(),
                        }),
                        _ => None,
                    });
                parts.collect()
            }
            Step::MoveText { is_next, .. } => {
                let parts = parts.into_iter().filter_map(|(shift, _)| match shift {
                    Shift::Move {
                        from,
                        start,
                        length,
                        to,
                        at,
                    } => Some(Step::MoveText {
                        from,
                        start,
                        length,
                        to,
                        at,
                        is_next,
                    }),
                    _ => None,
                });
                parts.collect()
            }
            other => vec![other],
        }
    }

    fn with_ranges(self, ranges: Vec<(TextId, Range<usize>)>) -> Vec<Step> {
        let Step::FormatText {
            format, to, from, ..
        } = self
        else {
            return vec![self];
        };
        let steps = ranges.into_iter().map(|(text, range)| Step::FormatText {
            text,
            start: range.start,
            length: range.len(),
            format,
            to: to.clone(),
            from: from.clone(),
        });
        steps.collect()
    }

    fn goes_in_front(&self) -> bool {
        matches!(self, Step::MoveText { is_next: true, .. })
    }

    /// It is only left out, and the others are still made
    fn lost(self) -> Result<Vec<Step>, Lost> {
        Ok(match self {
            Step::MoveText { from, to, .. } => vec![Step::Keep {
                from: from.node,
                to: to.node,
            }],
            _ => vec![],
        })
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
    /// The unit after the edit
    unit: Option<Arc<str>>,
    /// Whether somebody else has moved elements of the array since, so the position is not known any more
    is_lost: bool,
}

/// Give up the steps whose positions are not known any more after others have changed arrays
pub(crate) fn forget_positions<'a>(
    steps: impl IntoIterator<Item = &'a mut Step>,
    moved: &Moved,
    resolve: impl Fn(IdKind, usize) -> usize,
) {
    for step in steps {
        if let Step::Array(step) = step {
            let node = NodeId::new(resolve(IdKind::Node, step.node.index()));
            step.is_lost |= moved.contains(node, resolve(IdKind::Attribute, step.attribute));
        }
    }
}

/// Move the positions in the steps of several transactions past changes that others have made. The steps are in the order
/// in which they are going to be made. Then `shifts` is what becomes of the changes if they are made after all of that
/// instead.
pub(crate) fn shift_steps<'a, S: StepList + 'a>(
    transactions: impl IntoIterator<Item = &'a mut S>,
    shifts: &mut Shifts,
    aliases: &AliasMap,
) {
    for transaction in transactions {
        if shifts.is_empty() {
            break;
        }
        if let Some(steps) = transaction.steps() {
            // Steps that are lost are only left out
            let _ = cross(steps, shifts, aliases);
        }
    }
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

/// What changes for everything afterwards if some changes are made instead of others
pub(crate) fn instead_of(planned: &[Shift], done: &[Shift]) -> Shifts {
    let same = planned.iter().zip(done).take_while(|(a, b)| a == b);
    let same = same.count();
    let undone = planned[same..].iter().rev().filter_map(|s| s.inverse());
    undone.chain(done[same..].iter().copied()).collect()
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
        let mut planned = vec![];
        for step in steps {
            match step {
                // A node that comes back has its texts again, which nobody else has set
                Step::Add { operations, .. } => {
                    planned.extend(operations.iter().filter_map(|o| o.shift(aliases)));
                }
                step => planned.extend(step.shift(aliases)),
            }
        }
        Difference {
            planned,
            done: vec![],
            arrays: steps.iter().filter_map(array).collect(),
            arrays_done: vec![],
        }
    }

    /// Somebody has given up what the steps would reverse, which did `shifts` in texts. In arrays it is the same.
    pub fn instead_of(steps: &[Step], shifts: &Shifts, aliases: &AliasMap) -> Difference {
        let planned = Difference::new(steps, aliases);
        Difference {
            done: shifts.iter().copied().collect(),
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
        let mut shifts = instead_of(planned, done);
        shift_steps(earlier.iter_mut().rev(), &mut shifts, aliases);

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
        let content = nodes.get(node)?;
        let Some(AttributeValue::Array(now)) = content.get_attribute(attribute) else {
            return None;
        };
        let is_same = !self.is_lost
            && content.attributes.unit(attribute) == self.unit.as_ref()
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

fn unit_of(nodes: &NodeStore, node: NodeId, attribute: usize) -> Option<Arc<str>> {
    nodes.get(node)?.attributes.unit(attribute).cloned()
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
            text,
            start,
            remove,
            insert,
        }),
        Step::SpliceText {
            text: last_text,
            start: last_start,
            remove: last_remove,
            insert: last_insert,
        },
    ) = (steps.first_mut(), &last)
        && text == last_text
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
    /// What is left of it if nobody knows the positions in texts and arrays any more
    pub fn without_positions(self) -> Vec<Step> {
        match self {
            Step::Array(mut step) => {
                step.give_up();
                vec![Step::Array(step)]
            }
            Step::SpliceText { .. } | Step::FormatText { .. } | Step::MoveText { .. } => {
                self.lost().unwrap_or_default()
            }
            step => vec![step],
        }
    }

    fn merge(&mut self, later: Step) {
        match (self, later) {
            (Step::Set { undoes, .. }, Step::Set { undoes: new, .. }) => *undoes = new,
            (Step::SetAttribute { from, .. }, Step::SetAttribute { from: new, .. }) => *from = new,
            (Step::SetUnit { from, .. }, Step::SetUnit { from: new, .. }) => *from = new,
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
            Before::Attribute(old, unit),
        ) => Step::SetAttribute {
            node: *node,
            attribute: *attribute,
            to: old.clone(),
            from: Some(value.clone()),
            to_unit: unit.clone(),
            from_unit: unit.clone(),
        },
        (
            Operation::SetArray {
                node, attribute, ..
            },
            Before::Attribute(old, unit),
        ) => Step::SetAttribute {
            node: *node,
            attribute: *attribute,
            to: old.clone(),
            from: after.get(*node)?.get_attribute(*attribute).cloned(),
            to_unit: unit.clone(),
            from_unit: unit.clone(),
        },
        (
            Operation::SetUnit {
                node, attribute, ..
            },
            Before::Unit(old),
        ) => {
            let now = after.get(*node)?;
            let unit = now.attributes.unit(*attribute);
            let value = now.get_attribute(*attribute);
            Step::SetUnit {
                node: *node,
                attribute: *attribute,
                to: old.clone(),
                from: unit.cloned(),
                value: value.filter(|v| v.can_have_unit()).cloned(),
            }
        }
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
                unit: unit_of(after, *node, *attribute),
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
                unit: unit_of(after, *node, *attribute),
                is_lost: false,
            })
        }
        (
            Operation::SpliceText {
                text,
                start,
                insert,
                ..
            },
            Before::Text(removed),
        ) => Step::SpliceText {
            text: *text,
            start: *start,
            remove: insert.len(),
            insert: removed.clone(),
        },
        (
            Operation::MoveText {
                from,
                start,
                length,
                to,
                at,
            },
            Before::Flag(was_there),
        ) => {
            let back = Step::MoveText {
                from: *to,
                start: *at,
                length: *length,
                to: *from,
                at: *start,
                is_next: *start == 0 && has_text_between(after, *to, *from) == Some(false),
            };
            let created = match to.field {
                Field::Attribute(attribute) if !was_there => Some(attribute),
                _ => None,
            };
            let remove = created.map(|attribute| {
                let is_text = matches!(
                    after.get(to.node).and_then(|n| n.get_attribute(attribute)),
                    Some(AttributeValue::Text(_))
                );
                Step::SetAttribute {
                    node: to.node,
                    attribute,
                    to: None,
                    from: Some(match is_text {
                        true => AttributeValue::Text(Text::new()),
                        false => AttributeValue::from(""),
                    }),
                    to_unit: None,
                    from_unit: None,
                }
            });
            return Some(std::iter::once(back).chain(remove).collect());
        }
        (
            Operation::FormatText {
                text,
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
                text: *text,
                start: start + range.start,
                length: range.len(),
                format: *format,
                to: old,
                from: value.clone(),
            });
            return Some(steps.collect());
        }
        (Operation::RemoveAttribute { node, attribute }, Before::Attribute(old, unit)) => {
            if old.is_none() {
                return Some(vec![]);
            }
            Step::SetAttribute {
                node: *node,
                attribute: *attribute,
                to: old.clone(),
                from: None,
                to_unit: unit.clone(),
                from_unit: None,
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
    /// The value and the unit
    Attribute(Option<AttributeValue>, Option<Arc<str>>),
    Unit(Option<Arc<str>>),
    /// The part of an array
    Elements(Array),
    /// The part of a text
    Text(Text),
    Tag(bool),
    DefinedName(Option<String>),
    Source(Option<Source>),
    /// The time of the last change, and the text
    CommentText(u64, String),
    /// Whether a comment is resolved or removed, or a text is there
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
                let value = nodes.get(*node)?.get_attribute(*attribute).cloned();
                Before::Attribute(value, unit_of(nodes, *node, *attribute))
            }
            Operation::SetUnit {
                node, attribute, ..
            } => Before::Unit(unit_of(nodes, *node, *attribute)),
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
                text,
                start,
                remove: length,
                ..
            }
            | Operation::FormatText {
                text,
                start,
                length,
                ..
            } => Before::Text(nodes.text_part(*text, *start, *length).ok()?),
            Operation::MoveText { to, .. } => Before::Flag(to.len_in(nodes).is_some()),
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

/// Whether there is text in a paragraph between two others. `None` if the second one isn't later than the first one. Names don't
/// follow each other like that.
pub(crate) fn has_text_between(nodes: &NodeStore, first: TextId, second: TextId) -> Option<bool> {
    let (from, to) = (nodes.resolve(first.node), nodes.resolve(second.node));
    let parent = |id: NodeId| nodes.get(id).and_then(|node| node.parent);
    if first.field == Field::Name || parent(from) != parent(to) {
        return None;
    }
    let siblings = parent(from).and_then(|id| nodes.get(id));
    let siblings = siblings.iter().flat_map(|node| &node.children);
    let mut later = siblings.skip_while(|id| **id != from).skip(1);
    let has_text = |node: NodeId| TextId { node, ..first }.len_in(nodes) > Some(0);
    let mut found = false;
    let has_end = later.any(|id| {
        let is_end = *id == to;
        found |= !is_end && has_text(*id);
        is_end
    });
    has_end.then_some(found)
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
        | Operation::RemoveAttribute { node, .. }
        | Operation::SetUnit { node, .. }
        | Operation::SetTag { node, .. }
        | Operation::RemoveTag { node, .. } => Some(*node),
        Operation::SpliceText { text, .. } | Operation::FormatText { text, .. } => Some(text.node),
        // This changes two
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
    // Only possible once the attribute has a value
    let units = node.attributes.iter().filter_map(move |a| {
        Some(Operation::SetUnit {
            node: id,
            attribute: a.key,
            unit: node.get_unit(a.key)?.to_string(),
        })
    });
    let tags = node.tags.iter();
    let tags = tags.map(move |tag| Operation::SetTag {
        node: id,
        tag: *tag,
    });
    name.chain(attributes).chain(units).chain(tags)
}
