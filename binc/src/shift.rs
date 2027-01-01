//! Moving positions in texts past what others have changed (SP19).
//!
//! The server decides the order of all changes. One that was made without knowing the last changes has old positions,
//! so the server moves them past those, and every client does the same with what it hasn't sent yet, and with what it
//! would undo. Positions in a file are always final, so a reader needs none of this.

use crate::alias::{AliasMap, IdKind};
use crate::attributes::AttributeValue;
use crate::node_id::NodeId;
use crate::operation::Operation;
use crate::place::Place;
use crate::text::{Selection, TextId, TextPosition};
use std::collections::BTreeSet;
use std::ops::Range;

/// What a change does to the positions in texts
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    Splice {
        text: TextId,
        start: usize,
        remove: usize,
        /// How much is inserted at `start`
        insert: usize,
    },
    /// A range goes to another text, and positions in it go along
    Move {
        from: TextId,
        start: usize,
        length: usize,
        to: TextId,
        at: usize,
    },
    /// Everything in the text is another one, so nobody knows where positions went
    Replace { text: TextId },
    /// A node with its texts is removed
    Remove { node: NodeId },
}

/// What becomes of a change after another one that came first
enum Carried {
    /// To be made in this order. One of them inserts what the change inserts.
    Parts(Vec<(Shift, bool)>),
    /// Nobody knows where the positions are now, or a range is in the text already that it should be moved to. Then what else was
    /// done with it doesn't fit either, such as removing the paragraph that it came from.
    Lost,
}

impl Shift {
    /// `None` if an operation moves no positions
    pub fn of(operation: &Operation) -> Option<Shift> {
        Some(match operation {
            Operation::SpliceText {
                text,
                start,
                remove,
                insert,
                ..
            } => Shift::Splice {
                text: *text,
                start: *start,
                remove: *remove,
                insert: insert.len(),
            },
            Operation::MoveText {
                from,
                start,
                length,
                to,
                at,
            } => Shift::Move {
                from: *from,
                start: *start,
                length: *length,
                to: *to,
                at: *at,
            },
            // In anything else, there can't be positions
            Operation::SetAttribute {
                node,
                attribute,
                value: AttributeValue::Text(_) | AttributeValue::String(_),
            }
            | Operation::RemoveAttribute { node, attribute } => Shift::Replace {
                text: TextId::attribute(*node, *attribute),
            },
            Operation::SetName { node, .. } => Shift::Replace {
                text: TextId::name(*node),
            },
            Operation::RemoveNode { id } => Shift::Remove { node: *id },
            _ => return None,
        })
    }

    /// The texts in which positions change, except those of a node that is removed
    pub(crate) fn texts(&self) -> impl Iterator<Item = TextId> + use<> {
        let (one, other) = match self {
            Shift::Splice { text, .. } | Shift::Replace { text } => (Some(*text), None),
            Shift::Move { from, to, .. } => (Some(*from), Some(*to)),
            Shift::Remove { .. } => (None, None),
        };
        one.into_iter().chain(other)
    }

    fn is_in(&self, text: TextId) -> bool {
        match self {
            Shift::Remove { node } => text.node == *node,
            _ => self.texts().any(|t| t == text),
        }
    }

    fn touches(&self, other: &Shift) -> bool {
        self.texts().any(|text| other.is_in(text)) || other.texts().any(|text| self.is_in(text))
    }

    /// What reverses it. `None` if that is nothing for positions: they are all still there if a node is added again.
    pub(crate) fn inverse(self) -> Option<Shift> {
        Some(match self {
            Shift::Splice {
                text,
                start,
                remove,
                insert,
            } => Shift::Splice {
                text,
                start,
                remove: insert,
                insert: remove,
            },
            Shift::Move {
                from,
                start,
                length,
                to,
                at,
            } => Shift::Move {
                from: to,
                start: at,
                length,
                to: from,
                at: start,
            },
            Shift::Replace { text } => Shift::Replace { text },
            Shift::Remove { .. } => return None,
        })
    }

    pub(crate) fn resolve(&mut self, aliases: &AliasMap) {
        match self {
            Shift::Splice { text, .. } | Shift::Replace { text } => *text = text.resolve(aliases),
            Shift::Move { from, to, .. } => {
                (*from, *to) = (from.resolve(aliases), to.resolve(aliases));
            }
            Shift::Remove { node } => {
                *node = NodeId::new(aliases.resolve(IdKind::Node, node.index()));
            }
        }
    }

    /// Where a position is afterwards. Without `follows`, one where something is inserted stays in front of that, and one
    /// where a text is split stays at the end of the first part. In a text that was replaced, it goes to the start.
    pub fn position(&self, position: TextPosition, follows: bool) -> TextPosition {
        let TextPosition { text, at: old } = position;
        let here = |at: usize| TextPosition { text, at };
        match *self {
            Shift::Splice {
                text: changed,
                start,
                remove,
                insert,
            } if changed == text => here(spliced(old, start, remove, insert, follows)),
            Shift::Move {
                from,
                start,
                length,
                to,
                at,
            } if from == text => match goes_along(old, start, length, follows) {
                true => TextPosition {
                    text: to,
                    at: at + old - start,
                },
                false if old > start => here(old - length),
                false => here(old),
            },
            Shift::Move { length, to, at, .. } if to == text => {
                here(spliced(old, at, 0, length, false))
            }
            Shift::Replace { text: replaced } if replaced == text => here(0),
            _ => position,
        }
    }

