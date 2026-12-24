//! Moving positions in texts past what others have changed (SP19).
//!
//! The server decides the order of all changes. One that was made without knowing the last changes has old positions,
//! so the server moves them past those, and every client does the same with what it hasn't sent yet, and with what it
//! would undo. Positions in a file are always final, so a reader needs none of this.

use crate::alias::{AliasMap, IdKind};
use crate::node_id::NodeId;
use crate::operation::Operation;
use crate::text::Selection;
use std::ops::Range;

/// What a change of a text does to the positions in it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shift {
    pub node: NodeId,
    pub attribute: usize,
    pub start: usize,
    pub remove: usize,
    /// How much is inserted at `start`
    pub insert: usize,
}

impl Shift {
    /// `None` if an operation moves no positions
    pub fn of(operation: &Operation) -> Option<Shift> {
        match operation {
            Operation::SpliceText {
                node,
                attribute,
                start,
                remove,
                insert,
                ..
            } => Some(Shift {
                node: *node,
                attribute: *attribute,
                start: *start,
                remove: *remove,
                insert: insert.len(),
            }),
            _ => None,
        }
    }

    /// What reverses it
    pub(crate) fn inverse(self) -> Shift {
        Shift {
            remove: self.insert,
            insert: self.remove,
            ..self
        }
    }

    pub(crate) fn resolve(&mut self, aliases: &AliasMap) {
        self.node = NodeId::new(aliases.resolve(IdKind::Node, self.node.index()));
        self.attribute = aliases.resolve(IdKind::Attribute, self.attribute);
    }

    /// Where a position is afterwards. Without `follows`, one where something is inserted stays in front of that.
    pub fn position(&self, position: usize, follows: bool) -> usize {
        if position < self.start || (position == self.start && !follows) {
            position
        } else {
            self.start + self.insert + position.saturating_sub(self.start + self.remove)
        }
    }

    pub fn selection(&self, selection: Selection, follows: bool) -> Selection {
        if (selection.node, selection.attribute) != (self.node, self.attribute) {
            return selection;
        }
        let Selection { anchor, head, .. } = selection;
        if anchor == head {
            let head = self.position(head, follows);
            return Selection {
                anchor: head,
                head,
                ..selection
            };
        }
        // What is inserted at the ends isn't selected
        let start = self.position(anchor.min(head), true);
        let end = self.position(anchor.max(head), false).max(start);
        let (anchor, head) = if anchor < head {
            (start, end)
        } else {
            (end, start)
        };
        Selection {
            anchor,
            head,
            ..selection
        }
    }

    /// Move a range with formats. What is inserted inside gets them as well.
    pub(crate) fn range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.position(range.start, true);
        start..self.position(range.end, false).max(start)
    }

    /// Move this past another change of the same text that was made at the same time. The result can have two parts, to
    /// be made in that order, because what somebody else has inserted in between is not removed.
    ///
    /// If both insert something at the same position, the one with `goes_first` is in front. That has to be the later
    /// one: what somebody types then stays together, even if somebody else types at the same place.
    pub(crate) fn past(&self, other: &Shift, goes_first: bool) -> Vec<Part> {
        let end = self.start + self.remove;
        let other_end = other.start + other.remove;
        let before = other.start.min(end).saturating_sub(self.start);
        let after = end.saturating_sub(self.start.max(other_end));
        let is_in_front = self.start < other.start || (self.start == other.start && goes_first);
        if !is_in_front {
            // Nothing is left of the part before
            return vec![Part {
                start: other.position(self.start, true),
                remove: after,
                has_insert: true,
            }];
        }
        if other.insert == 0 || after == 0 {
            return vec![Part {
                start: self.start,
                remove: before + after,
                has_insert: true,
            }];
        }
        let rest = Part {
            start: other.start + other.insert + self.start.max(other_end) - other_end,
            remove: after,
            has_insert: false,
        };
        let first = Part {
            start: self.start,
            remove: before,
            has_insert: true,
        };
        vec![rest, first]
    }

    fn all_past(&self, other: &Shift) -> Vec<Shift> {
        let parts = self.past(other, false).into_iter();
        let parts = parts.map(|part| Shift {
            start: part.start,
            remove: part.remove,
            insert: if part.has_insert { self.insert } else { 0 },
            ..*self
        });
        parts.filter(|s| s.insert + s.remove > 0).collect()
    }
}

/// A part of a change that was moved
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Part {
    pub start: usize,
    pub remove: usize,
    /// Whether this is the one that inserts what the change inserts
    pub has_insert: bool,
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
        if std::mem::take(&mut is_first) {
            let Shift {
                node,
                attribute,
                start,
                ..
            } = shift;
            selection = Selection {
                node,
                attribute,
                anchor: start,
                head: start,
            };
        }
        selection = shift.selection(selection, true);
    }
    Some(selection)
}

/// Something with positions in a text that can be moved past the changes of others
pub(crate) trait Movable: Sized {
    /// The text and the change of its positions, if there is any
    fn shift(&self, aliases: &AliasMap) -> Option<Shift>;

