//! Texts that several people edit at the same time (SP19).
//!
//! A text is a sequence of characters, and each of them has formats, such as bold or a link. The end of a paragraph
//! is a character as well, a line feed, which has the formats of the paragraph. So splitting and joining paragraphs
//! is only inserting and removing a character. Positions count the bytes of UTF-8.

use crate::alias::IdKind;
use crate::attributes::AttributeValue;
use crate::error::InvalidOperation;
use crate::node_id::NodeId;
use crate::node_store::NodeStore;
use crate::operation::Operation;
use crate::shift::Shift;
use std::fmt::{Display, Formatter};
use std::ops::Range;
use std::sync::Arc;

/// Pieces get a bit larger than that before they are split
const PIECE_SIZE: usize = 2048;

/// The formats of a character, by the id of an attribute name, in the order of the ids
#[derive(Debug, Clone, Default)]
pub struct Formats(Option<Arc<Vec<(usize, AttributeValue)>>>);

impl Formats {
    pub fn get(&self, id: usize) -> Option<&AttributeValue> {
        self.iter().find(|(key, _)| *key == id).map(|(_, v)| v)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (usize, &AttributeValue)> {
        let formats = self.0.as_deref().map_or(&[][..], Vec::as_slice);
        formats.iter().map(|(key, value)| (*key, value))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub fn set(&mut self, id: usize, value: Option<AttributeValue>) {
        let mut formats = self.0.take().map_or(vec![], Arc::unwrap_or_clone);
        let position = formats.binary_search_by_key(&id, |(key, _)| *key);
        match (position, value) {
            (Ok(index), Some(value)) => formats[index].1 = value,
            (Err(index), Some(value)) => formats.insert(index, (id, value)),
            (Ok(index), None) => _ = formats.remove(index),
            (Err(_), None) => {}
        }
        self.0 = (!formats.is_empty()).then(|| Arc::new(formats));
    }

    fn has(&self, id: usize, value: Option<&AttributeValue>) -> bool {
        match (self.get(id), value) {
            (Some(a), Some(b)) => is_same(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    fn for_each_id(&mut self, f: &mut impl FnMut(IdKind, &mut usize)) {
        let Some(formats) = &mut self.0 else {
            return;
        };
        let formats = Arc::make_mut(formats);
        for (key, value) in formats.iter_mut() {
            f(IdKind::Attribute, key);
            if let AttributeValue::Reference(reference) = value {
                reference.for_each_id(|kind, id| f(kind, id));
            }
        }
        formats.sort_by_key(|(key, _)| *key);
    }
}

impl PartialEq for Formats {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                let is_equal =
                    |(a, b): (&(usize, _), &(usize, _))| a.0 == b.0 && is_same(&a.1, &b.1);
                Arc::ptr_eq(a, b) || (a.len() == b.len() && a.iter().zip(b.iter()).all(is_equal))
            }
            _ => false,
        }
    }
}

fn is_same(a: &AttributeValue, b: &AttributeValue) -> bool {
    match (a, b) {
        (AttributeValue::Bool(a), AttributeValue::Bool(b)) => a == b,
        (AttributeValue::String(a), AttributeValue::String(b)) => a == b,
        _ => a.is_same(b),
    }
}

/// Whether a character can have a value as a format. Large data doesn't belong there.
pub fn can_be_format(value: &AttributeValue) -> bool {
    use AttributeValue::*;
    !matches!(value, U24(_) | Binary(_) | Image(_) | Array(_) | Text(_))
}

/// Which formats inserted text gets
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Inherit {
    #[default]
    None,
    /// Those of the character before
    Before,
    /// Those of the character after, which can be one that is removed
    After,
}

impl Inherit {
    pub(crate) fn number(self) -> u64 {
        match self {
            Inherit::None => 0,
            Inherit::Before => 1,
            Inherit::After => 2,
        }
    }

    pub(crate) fn from_number(number: u64) -> Option<Inherit> {
        [Inherit::None, Inherit::Before, Inherit::After]
            .into_iter()
            .find(|i| i.number() == number)
    }
}

/// Characters with the same formats
#[derive(Debug, Clone)]
struct Run {
    length: usize,
    formats: Formats,
}

/// A part of a text, which copies of the text share
#[derive(Debug, Clone, Default)]
struct Piece {
    text: String,
    /// None is empty, and neighbours have different formats
    runs: Vec<Run>,
}

impl Piece {
    /// The index of the run that starts at a position, which is split there if necessary
    fn split_run(&mut self, position: usize) -> usize {
        let mut start = 0;
        for index in 0..self.runs.len() {
            let run = &mut self.runs[index];
            if start == position {
                return index;
            }
            if position < start + run.length {
                let rest = Run {
                    length: start + run.length - position,
                    formats: run.formats.clone(),
                };
                run.length = position - start;
                self.runs.insert(index + 1, rest);
                return index + 1;
            }
            start += run.length;
        }
        self.runs.len()
    }

    /// Join runs with the same formats, from the one before `first` to the one at `last`
    fn join_runs(&mut self, first: usize, last: usize) {
        for index in (first.max(1)..=last).rev() {
            if index < self.runs.len() && self.runs[index - 1].formats == self.runs[index].formats {
                self.runs[index - 1].length += self.runs[index].length;
                self.runs.remove(index);
            }
        }
    }

    fn remove(&mut self, range: Range<usize>) {
        let first = self.split_run(range.start);
        let last = self.split_run(range.end);
        self.runs.drain(first..last);
        self.join_runs(first, first);
        self.text.replace_range(range, "");
    }

    fn insert(&mut self, position: usize, text: &str, formats: Formats) {
        if text.is_empty() {
            return;
        }
        let index = self.split_run(position);
        let length = text.len();
        self.runs.insert(index, Run { length, formats });
        self.join_runs(index, index + 1);
        self.text.insert_str(position, text);
    }

    fn format(&mut self, range: Range<usize>, id: usize, value: Option<&AttributeValue>) {
        let first = self.split_run(range.start);
        let last = self.split_run(range.end);
        for run in &mut self.runs[first..last] {
            if !run.formats.has(id, value) {
                run.formats.set(id, value.cloned());
            }
        }
        self.join_runs(first, last);
    }

    fn append(&mut self, other: Piece) {
        let end = self.runs.len();
        self.text.push_str(&other.text);
        self.runs.extend(other.runs);
        self.join_runs(end, end);
    }

    /// Cut off everything from a position on
    fn split_off(&mut self, position: usize) -> Piece {
        let index = self.split_run(position);
        Piece {
            text: self.text.split_off(position),
            runs: self.runs.split_off(index),
        }
    }

    fn formats_at(&self, position: usize) -> Formats {
        let mut end = 0;
        let mut runs = self.runs.iter();
        let run = runs.find(|run| {
            end += run.length;
            position < end
        });
        run.map(|run| run.formats.clone()).unwrap_or_default()
    }
}

/// A sequence of characters with formats. Copies share what is the same.
#[derive(Clone, Default)]
pub struct Text {
    /// None is empty
    pieces: Vec<Arc<Piece>>,
    length: usize,
}

impl Text {
    pub fn new() -> Text {
        Text::default()
    }

    /// The number of bytes
    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// The index of the piece with the character at a position, and where the piece starts. At the end, that is
    /// the last piece.
    fn find(&self, position: usize) -> (usize, usize) {
        let mut start = 0;
        for (index, piece) in self.pieces.iter().enumerate() {
            let end = start + piece.text.len();
            if position < end || index + 1 == self.pieces.len() {
                return (index, start);
            }
            start = end;
        }
        (0, 0)
    }

    /// Whether a position is between two characters, or at an end
    pub fn is_boundary(&self, position: usize) -> bool {
        if position == 0 || position == self.length {
            return true;
        }
        let (index, start) = self.find(position);
        let piece = self.pieces.get(index);
        piece.is_some_and(|piece| piece.text.is_char_boundary(position - start))
    }

    fn check(&self, start: usize, length: usize) -> Result<Range<usize>, InvalidOperation> {
        let end = start.checked_add(length);
        let end = end.filter(|end| *end <= self.length && self.is_boundary(*end));
        match end {
            Some(end) if self.is_boundary(start) => Ok(start..end),
            _ => Err(InvalidOperation::TextPosition { start, length }),
        }
    }

    /// The formats of the character at a position. There are none at the end.
    pub fn formats_at(&self, position: usize) -> Formats {
        let (index, start) = self.find(position);
        let piece = self.pieces.get(index);
        piece
            .map(|piece| piece.formats_at(position - start))
            .unwrap_or_default()
    }

    fn inherited(&self, position: usize, inherit: Inherit) -> Formats {
        match inherit {
            Inherit::None => Formats::default(),
            Inherit::Before if position == 0 => Formats::default(),
            Inherit::Before => self.formats_at(position - 1),
            Inherit::After => self.formats_at(position),
        }
    }

    /// Remove characters, and insert others in their place
    pub fn splice(
        &mut self,
        start: usize,
        remove: usize,
        insert: &str,
        inherit: Inherit,
    ) -> Result<(), InvalidOperation> {
        let range = self.check(start, remove)?;
        let formats = self.inherited(start, inherit);
        self.remove(range);
        self.insert(start, insert, formats);
        Ok(())
    }

    fn remove(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let (first, mut start) = self.find(range.start);
        let mut index = first;
        let mut left = range.len();
        while left > 0 {
            let from = range.start.max(start) - start;
            let length = self.pieces[index].text.len();
            let to = length.min(from + left);
            left -= to - from;
            if to - from == length {
                self.pieces.remove(index);
            } else {
                Arc::make_mut(&mut self.pieces[index]).remove(from..to);
                index += 1;
                // What is left of this one is before the range, or this was the last one
                start += from;
            }
        }
        self.length -= range.len();
        // Otherwise a text of which much was removed would have many small pieces
        let first = first.saturating_sub(1);
        for index in (first..first + 2).rev() {
            if let [a, b, ..] = &self.pieces[index.min(self.pieces.len())..]
                && a.text.len() + b.text.len() <= PIECE_SIZE
            {
                let next = Arc::unwrap_or_clone(self.pieces.remove(index + 1));
                Arc::make_mut(&mut self.pieces[index]).append(next);
            }
        }
    }

    fn insert(&mut self, position: usize, text: &str, formats: Formats) {
        if text.is_empty() {
            return;
        }
        self.length += text.len();
        let (index, start) = self.find(position);
        if self.pieces.is_empty() {
            self.pieces.push(Arc::default());
        }
        let position = position - start;
        let piece = Arc::make_mut(&mut self.pieces[index]);
        if piece.text.len() + text.len() <= 2 * PIECE_SIZE {
            piece.insert(position, text, formats);
            return;
        }
        let rest = piece.split_off(position);
        let mut new = vec![];
        let mut text = text;
        while !text.is_empty() {
            let (part, after) = text.split_at(text.floor_char_boundary(PIECE_SIZE));
            let mut piece = Piece::default();
            piece.insert(0, part, formats.clone());
            new.push(piece);
            text = after;
        }
        new.push(rest);
        let new = new.into_iter().filter(|piece| !piece.text.is_empty());
        self.pieces.splice(index + 1..index + 1, new.map(Arc::new));
        if self.pieces[index].text.is_empty() {
            self.pieces.remove(index);
        }
    }

    /// Set a format of a range of characters, or remove it
    pub fn format(
        &mut self,
        start: usize,
        length: usize,
        id: usize,
        value: Option<&AttributeValue>,
    ) -> Result<(), InvalidOperation> {
        let range = self.check(start, length)?;
        if range.is_empty() {
            return Ok(());
        }
        let (mut index, mut start) = self.find(range.start);
        while start < range.end {
            let end = start + self.pieces[index].text.len();
            let part = range.start.max(start) - start..range.end.min(end) - start;
            Arc::make_mut(&mut self.pieces[index]).format(part, id, value);
            start = end;
            index += 1;
        }
        Ok(())
    }

    /// Add characters at the end
    pub fn push(&mut self, text: &str, formats: Formats) {
        self.insert(self.length, text, formats);
    }

    /// Add another text at the end, with its formats
    pub fn append(&mut self, other: &Text) {
        for (text, formats) in other.chunks() {
            self.push(text, formats.clone());
        }
    }

    /// The parts of the text, in order. The same formats can be in several of them.
    pub fn chunks(&self) -> impl Iterator<Item = (&str, &Formats)> {
        self.pieces.iter().flat_map(|piece| {
            let mut start = 0;
            piece.runs.iter().map(move |run| {
                let range = start..start + run.length;
                start = range.end;
                (&piece.text[range], &run.formats)
            })
        })
    }

    /// The ranges with the same formats, which are as long as possible
    pub fn runs(&self) -> Vec<(Range<usize>, Formats)> {
        self.runs_in(0..self.length)
    }

    /// Like `runs`, but only for a part of the text
    pub fn runs_in(&self, range: Range<usize>) -> Vec<(Range<usize>, Formats)> {
        let mut result: Vec<(Range<usize>, Formats)> = vec![];
        let (first, mut start) = self.find(range.start);
        for piece in self.pieces.iter().skip(first) {
            if start >= range.end {
                break;
            }
            for run in &piece.runs {
                let part = start.max(range.start)..(start + run.length).min(range.end);
                start += run.length;
                if part.is_empty() {
                    continue;
                }
                match result.last_mut() {
                    Some((last, formats)) if *formats == run.formats => last.end = part.end,
                    _ => result.push((part, run.formats.clone())),
                }
            }
        }
        result
    }

    /// The characters of a range without formats. The range must be valid.
    pub fn string(&self, range: Range<usize>) -> String {
        let mut result = String::with_capacity(range.len());
        let (first, mut start) = self.find(range.start);
        for piece in self.pieces.iter().skip(first) {
            if start >= range.end {
                break;
            }
            let end = start + piece.text.len();
            result
                .push_str(&piece.text[range.start.max(start) - start..range.end.min(end) - start]);
            start = end;
        }
        result
    }

    /// A part of the text
    pub fn slice(&self, start: usize, length: usize) -> Result<Text, InvalidOperation> {
        let range = self.check(start, length)?;
        let string = self.string(range.clone());
        let mut result = Text::new();
        for (run, formats) in self.runs_in(range) {
            result.push(&string[run.start - start..run.end - start], formats);
        }
        Ok(result)
    }

    pub(crate) fn for_each_id(&mut self, mut f: impl FnMut(IdKind, &mut usize)) {
        for piece in &mut self.pieces {
            if piece.runs.iter().any(|run| !run.formats.is_empty()) {
                for run in &mut Arc::make_mut(piece).runs {
                    run.formats.for_each_id(&mut f);
                }
            }
        }
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Text {
        let mut result = Text::new();
        result.push(text, Formats::default());
        result
    }
}

/// The same for texts that are equal
impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "Text({:?}, {:?})", self.to_string(), self.runs())
    }
}