    pub fn selection(&self, selection: Selection, follows: bool) -> Selection {
        let Selection { anchor, head } = selection;
        if anchor == head {
            let head = self.position(head, follows);
            return Selection { anchor: head, head };
        }
        if anchor.text != head.text {
            // Nothing here tells which one is first
            return Selection {
                anchor: self.position(anchor, false),
                head: self.position(head, false),
            };
        }
        // What is inserted at the ends isn't selected
        let is_backwards = head.at < anchor.at;
        let (start, end) = match is_backwards {
            true => (head, anchor),
            false => (anchor, head),
        };
        let start = self.position(start, true);
        let mut end = self.position(end, false);
        if start.text == end.text {
            end.at = end.at.max(start.at);
        }
        match is_backwards {
            true => Selection {
                anchor: end,
                head: start,
            },
            false => Selection {
                anchor: start,
                head: end,
            },
        }
    }

    /// Move a range with formats. What is inserted inside gets them as well.
    fn ranges(&self, text: TextId, range: Range<usize>) -> Vec<(TextId, Range<usize>)> {
        let past = |start: usize, remove: usize, insert: usize| {
            let first = spliced(range.start, start, remove, insert, true);
            first..spliced(range.end, start, remove, insert, false).max(first)
        };
        let ranges = match *self {
            Shift::Splice {
                text: changed,
                start,
                remove,
                insert,
            } if changed == text => vec![(text, past(start, remove, insert))],
            Shift::Move { length, to, at, .. } if to == text => vec![(text, past(at, 0, length))],
            Shift::Move {
                from,
                start,
                length,
                to,
                at,
            } if from == text => {
                let (first, inside, last) = cut(&range, &(start..start + length));
                let left = range.start.min(start) + range.start.saturating_sub(start + length);
                let moved = at + range.start.max(start) - start;
                vec![
                    (text, left..left + first + last),
                    (to, moved..moved + inside),
                ]
            }
            _ => vec![(text, range)],
        };
        ranges.into_iter().filter(|(_, r)| !r.is_empty()).collect()
    }

    /// Carry this past another change that was made at the same time, and came first. If both insert something at the same
    /// position, the later one goes in front: what somebody types then stays together, even if somebody else types at
    /// the same place. `is_later` tells if this is the later one. Otherwise it is the other way round, to know what the first
    /// one does if it is made after the later one instead.
    fn past(&self, other: &Shift, is_later: bool) -> Carried {
        if let Shift::Replace { text } = other
            && self.is_in(*text)
            && !matches!(self, Shift::Replace { .. } | Shift::Remove { .. })
        {
            return Carried::Lost;
        }
        match (*self, *other) {
            // Text from elsewhere must not disappear, only because somebody didn't know that it is there now
            (
                Shift::Replace { .. } | Shift::Remove { .. },
                Shift::Move {
                    length: 1.., to, ..
                },
            ) if is_later && self.is_in(to) => Carried::Lost,
            (Shift::Move { from, to, .. }, Shift::Remove { node })
                if [from.node, to.node].contains(&node) =>
            {
                Carried::Lost
            }
            (
                Shift::Splice {
                    text,
                    start,
                    remove,
                    insert,
                },
                Shift::Splice {
                    text: other_text,
                    start: other_start,
                    remove: other_remove,
                    insert: other_insert,
                },
            ) if text == other_text => {
                let other = (other_start, other_remove, other_insert);
                splice_past((start, remove, insert), other, text, is_later)
            }
            (
                Shift::Splice {
                    text,
                    start,
                    remove,
                    insert,
                },
                Shift::Move { length, to, at, .. },
            ) if text == to => {
                // What is moved here goes behind what is inserted at the same place, whoever came first
                splice_past((start, remove, insert), (at, 0, length), text, true)
            }
            (
                Shift::Splice {
                    text,
                    start,
                    remove,
                    insert,
                },
                Shift::Move {
                    from,
                    start: first,
                    length,
                    to,
                    at,
                },
            ) if text == from => {
                let range = start..start + remove;
                let (before, inside, after) = cut(&range, &(first..first + length));
                let goes = goes_along(start, first, length, false);
                let left = start.min(first) + start.saturating_sub(first + length);
                let part = |text: TextId, start: usize, remove: usize, has_insert: bool| {
                    let insert = if has_insert { insert } else { 0 };
                    let shift = Shift::Splice {
                        text,
                        start,
                        remove,
                        insert,
                    };
                    (shift, has_insert)
                };
                let parts = [
                    part(text, left, before + after, !goes),
                    part(
                        to,
                        at + start.max(first).min(first + length) - first,
                        inside,
                        goes,
                    ),
                ];
                Carried::Parts(
                    parts
                        .into_iter()
                        .filter(|(s, _)| s.does_something())
                        .collect(),
                )
            }
            (Shift::Move { .. }, Shift::Splice { .. } | Shift::Move { .. }) => {
                match self.move_past(other, is_later) {
                    Some(parts) => Carried::Parts(parts),
                    None => Carried::Lost,
                }
            }
            _ => Carried::Parts(vec![(*self, true)]),
        }
    }

    fn does_something(&self) -> bool {
        !matches!(
            self,
            Shift::Splice {
                remove: 0,
                insert: 0,
                ..
            }
        )
    }

    /// What this is if it inserts something right behind what `other` moves to the same place. `None` if the places are
    /// different.
    fn behind(&self, other: &Shift) -> Option<Shift> {
        let Shift::Move {
            from,
            length,
            to,
            at,
            ..
        } = *other
        else {
            return None;
        };
        let mut result = *self;
        let (text, place) = match &mut result {
            Shift::Splice { text, start, .. } => (*text, start),
            Shift::Move {
                from: source,
                to,
                at,
                ..
            } if *source != from => (*to, at),
            _ => return None,
        };
        let is_same = (text, *place) == (to, at);
        *place += length;
        is_same.then_some(result)
    }