    /// Whether this replaces a text, so that changes by others before that don't matter afterwards
    fn replaces(&self, shift: &Shift, aliases: &AliasMap) -> bool;

    /// Whether this has positions in the same text
    fn is_in(&self, shift: &Shift, aliases: &AliasMap) -> bool;

    /// What becomes of this after `shift`, which came first
    fn moved(self, shift: &Shift) -> Vec<Self>;
}

/// Move one thing past several changes that come after each other. Returns what becomes of those if they are made
/// after it instead.
fn cross_one<T: Movable>(item: T, shifts: Vec<Shift>, aliases: &AliasMap) -> (Vec<T>, Vec<Shift>) {
    let mut items = vec![item];
    let mut rest = vec![];
    for shift in shifts {
        let mut left = vec![shift];
        let mut moved = vec![];
        for item in items {
            let (new, after) = match left.as_slice() {
                [] => (vec![item], vec![]),
                [shift] => cross_single(item, shift, aliases),
                _ => cross_one(item, left, aliases),
            };
            moved.extend(new);
            left = after;
        }
        items = moved;
        rest.extend(left);
    }
    (items, rest)
}

fn cross_single<T: Movable>(item: T, shift: &Shift, aliases: &AliasMap) -> (Vec<T>, Vec<Shift>) {
    if item.replaces(shift, aliases) {
        return (vec![item], vec![]);
    }
    if !item.is_in(shift, aliases) {
        return (vec![item], vec![*shift]);
    }
    let after = match item.shift(aliases) {
        Some(own) => shift.all_past(&own),
        None => vec![*shift],
    };
    (item.moved(shift), after)
}

/// Move things that are done one after the other past changes that came first. Returns what becomes of the changes
/// if they are made after all of that instead.
pub(crate) fn cross<T: Movable>(
    items: &mut Vec<T>,
    mut shifts: Vec<Shift>,
    aliases: &AliasMap,
) -> Vec<Shift> {
    let concerns =
        |item: &T, shift: &Shift| item.is_in(shift, aliases) || item.replaces(shift, aliases);
    if !items
        .iter()
        .any(|item| shifts.iter().any(|shift| concerns(item, shift)))
    {
        // Usually they are about something else
        return shifts;
    }
    for item in std::mem::take(items) {
        let (moved, after) = cross_one(item, shifts, aliases);
        items.extend(moved);
        shifts = after;
    }
    shifts
}

/// What reverses the changes of texts by some operations
pub(crate) fn inverse_shifts(operations: &[Operation], aliases: &AliasMap) -> Vec<Shift> {
    let shifts = operations.iter().rev().filter_map(Shift::of);
    let resolved = shifts.map(|mut shift| {
        shift.resolve(aliases);
        shift.inverse()
    });
    resolved.collect()
}

impl Movable for Operation {
    fn shift(&self, aliases: &AliasMap) -> Option<Shift> {
        let mut shift = Shift::of(self)?;
        shift.resolve(aliases);
        Some(shift)
    }

    fn replaces(&self, shift: &Shift, aliases: &AliasMap) -> bool {
        match self {
            Operation::SetAttribute {
                node, attribute, ..
            }
            | Operation::SetArray {
                node, attribute, ..
            }
            | Operation::RemoveAttribute { node, attribute } => {
                is_same(shift, *node, *attribute, aliases)
            }
            _ => false,
        }
    }

    fn is_in(&self, shift: &Shift, aliases: &AliasMap) -> bool {
        match self {
            Operation::SpliceText {
                node, attribute, ..
            }
            | Operation::FormatText {
                node, attribute, ..
            } => is_same(shift, *node, *attribute, aliases),
            _ => false,
        }
    }

    fn moved(self, shift: &Shift) -> Vec<Operation> {
        match self {
            Operation::SpliceText {
                node,
                attribute,
                start,
                remove,
                insert,
                inherit,
            } => {
                let own = Shift {
                    start,
                    remove,
                    insert: insert.len(),
                    ..*shift
                };
                let mut insert = Some(insert);
                let parts = own.past(shift, true).into_iter();
                let parts = parts.map(|part| {
                    let insert = insert.take_if(|_| part.has_insert);
                    (part, insert.unwrap_or_default())
                });
                let parts = parts.filter(|(part, insert)| part.remove > 0 || !insert.is_empty());
                let operations = parts.map(|(part, insert)| Operation::SpliceText {
                    node,
                    attribute,
                    start: part.start,
                    remove: part.remove,
                    insert,
                    inherit,
                });
                operations.collect()
            }
            Operation::FormatText {
                node,
                attribute,
                start,
                length,
                format,
                value,
            } => {
                let range = shift.range(start..start + length);
                if range.is_empty() {
                    return vec![];
                }
                vec![Operation::FormatText {
                    node,
                    attribute,
                    start: range.start,
                    length: range.len(),
                    format,
                    value,
                }]
            }
            other => vec![other],
        }
    }
}