/// Without the formats
impl Display for Text {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        self.pieces.iter().try_for_each(|p| f.write_str(&p.text))
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        if self.length != other.length {
            return false;
        }
        // Usually most of it is shared
        let is_shared = self.pieces.len() == other.pieces.len()
            && self
                .pieces
                .iter()
                .zip(&other.pieces)
                .all(|(a, b)| Arc::ptr_eq(a, b));
        is_shared || (self.to_string() == other.to_string() && self.runs() == other.runs())
    }
}

/// What somebody has selected in a text, or where the cursor is
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Selection {
    pub node: NodeId,
    /// The id of the attribute with the text
    pub attribute: usize,
    /// Where the selection started. The same as `head` if nothing is selected.
    pub anchor: usize,
    /// Where the cursor is
    pub head: usize,
}

impl Selection {
    pub fn text<'a>(&self, nodes: &'a NodeStore) -> Option<&'a Text> {
        let mut attributes = nodes.get(self.node)?.attributes.iter();
        match &attributes.find(|a| a.key == self.attribute)?.value {
            AttributeValue::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Correct it if somebody has replaced the text. `None` if there is no text any more.
    pub fn within(self, nodes: &NodeStore) -> Option<Selection> {
        let text = self.text(nodes)?;
        let valid = |position: usize| {
            let mut position = position.min(text.len());
            while !text.is_boundary(position) {
                position -= 1;
            }
            position
        };
        Some(Selection {
            anchor: valid(self.anchor),
            head: valid(self.head),
            ..self
        })
    }

    /// Where it is after some operations. With `follows`, a cursor is behind what is inserted at its place, as it is
    /// for whoever has typed that. If the text is replaced, it goes to the start.
    pub fn after(mut self, operations: &[Operation], follows: bool) -> Selection {
        for operation in operations {
            if self.is_replaced_by(operation) {
                (self.anchor, self.head) = (0, 0);
            } else if let Some(shift) = Shift::of(operation) {
                self = shift.selection(self, follows);
            }
        }
        self
    }

    pub(crate) fn is_replaced_by(&self, operation: &Operation) -> bool {
        match operation {
            Operation::SetAttribute {
                node, attribute, ..
            }
            | Operation::SetArray {
                node, attribute, ..
            }
            | Operation::RemoveAttribute { node, attribute } => {
                (*node, *attribute) == (self.node, self.attribute)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold(value: bool) -> Option<AttributeValue> {
        value.then_some(AttributeValue::Bool(true))
    }

    fn show(text: &Text) -> String {
        let string = text.to_string();
        let runs = text.runs();
        let show = |(range, formats): &(Range<usize>, Formats)| {
            let ids: Vec<_> = formats.iter().map(|(id, _)| id.to_string()).collect();
            format!("{}<{}>", &string[range.clone()], ids.join(","))
        };
        runs.iter().map(show).collect()
    }

    #[test]
    fn formats_follow_their_characters() {
        let mut text = Text::from("one two three");
        text.format(4, 3, 1, bold(true).as_ref()).unwrap();
        assert_eq!(show(&text), "one <>two<1> three<>");
        text.splice(0, 0, "zero ", Inherit::Before).unwrap();
        assert_eq!(show(&text), "zero one <>two<1> three<>");
        // At the end of the bold word, in it, and before it
        text.splice(12, 0, "s", Inherit::Before).unwrap();
        text.splice(10, 0, "h", Inherit::Before).unwrap();
        text.splice(9, 0, "-", Inherit::None).unwrap();
        assert_eq!(show(&text), "zero one -<>thwos<1> three<>");
        text.format(11, 2, 2, bold(true).as_ref()).unwrap();
        assert_eq!(show(&text), "zero one -<>t<1>hw<1,2>os<1> three<>");
        text.format(0, text.len(), 2, None).unwrap();
        text.format(0, text.len(), 1, None).unwrap();
        assert_eq!(show(&text), "zero one -thwos three<>");
    }

    #[test]
    fn positions_are_checked() {
        let mut text = Text::from("aé");
        assert!(text.splice(2, 0, "x", Inherit::None).is_err());
        assert!(text.splice(1, 1, "", Inherit::None).is_err());
        assert!(text.splice(1, usize::MAX, "", Inherit::None).is_err());
        assert!(text.format(0, 4, 1, None).is_err());
        assert!(text.slice(3, 1).is_err());
        text.splice(1, 2, "ü", Inherit::After).unwrap();
        assert_eq!(text.to_string(), "aü");
    }

    /// Compare many edits with a list of characters
    #[test]
    fn same_as_a_list() {
        let mut seed = 7u64;
        let mut random = |limit: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % limit
        };
        let mut text = Text::new();
        let mut list: Vec<(char, bool)> = vec![];
        for round in 0..4000 {
            let boundary = |list: &[(char, bool)], index: usize| -> usize {
                list[..index].iter().map(|(c, _)| c.len_utf8()).sum()
            };
            let start = random(list.len() + 1);
            let most = if round % 500 == 499 { 9000 } else { 20 };
            let end = (start + random(most)).min(list.len());
            let bytes = boundary(&list, start)..boundary(&list, end);
            if random(4) == 0 {
                let is_bold = random(2) == 0;
                let value = bold(is_bold);
                text.format(bytes.start, bytes.len(), 3, value.as_ref())
                    .unwrap();
                list[start..end].iter_mut().for_each(|c| c.1 = is_bold);
            } else {
                let count = random(if round % 300 == 0 { 9000 } else { 30 });
                let new: String = (0..count).map(|i| ['a', 'é', '\n'][i % 3]).collect();
                let inherits = start > 0 && list[start - 1].1;
                text.splice(bytes.start, bytes.len(), &new, Inherit::Before)
                    .unwrap();
                list.splice(start..end, new.chars().map(|c| (c, inherits)));
            }
            if round % 100 == 0 || list.len() < 50 {
                let mut expected = Text::new();
                for (c, is_bold) in &list {
                    let mut formats = Formats::default();
                    formats.set(3, bold(*is_bold));
                    expected.push(&c.to_string(), formats);
                }
                assert!(text == expected);
                assert_eq!(text.len(), expected.len());
                assert!(text.pieces.iter().all(|p| p.text.len() <= 2 * PIECE_SIZE));
                assert!(text.pieces.iter().all(|p| !p.text.is_empty()));
            }
        }
        assert!(text.pieces.len() > 2);
    }
}