    /// `None` if the range is in the other text already, because somebody else has moved it there
    fn move_past(&self, other: &Shift, is_later: bool) -> Option<Vec<(Shift, bool)>> {
        let Shift::Move {
            mut from,
            mut start,
            mut length,
            mut to,
            mut at,
        } = *self
        else {
            return Some(vec![(*self, true)]);
        };
        let end = start + length;
        let mut rest = 0;
        // The start of a text stays its start, and what somebody adds at the end of the range goes along. What is typed where a
        // text is split stays in front of that, but what is moved there goes along: usually, that is the next paragraph.
        let wider = |first: usize, remove: usize, insert: usize, is_typed: bool| {
            let start = match start {
                0 => 0,
                _ => spliced(start, first, remove, insert, is_typed),
            };
            (
                start,
                spliced(end, first, remove, insert, true).max(start) - start,
            )
        };
        match *other {
            Shift::Splice {
                text,
                start: first,
                remove,
                insert,
            } => {
                if text == from {
                    (start, length) = wider(first, remove, insert, true);
                }
                if text == to {
                    at = spliced(at, first, remove, insert, true);
                }
            }
            Shift::Move {
                from: other_from,
                start: first,
                length: count,
                to: other_to,
                at: place,
            } => {
                if from == other_from {
                    let (before, inside, after) = cut(&(start..end), &(first..first + count));
                    // Of two that start at the same place, the longer one is around the other one. If both are the same, the later
                    // one follows the text. But one from the start on is about the whole paragraph, so it gets what is there now, which
                    // others may have typed since.
                    let is_inside = match start == first {
                        true if length != count => length < count,
                        true => (first > 0) == is_later,
                        false => {
                            let is_at_end = start == first + count && after == 0;
                            start > first && (start < first + count || is_at_end)
                        }
                    };
                    if is_inside {
                        (from, start, length) = (other_to, place + start - first, inside);
                        rest = after;
                    } else {
                        // What somebody else has moved away stays there
                        start = start.min(first) + start.saturating_sub(first + count);
                        length = before + after;
                    }
                } else if from == other_to {
                    (start, length) = wider(place, 0, count, false);
                }
                if to == other_from {
                    match goes_along(at, first, count, true) {
                        true => (to, at) = (other_to, place + at - first),
                        false if at > first => at -= count,
                        false => {}
                    }
                } else if to == other_to {
                    at = spliced(at, place, 0, count, is_later);
                }
            }
            Shift::Replace { .. } | Shift::Remove { .. } => {}
        }
        if from == to {
            return None;
        }
        let part = Shift::Move {
            from,
            start,
            length,
            to,
            at,
        };
        let mut parts = vec![(part, true)];
        if let Shift::Move {
            from, start: first, ..
        } = *other
            && rest > 0
        {
            // The end is still in the text where all of it was, right behind what has gone
            let (length, at) = (rest, at + length);
            let start = first;
            parts.push((
                Shift::Move {
                    from,
                    start,
                    length,
                    to,
                    at,
                },
                false,
            ));
        }
        Some(parts)
    }
}

/// Where a position is after some characters have been replaced
fn spliced(position: usize, start: usize, remove: usize, insert: usize, follows: bool) -> usize {
    if position < start || (position == start && !follows) {
        position
    } else {
        start + insert + position.saturating_sub(start + remove)
    }
}

/// Whether a position belongs to a range that is moved. At the start of the range, it stays at the end of what is before that,
/// unless there is nothing before it.
fn goes_along(position: usize, start: usize, length: usize, follows: bool) -> bool {
    let is_at_start = position == start && (start == 0 || follows);
    is_at_start || (position > start && position <= start + length)
}

/// How much of a range is before, in and after another one
fn cut(range: &Range<usize>, other: &Range<usize>) -> (usize, usize, usize) {
    let before = range.end.min(other.start).saturating_sub(range.start);
    let after = range.end.saturating_sub(range.start.max(other.end));
    (before, range.len() - before - after, after)
}

/// The result can have two parts, because what somebody else has inserted in between is not removed
fn splice_past(
    (start, remove, insert): (usize, usize, usize),
    (other_start, other_remove, other_insert): (usize, usize, usize),
    text: TextId,
    goes_first: bool,
) -> Carried {
    let end = start + remove;
    let other_end = other_start + other_remove;
    let (before, _, after) = cut(&(start..end), &(other_start..other_end));
    let part = |start: usize, remove: usize, has_insert: bool| {
        let insert = if has_insert { insert } else { 0 };
        let shift = Shift::Splice {
            text,
            start,
            remove,
            insert,
        };
        (shift, has_insert)
    };
    let is_in_front = start < other_start || (start == other_start && goes_first);
    let parts = if !is_in_front {
        // Nothing is left of the part before
        let start = spliced(start, other_start, other_remove, other_insert, true);
        vec![part(start, after, true)]
    } else if other_insert == 0 || after == 0 {
        vec![part(start, before + after, true)]
    } else {
        let rest = other_start + other_insert + start.max(other_end) - other_end;
        vec![part(rest, after, false), part(start, before, true)]
    };
    Carried::Parts(
        parts
            .into_iter()
            .filter(|(s, _)| s.does_something())
            .collect(),
    )
}

/// Where a selection is after changes by the same person: behind what was inserted there. With `is_undo`, it goes to the
/// first change, so that the user sees that.
pub(crate) fn after_own(
    selection: Option<Selection>,
    shifts: impl IntoIterator<Item = Shift>,
    is_undo: bool,
) -> Option<Selection> {
    let mut selection = selection?;
    let mut is_first = is_undo;
    for shift in shifts {
        let place = match shift {
            Shift::Splice { text, start, .. } => Some(TextPosition { text, at: start }),
            Shift::Move { from, start, .. } => Some(TextPosition {
                text: from,
                at: start,
            }),
            Shift::Replace { .. } | Shift::Remove { .. } => None,
        };
        if is_first && let Some(place) = place {
            selection = Selection::cursor(place);
            is_first = false;
        }
        selection = shift.selection(selection, true);
    }
    Some(selection)
}

/// The first id for the nodes of texts that aren't there any more, see `Shifts::before_replaced`. No document has so many
/// nodes, and aliases come after these.
pub(crate) const OLD_TEXT: usize = 1 << 30;