pub(crate) fn is_same(shift: &Shift, node: NodeId, attribute: usize, aliases: &AliasMap) -> bool {
    aliases.resolve(IdKind::Node, node.index()) == shift.node.index()
        && aliases.resolve(IdKind::Attribute, attribute) == shift.attribute
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Inherit, Text};

    const NODE: NodeId = NodeId::ROOT_NODE;

    fn splice(start: usize, remove: usize, insert: &str) -> Operation {
        Operation::SpliceText {
            node: NODE,
            attribute: 0,
            start,
            remove,
            insert: insert.to_string(),
            inherit: Inherit::None,
        }
    }

    fn apply(text: &mut String, operations: &[Operation]) {
        for operation in operations {
            if let Operation::SpliceText {
                start,
                remove,
                insert,
                ..
            } = operation
            {
                text.replace_range(*start..start + remove, insert);
            }
        }
    }

    fn after(first: Operation, second: Operation) -> String {
        let mut text = "0123456789".to_string();
        apply(&mut text, std::slice::from_ref(&first));
        let mut second = vec![second];
        cross(
            &mut second,
            vec![Shift::of(&first).unwrap()],
            &AliasMap::default(),
        );
        apply(&mut text, &second);
        text
    }

    #[test]
    fn two_changes() {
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

    /// Two people type at the same place, and neither sees the other. What each of them types stays together.
    #[test]
    fn typing_at_the_same_place() {
        for first_count in 0..4 {
            let mut text = "[]".to_string();
            // What arrives at the server: some letters of one, all of the other, and then the rest
            let ann = [splice(1, 0, "a"), splice(2, 0, "b"), splice(3, 0, "c")];
            let ben = [splice(1, 0, "x"), splice(2, 0, "y"), splice(3, 0, "z")];
            apply(&mut text, &ann[..first_count]);
            let known: Vec<_> = ann[..first_count].iter().filter_map(Shift::of).collect();
            let mut moved = ben.to_vec();
            cross(&mut moved, known, &AliasMap::default());
            apply(&mut text, &moved);
            // The rest was made after the first part, without what the other one did
            let others: Vec<_> = moved.iter().filter_map(Shift::of).collect();
            let mut rest = ann[first_count..].to_vec();
            cross(&mut rest, others, &AliasMap::default());
            apply(&mut text, &rest);
            assert!(text.contains("abc") && text.contains("xyz"), "{text}");
        }
    }

    /// Whichever comes first, the result is the same, except for the order of what is inserted at one position
    #[test]
    fn both_ways() {
        let mut seed = 1u64;
        let mut random = |limit: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % limit
        };
        let mut changes = |letter: &str, length: usize| {
            let mut length = length;
            let mut result = vec![];
            for _ in 0..1 + random(3) {
                let start = random(length + 1);
                let remove = random(3.min(length - start) + 1);
                let insert = letter.repeat(random(3));
                length = length - remove + insert.len();
                result.push(splice(start, remove, &insert));
            }
            result
        };
        let aliases = AliasMap::default();
        for _ in 0..20_000 {
            let (first, second) = (changes("a", 10), changes("b", 10));
            let shifts = |o: &[Operation]| o.iter().filter_map(Shift::of).collect::<Vec<_>>();
            let mut moved = second.clone();
            let rest = cross(&mut moved, shifts(&first), &aliases);
            let mut one = "0123456789".to_string();
            apply(&mut one, &first);
            apply(&mut one, &moved);

            let mut other = "0123456789".to_string();
            apply(&mut other, &second);
            for shift in &rest {
                let end = shift.start + shift.remove;
                other.replace_range(shift.start..end, &"a".repeat(shift.insert));
            }
            assert_eq!(one, other, "{first:?} {second:?}");
        }
    }

    #[test]
    fn formats_and_selections() {
        let shift = |start, remove, insert| Shift {
            node: NODE,
            attribute: 0,
            start,
            remove,
            insert,
        };
        assert_eq!(shift(5, 0, 2).range(3..7), 3..9);
        assert_eq!(shift(3, 0, 2).range(3..7), 5..9);
        assert_eq!(shift(7, 0, 2).range(3..7), 3..7);
        assert_eq!(shift(2, 9, 0).range(3..7), 2..2);
        let cursor = |head| Selection {
            node: NODE,
            attribute: 0,
            anchor: head,
            head,
        };
        assert_eq!(shift(3, 0, 2).selection(cursor(3), false), cursor(3));
        assert_eq!(shift(3, 0, 2).selection(cursor(3), true), cursor(5));
        let backwards = Selection {
            anchor: 7,
            ..cursor(3)
        };
        let moved = shift(3, 0, 2).selection(backwards, false);
        assert_eq!((moved.anchor, moved.head), (9, 5));
        // The same as for a text
        let mut text = Text::from("0123456789");
        text.splice(3, 2, "ab", Inherit::None).unwrap();
        assert_eq!(text.string(shift(3, 2, 2).range(5..7)), "56");
    }
}