/// Several changes that come after each other
#[derive(Debug, Clone, Default)]
pub(crate) struct Shifts {
    list: Vec<Shift>,
    /// Those in the list, to skip quickly what is about others
    texts: BTreeSet<TextId>,
    /// The nodes of these texts
    nodes: BTreeSet<NodeId>,
    removed: BTreeSet<NodeId>,
    /// What is moved past these was made with them, although its positions are without them: what it inserts at the same place
    /// comes behind.
    pub are_known: bool,
}

impl Shifts {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Shift> {
        self.list.iter()
    }

    pub fn push(&mut self, shift: Shift) {
        if self.list.last() != Some(&shift) || !matches!(shift, Shift::Replace { .. }) {
            self.texts.extend(shift.texts());
            self.nodes.extend(shift.texts().map(|text| text.node));
            if let Shift::Remove { node } = shift {
                self.removed.insert(node);
            }
            self.list.push(shift);
        }
    }

    /// Use the real ids of what had an alias when these changes were noted
    pub fn resolve(&mut self, aliases: &AliasMap) {
        let are_known = self.are_known;
        let list = std::mem::take(&mut self.list).into_iter();
        let resolved = list.map(|mut shift| {
            shift.resolve(aliases);
            shift
        });
        *self = resolved.collect();
        self.are_known = are_known;
    }

    /// These changes for a view that doesn't have them, but shows operations that were made after them. The texts that those
    /// have replaced or removed are other ones there, so the changes are about the old ones, which get ids from `OLD_TEXT` and
    /// are added to `old`. What was in another text can still go there, and leave it again.
    pub fn before_replaced(
        &self,
        operations: &[Operation],
        aliases: &AliasMap,
        old: &mut BTreeSet<TextId>,
    ) -> Shifts {
        let shifts = operations.iter().filter_map(|o| o.shift(aliases));
        let is_whole = |s: &Shift| matches!(s, Shift::Replace { .. } | Shift::Remove { .. });
        let whole: Vec<_> = shifts.filter(is_whole).collect();
        let mut rename = |text: &mut TextId| {
            if text.node.index() < OLD_TEXT && whole.iter().any(|shift| shift.is_in(*text)) {
                text.node = NodeId::new(text.node.index() + OLD_TEXT);
                old.insert(*text);
            }
        };
        let renamed = self.list.iter().map(|shift| {
            let mut shift = *shift;
            match &mut shift {
                Shift::Splice { text, .. } | Shift::Replace { text } => rename(text),
                Shift::Move { from, to, .. } => {
                    rename(from);
                    rename(to);
                }
                Shift::Remove { .. } => {}
            }
            shift
        });
        renamed.collect()
    }

    /// Where a new or moved node goes. What was meant to be behind a paragraph is behind the end of its text, which can be in
    /// another one since. If the text of that sibling is split into the new node, it is behind the first part instead.
    /// `rest` are the operations from the one with the place on, as they were before these changes.
    pub fn place(&self, place: Place, rest: &[Operation], aliases: &AliasMap) -> Place {
        let Place::After(sibling) = place else {
            return place;
        };
        let moves = |s: &Shift| matches!(s, Shift::Move { .. });
        if !self.list.iter().any(moves) {
            return place;
        }
        let resolve = |id: NodeId| NodeId::new(aliases.resolve(IdKind::Node, id.index()));
        let sibling = resolve(sibling);
        if let Some(Operation::AddNode { id, .. }) = rest.first() {
            let id = resolve(*id);
            let is_split = |o: &Operation| {
                matches!(o, Operation::MoveText { from, to, .. }
                    if resolve(from.node) == sibling && resolve(to.node) == id)
            };
            if let Some(index) = rest.iter().position(is_split) {
                let mut shifts = self.clone();
                let mut first = rest[..index].to_vec();
                let mut split = vec![rest[index].clone()];
                let result = cross(&mut first, &mut shifts, aliases)
                    .and_then(|()| cross(&mut split, &mut shifts, aliases));
                // Of two parts, the text is in the last one
                if let (Ok(()), Some(Operation::MoveText { from, .. })) = (result, split.last())
                    && !from.node.is_root()
                {
                    return Place::After(from.node);
                }
            }
        }
        // The root is nobody's sibling
        let follow = |node: NodeId, shift: &Shift| match shift {
            Shift::Move { from, to, .. } if from.node == node && !to.node.is_root() => to.node,
            _ => node,
        };
        Place::After(self.list.iter().fold(sibling, follow))
    }
}

impl FromIterator<Shift> for Shifts {
    fn from_iter<T: IntoIterator<Item = Shift>>(shifts: T) -> Self {
        let mut result = Shifts::default();
        shifts.into_iter().for_each(|shift| result.push(shift));
        result
    }
}

/// The positions in an operation are not known any more
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lost;

/// Something with positions in texts that can be moved past the changes of others
pub(crate) trait Movable: Sized {
    /// The change of positions, if there is any, with the real ids
    fn shift(&self, aliases: &AliasMap) -> Option<Shift>;

    /// The text and the range, if this has a range without changing positions, with the real ids
    fn range(&self, aliases: &AliasMap) -> Option<(TextId, Range<usize>)>;

    /// The parts that become of this. For each, there is what it does, and whether it is the one that inserts
    /// something.
    fn with_shifts(self, parts: Vec<(Shift, bool)>) -> Vec<Self>;

    fn with_ranges(self, ranges: Vec<(TextId, Range<usize>)>) -> Vec<Self>;

    /// Whether what this moves to another text goes in front of what others have inserted at the same place. Usually it goes
    /// behind that.
    fn goes_in_front(&self) -> bool {
        false
    }

    /// What becomes of this if nobody knows its positions any more
    fn lost(self) -> Result<Vec<Self>, Lost>;
}

/// Returns what becomes of the item after the change that came first, and of that change if it is made after the item instead.
/// `is_later` is as for `Shift::past`.
fn cross_single<T: Movable>(
    item: T,
    first: &Shift,
    is_later: bool,
    aliases: &AliasMap,
) -> Result<(Vec<T>, Vec<Shift>), Lost> {
    let Some(own) = item.shift(aliases) else {
        let Some((text, range)) = item.range(aliases).filter(|(text, _)| first.is_in(*text)) else {
            return Ok((vec![item], vec![*first]));
        };
        if matches!(first, Shift::Replace { .. }) {
            return Ok((item.lost()?, vec![*first]));
        }
        let ranges = first.ranges(text, range);
        return Ok((item.with_ranges(ranges), vec![*first]));
    };
    if !first.touches(&own) {
        return Ok((vec![item], vec![*first]));
    }
    if let Shift::Replace { .. } | Shift::Remove { .. } = own {
        if matches!(own.past(first, is_later), Carried::Lost) {
            let instead = own.inverse().into_iter().chain([*first]);
            return Ok((item.lost()?, instead.collect()));
        }
        // What others did in this text doesn't matter afterwards, but what was moved out of it is still in the other one
        let rest = match *first {
            Shift::Move { length, to, at, .. } if !own.is_in(to) => Some(Shift::Splice {
                text: to,
                start: at,
                remove: 0,
                insert: length,
            }),
            _ => None,
        };
        return Ok((vec![item], rest.into_iter().collect()));
    }
    if item.goes_in_front()
        && let Some(first) = first.behind(&own)
    {
        return Ok((vec![item], vec![first]));
    }
    // Otherwise, the first one can be made after the opposite of the item
    let instead: Vec<_> = own.inverse().into_iter().chain([*first]).collect();
    Ok(match own.past(first, is_later) {
        Carried::Parts(parts) => {
            let shifts =
                |parts: &[(Shift, bool)]| parts.iter().map(|(s, _)| *s).collect::<Vec<_>>();
            let rest = match first.past(&own, !is_later) {
                Carried::Parts(rest) => shifts(&rest),
                Carried::Lost => instead.into_iter().chain(shifts(&parts)).collect(),
            };
            (item.with_shifts(parts), rest)
        }
        Carried::Lost => (item.lost()?, instead),
    })
}

/// Move one thing past several changes that come after each other. Returns what becomes of those if they are made
/// after it instead.
fn cross_one<T: Movable>(
    item: T,
    shifts: Vec<Shift>,
    is_later: bool,
    aliases: &AliasMap,
) -> Result<(Vec<T>, Vec<Shift>), Lost> {
    let mut items = vec![item];
    let mut rest = vec![];
    for shift in shifts {
        let mut left = vec![shift];
        let mut moved = vec![];
        for item in items {
            let (new, after) = match left.as_slice() {
                [] => (vec![item], vec![]),
                [shift] => cross_single(item, shift, is_later, aliases)?,
                _ => cross_one(item, left, is_later, aliases)?,
            };
            moved.extend(new);
            left = after;
        }
        items = moved;
        rest.extend(left);
    }
    Ok((items, rest))
}

/// Move things that are done one after the other past changes that came first. Then `shifts` is what becomes of the changes
/// if they are made after all of that instead. If this fails, both are incomplete.
pub(crate) fn cross<T: Movable>(
    items: &mut Vec<T>,
    shifts: &mut Shifts,
    aliases: &AliasMap,
) -> Result<(), Lost> {
    let concerns = |item: &T, shifts: &Shifts| {
        let own = item.shift(aliases);
        if let Some(Shift::Remove { node }) = own {
            return shifts.nodes.contains(&node);
        }
        let range = item.range(aliases).map(|(text, _)| text);
        let mut texts = own.iter().flat_map(Shift::texts).chain(range);
        texts.any(|text| shifts.texts.contains(&text) || shifts.removed.contains(&text.node))
    };
    // Usually they are about something else
    if shifts.is_empty() || !items.iter().any(|item| concerns(item, shifts)) {
        return Ok(());
    }
    for item in std::mem::take(items) {
        if concerns(&item, shifts) {
            let list = std::mem::take(&mut shifts.list);
            let (moved, after) = cross_one(item, list, !shifts.are_known, aliases)?;
            items.extend(moved);
            let are_known = shifts.are_known;
            *shifts = after.into_iter().collect();
            shifts.are_known = are_known;
        } else {
            items.push(item);
        }
    }
    Ok(())
}

/// Like `cross` for the operations of a transaction, with the places of the nodes that it adds and moves
pub(crate) fn cross_transaction(
    operations: &mut Vec<Operation>,
    places: &mut [Place],
    shifts: &mut Shifts,
    aliases: &AliasMap,
) -> Result<(), Lost> {
    if shifts.is_empty() {
        return Ok(());
    }
    let mut places = places.iter_mut();
    let old = std::mem::take(operations);
    for (index, operation) in old.iter().enumerate() {
        if crate::place::has_place(operation)
            && let Some(place) = places.next()
        {
            *place = shifts.place(*place, &old[index..], aliases);
        }
        let mut moved = vec![operation.clone()];
        cross(&mut moved, shifts, aliases)?;
        operations.extend(moved);
    }
    Ok(())
}

/// What reverses the changes of texts by some operations
pub(crate) fn inverse_shifts(operations: &[Operation], aliases: &AliasMap) -> Shifts {
    let shifts = operations.iter().rev().filter_map(|o| o.shift(aliases));
    shifts.filter_map(Shift::inverse).collect()
}

impl Movable for Operation {
    fn shift(&self, aliases: &AliasMap) -> Option<Shift> {
        let mut shift = Shift::of(self)?;
        shift.resolve(aliases);
        Some(shift)
    }

    fn range(&self, aliases: &AliasMap) -> Option<(TextId, Range<usize>)> {
        match self {
            Operation::FormatText {
                text,
                start,
                length,
                ..
            } => Some((text.resolve(aliases), *start..start + length)),
            _ => None,
        }
    }

    fn with_shifts(self, parts: Vec<(Shift, bool)>) -> Vec<Operation> {
        match self {
            Operation::SpliceText {
                insert, inherit, ..
            } => {
                let mut insert = Some(insert);
                let parts = parts
                    .into_iter()
                    .filter_map(|(shift, has_insert)| match shift {
                        Shift::Splice {
                            text,
                            start,
                            remove,
                            ..
                        } => Some(Operation::SpliceText {
                            text,
                            start,
                            remove,
                            insert: insert.take_if(|_| has_insert).unwrap_or_default(),
                            inherit,
                        }),
                        _ => None,
                    });
                parts.collect()
            }
            Operation::MoveText { .. } => {
                let parts = parts.into_iter().filter_map(|(shift, _)| match shift {
                    Shift::Move {
                        from,
                        start,
                        length,
                        to,
                        at,
                    } => Some(Operation::MoveText {
                        from,
                        start,
                        length,
                        to,
                        at,
                    }),
                    _ => None,
                });
                parts.collect()
            }
            other => vec![other],
        }
    }

    fn with_ranges(self, ranges: Vec<(TextId, Range<usize>)>) -> Vec<Operation> {
        let Operation::FormatText { format, value, .. } = self else {
            return vec![self];
        };
        let formats = ranges
            .into_iter()
            .map(|(text, range)| Operation::FormatText {
                text,
                start: range.start,
                length: range.len(),
                format,
                value: value.clone(),
            });
        formats.collect()
    }

    fn lost(self) -> Result<Vec<Operation>, Lost> {
        Err(Lost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Inherit;
    use std::collections::BTreeMap;

    fn text(id: usize) -> TextId {
        TextId::attribute(NodeId::new(id), 0)
    }

    fn splice(id: usize, start: usize, remove: usize, insert: &str) -> Operation {
        Operation::SpliceText {
            text: text(id),
            start,
            remove,
            insert: insert.to_string(),
            inherit: Inherit::None,
        }
    }

    fn moves(from: usize, start: usize, length: usize, to: usize, at: usize) -> Operation {
        Operation::MoveText {
            from: text(from),
            start,
            length,
            to: text(to),
            at,
        }
    }

    type Texts = BTreeMap<TextId, String>;

    fn texts(all: &[&str]) -> Texts {
        let all = all.iter().enumerate();
        all.map(|(i, s)| (text(i + 1), s.to_string())).collect()
    }

    /// The texts after a change that inserts these letters
    fn change(texts: &mut Texts, shift: &Shift, new: &str) {
        match *shift {
            Shift::Splice {
                text,
                start,
                remove,
                insert,
            } => {
                assert!(insert == 0 || insert == new.len(), "{shift:?}");
                let new = if insert == 0 { "" } else { new };
                let old = texts.get_mut(&text).unwrap();
                old.replace_range(start..start + remove, new);
            }
            Shift::Move {
                from,
                start,
                length,
                to,
                at,
            } => {
                let part: String = texts
                    .get_mut(&from)
                    .unwrap()
                    .drain(start..start + length)
                    .collect();
                texts.get_mut(&to).unwrap().insert_str(at, &part);
            }
            Shift::Replace { text } => _ = texts.insert(text, "?".to_string()),
            Shift::Remove { node } => texts.retain(|text, _| text.node != node),
        }
    }

    fn apply(texts: &mut Texts, operations: &[Operation]) {
        for operation in operations {
            let new = match operation {
                Operation::SpliceText { insert, .. } => insert,
                _ => "",
            };
            change(texts, &Shift::of(operation).unwrap(), new);
        }
    }

    fn after(first: Operation, second: Operation) -> String {
        let mut all = texts(&["0123456789"]);
        apply(&mut all, std::slice::from_ref(&first));
        let mut second = vec![second];
        let mut shifts = Shift::of(&first).into_iter().collect();
        cross(&mut second, &mut shifts, &AliasMap::default()).unwrap();
        apply(&mut all, &second);
        all[&text(1)].clone()
    }

    #[test]
    fn two_changes() {
        let splice = |start, remove, insert| splice(1, start, remove, insert);
        // The later one goes in front at the same position
        assert_eq!(after(splice(3, 0, "a"), splice(3, 0, "b")), "012ba3456789");
        assert_eq!(after(splice(3, 0, "a"), splice(5, 1, "b")), "012a34b6789");
        assert_eq!(after(splice(5, 1, "a"), splice(3, 0, "b")), "012b34a6789");
        // What somebody else has inserted isn't removed
        assert_eq!(after(splice(5, 0, "a"), splice(3, 4, "b")), "012ba789");
        assert_eq!(after(splice(3, 0, "a"), splice(3, 4, "b")), "012ba789");
        assert_eq!(after(splice(7, 0, "a"), splice(3, 4, "b")), "012ba789");
        assert_eq!(after(splice(5, 1, "a"), splice(3, 4, "")), "012a789");
        // What both have removed is removed once
        assert_eq!(after(splice(3, 4, ""), splice(5, 4, "")), "0129");
        assert_eq!(after(splice(3, 4, "a"), splice(5, 4, "b")), "012ab9");
        assert_eq!(after(splice(0, 10, ""), splice(5, 0, "b")), "b");
    }

    /// Splits and joins of paragraphs, with the letters that somebody else types there
    #[test]
    fn splitting_and_joining() {
        let check = |first: &[Operation], second: &[Operation], before: &[&str], after: &[&str]| {
            let mut all = texts(before);
            apply(&mut all, first);
            let mut second = second.to_vec();
            let mut shifts = first.iter().filter_map(Shift::of).collect();
            cross(&mut second, &mut shifts, &AliasMap::default()).unwrap();
            apply(&mut all, &second);
            assert_eq!(all, texts(after), "{first:?} {second:?}");
        };
        // Enter while somebody types behind the cursor, whoever is first
        let (split, typed) = ([moves(1, 2, 2, 2, 0)], [splice(1, 3, 0, "x")]);
        check(&split, &typed, &["abcd", ""], &["ab", "cxd"]);
        check(&typed, &split, &["abcd", ""], &["ab", "cxd"]);
        // At the end of the paragraph, and where it is split
        check(
            &split,
            &[splice(1, 4, 0, "x")],
            &["abcd", ""],
            &["ab", "cdx"],
        );
        check(
            &[splice(1, 4, 0, "x")],
            &split,
            &["abcd", ""],
            &["ab", "cdx"],
        );
        check(
            &split,
            &[splice(1, 2, 0, "x")],
            &["abcd", ""],
            &["abx", "cd"],
        );
        check(
            &[splice(1, 2, 0, "x")],
            &split,
            &["abcd", ""],
            &["abx", "cd"],
        );
        // Backspace while somebody types in the second paragraph
        let join = [moves(2, 0, 2, 1, 2)];
        for at in 0..=2 {
            let typed = [splice(2, at, 0, "x")];
            let result = ["abxcd", "abcxd", "abcdx"][at];
            check(&join, &typed, &["ab", "cd"], &[result, ""]);
            check(&typed, &join, &["ab", "cd"], &[result, ""]);
        }
        check(
            &join,
            &[splice(1, 2, 0, "x")],
            &["ab", "cd"],
            &["abxcd", ""],
        );
        check(
            &[splice(1, 2, 0, "x")],
            &join,
            &["ab", "cd"],
            &["abxcd", ""],
        );
        // Two people split it: the parts are in the order 1, 3, 2 or 1, 2, 3
        let (late, early) = ([moves(1, 3, 1, 2, 0)], [moves(1, 1, 3, 3, 0)]);
        check(&late, &early, &["abcd", "", ""], &["a", "d", "bc"]);
        check(&early, &late, &["abcd", "", ""], &["a", "d", "bc"]);
        // Both join the same two, and the first one has removed the second paragraph
        check(&join, &join, &["ab", "cd"], &["abcd", ""]);
        // Somebody joins what is in the same text already
        let mut back = vec![moves(1, 0, 2, 2, 2)];
        let mut shifts = join.iter().filter_map(Shift::of).collect();
        assert!(cross(&mut back, &mut shifts, &AliasMap::default()).is_err());
        // One splits what the other one joins with the paragraph before
        let split = [moves(2, 1, 1, 3, 0)];
        check(&join, &split, &["ab", "cd", ""], &["abc", "", "d"]);
        check(&split, &join, &["ab", "cd", ""], &["abc", "", "d"]);
        // Something is removed that was split in between
        let split = [moves(1, 2, 2, 2, 0)];
        check(&split, &[splice(1, 1, 2, "x")], &["abcd", ""], &["ax", "d"]);
        check(&[splice(1, 1, 2, "x")], &split, &["abcd", ""], &["ax", "d"]);
    }

    /// Two people type at the same place, and neither sees the other. What each of them types stays together.
    #[test]
    fn typing_at_the_same_place() {
        for first_count in 0..4 {
            let mut all = texts(&["[]"]);
            // What arrives at the server: some letters of one, all of the other, and then the rest
            let typed = |letters: [&str; 3]| [0, 1, 2].map(|i| splice(1, i + 1, 0, letters[i]));
            let (ann, ben) = (typed(["a", "b", "c"]), typed(["x", "y", "z"]));
            apply(&mut all, &ann[..first_count]);
            let mut known = ann[..first_count].iter().filter_map(Shift::of).collect();
            let mut moved = ben.to_vec();
            cross(&mut moved, &mut known, &AliasMap::default()).unwrap();
            apply(&mut all, &moved);
            // The rest was made after the first part, without what the other one did
            let mut others = moved.iter().filter_map(Shift::of).collect();
            let mut rest = ann[first_count..].to_vec();
            cross(&mut rest, &mut others, &AliasMap::default()).unwrap();
            apply(&mut all, &rest);
            let text = &all[&text(1)];
            assert!(text.contains("abc") && text.contains("xyz"), "{text}");
        }
    }

    /// Everything that somebody can do in three short texts
    fn all_changes(texts: &Texts, letter: &str) -> Vec<Operation> {
        let mut result = vec![];
        for (from, old) in texts {
            let from = from.node.index();
            for start in 0..=old.len() {
                for length in 0..=old.len() - start {
                    result.push(splice(from, start, length, letter));
                    result.push(splice(from, start, length, ""));
                    for (to, other) in texts.iter().filter(|(to, _)| to.node.index() != from) {
                        let to = to.node.index();
                        result
                            .extend((0..=other.len()).map(|at| moves(from, start, length, to, at)));
                    }
                }
            }
        }
        result
    }

    /// Whichever of two changes comes first, the result is the same if the other one is carried past it
    #[test]
    fn both_ways() {
        let before = texts(&["abc", "de", ""]);
        let (firsts, seconds) = (all_changes(&before, "X"), all_changes(&before, "Y"));
        let aliases = AliasMap::default();
        let (mut wrong, mut lost) = (vec![], 0);
        for first in &firsts {
            for second in &seconds {
                let mut one = before.clone();
                apply(&mut one, std::slice::from_ref(first));
                let mut moved = vec![second.clone()];
                let mut rest = Shift::of(first).into_iter().collect();
                if cross(&mut moved, &mut rest, &aliases).is_err() {
                    // Both ends are in the same text now
                    lost += 1;
                    continue;
                }
                apply(&mut one, &moved);

                let mut other = before.clone();
                apply(&mut other, std::slice::from_ref(second));
                let own = Shift::of(second).unwrap().inverse().unwrap();
                for (i, shift) in rest.iter().enumerate() {
                    // The opposite of the second one can come first
                    let is_own = i == 0 && *shift == own && rest.iter().count() > 1;
                    change(&mut other, shift, if is_own { "" } else { "X" });
                }
                if one != other {
                    let show = |texts: &Texts| texts.values().cloned().collect::<Vec<_>>();
                    wrong.push(format!(
                        "{first} {second}: {:?} {:?}",
                        show(&one),
                        show(&other)
                    ));
                }
                let letters = |texts: &Texts, l: char| {
                    texts
                        .values()
                        .flat_map(|t| t.chars())
                        .filter(|c| *c == l)
                        .count()
                };
                for (operation, letter) in [(first, 'X'), (second, 'Y')] {
                    let count = matches!(operation, Operation::SpliceText { insert, .. } if !insert.is_empty());
                    assert_eq!(
                        letters(&one, letter),
                        usize::from(count),
                        "{first} {second}: {one:?}"
                    );
                }
            }
        }
        let count = firsts.len() * seconds.len();
        assert!(lost < count / 6, "{lost} of {count}");
        assert!(
            wrong.is_empty(),
            "{} of {count}: {:#?}",
            wrong.len(),
            &wrong[..wrong.len().min(12)]
        );
    }

    #[test]
    fn a_text_that_was_replaced() {
        let replace = Shift::Replace { text: text(1) };
        let aliases = AliasMap::default();
        let lost = |operation: Operation, before: &[Shift]| {
            let mut shifts = before.iter().copied().collect();
            cross(&mut vec![operation], &mut shifts, &aliases).is_err()
        };
        assert!(lost(splice(1, 0, 0, "a"), &[replace]));
        assert!(lost(moves(1, 0, 1, 2, 0), &[replace]));
        assert!(lost(moves(2, 0, 1, 1, 0), &[replace]));
        assert!(!lost(splice(2, 0, 0, "a"), &[replace]));
        // The letters are in another text now, which was replaced after or before that
        let split = Shift::of(&moves(2, 1, 1, 1, 0)).unwrap();
        assert!(lost(splice(2, 2, 0, "a"), &[split, replace]));
        assert!(!lost(splice(2, 2, 0, "a"), &[replace, split]));
        assert!(!lost(splice(2, 1, 0, "a"), &[split, replace]));
    }

    #[test]
    fn formats_and_selections() {
        let shift = |start, remove, insert| Shift::Splice {
            text: text(1),
            start,
            remove,
            insert,
        };
        let range = |shift: Shift, range: Range<usize>| {
            let ranges = shift.ranges(text(1), range).into_iter();
            ranges.map(|(t, r)| (t.node.index(), r)).collect::<Vec<_>>()
        };
        assert_eq!(range(shift(5, 0, 2), 3..7), [(1, 3..9)]);
        assert_eq!(range(shift(3, 0, 2), 3..7), [(1, 5..9)]);
        assert_eq!(range(shift(7, 0, 2), 3..7), [(1, 3..7)]);
        assert_eq!(range(shift(2, 9, 0), 3..7), []);
        let split = Shift::of(&moves(1, 5, 5, 2, 1)).unwrap();
        assert_eq!(range(split, 3..7), [(1, 3..5), (2, 1..3)]);
        assert_eq!(range(split, 6..7), [(2, 2..3)]);
        assert_eq!(range(split, 1..5), [(1, 1..5)]);

        let at = |id, at| TextPosition { text: text(id), at };
        let cursor = |id, offset| Selection::cursor(at(id, offset));
        assert_eq!(shift(3, 0, 2).selection(cursor(1, 3), false), cursor(1, 3));
        assert_eq!(shift(3, 0, 2).selection(cursor(1, 3), true), cursor(1, 5));
        let backwards = Selection {
            anchor: at(1, 7),
            head: at(1, 3),
        };
        let moved = shift(3, 0, 2).selection(backwards, false);
        assert_eq!((moved.anchor, moved.head), (at(1, 9), at(1, 5)));
        // Whoever has split a text goes along, and the others stay
        assert_eq!(split.selection(cursor(1, 5), true), cursor(2, 1));
        assert_eq!(split.selection(cursor(1, 5), false), cursor(1, 5));
        assert_eq!(split.selection(cursor(1, 6), false), cursor(2, 2));
        let moved = split.selection(backwards, false);
        assert_eq!((moved.anchor, moved.head), (at(2, 3), at(1, 3)));
    }

    /// The new paragraph of somebody who splits one that somebody else has split already
    #[test]
    fn places_after_a_split() {
        let add = |id: usize| Operation::AddNode {
            id: NodeId::new(id),
            node_type: 0,
            parent: NodeId::ROOT_NODE,
            index_in_parent: 1,
        };
        let after = |id: usize| Place::After(NodeId::new(id));
        let first: Shifts = Shift::of(&moves(1, 3, 2, 2, 0)).into_iter().collect();
        let place = |start: usize, length: usize| {
            let rest = [add(3), moves(1, start, length, 3, 0)];
            first.place(after(1), &rest, &AliasMap::default())
        };
        assert_eq!(place(1, 4), after(1));
        assert_eq!(place(4, 1), after(2));
        // Something else that goes behind the whole paragraph
        let aliases = AliasMap::default();
        assert_eq!(first.place(after(1), &[add(3)], &aliases), after(2));
        assert_eq!(first.place(after(4), &[add(3)], &aliases), after(4));
        assert_eq!(first.place(Place::First, &[add(3)], &aliases), Place::First);

        // The text is in the root now, but that has no place among its children
        let to_root: Shifts = Shift::of(&moves(1, 0, 2, 0, 0)).into_iter().collect();
        assert_eq!(to_root.place(after(1), &[add(3)], &aliases), after(1));
    }
}
