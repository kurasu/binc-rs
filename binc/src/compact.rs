//! Removing the history before some point (SP11). The result is an ordinary document, which starts with operations that
//! make the state at that point, followed by the rest of the history as it was.

use crate::array::{Array, Data};
use crate::attributes::AttributeValue;
use crate::comments::{Comment, CommentId};
use crate::diff::compare;
use crate::document::Document;
use crate::error::Error;
use crate::hash::{RunningHash, is_checkpoint};
use crate::journal::Journal;
use crate::name_dictionary::NameDictionary;
use crate::node_id::NodeId;
use crate::node_store::{Node, NodeStore};
use crate::operation::{Operation, TransactionInfo};
use crate::packed::BLOCK;
use crate::parallel::in_parallel;
use std::collections::BTreeSet;
use uuid::Uuid;

/// The message of the transactions that make the first state. People read it in the history. Nothing in the format
/// depends on it, but this library doesn't undo them.
pub const MESSAGE: &str = "Earlier history was removed";

/// Read how much history to keep, such as `30d`, `8w`, `6m` or `2y`, or `nothing`. Returns milliseconds. A month has 30 days,
/// and a year 365.
pub fn parse_age(text: &str) -> Option<u64> {
    const DAY: u64 = 24 * 3600 * 1000;
    if text == "nothing" {
        return Some(0);
    }
    let (number, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let unit = match unit {
        "d" => DAY,
        "w" => 7 * DAY,
        "m" => 30 * DAY,
        "y" => 365 * DAY,
        _ => return None,
    };
    let number: u64 = number.parse().ok().filter(|n| *n > 0)?;
    number.checked_mul(unit)
}

fn info(operation: &Operation) -> Option<&TransactionInfo> {
    match operation {
        Operation::Transaction { info, .. } | Operation::Snapshot { info } => Some(info),
        _ => None,
    }
}

impl Journal {
    /// The revision at which the history starts, if what was before it has been removed, and otherwise 0
    pub fn beginning(&self) -> usize {
        let mut result = 0;
        for transaction in self.transactions() {
            match &self.operations()[transaction.start] {
                Operation::Transaction { info, .. }
                    if info.author.is_empty() && info.message.starts_with(MESSAGE) =>
                {
                    result = transaction.end;
                }
                Operation::Checkpoint { .. } => {}
                _ => break,
            }
        }
        result
    }

    /// The revision before which everything is older than a time, in milliseconds since 1970. It is where the
    /// history can begin that is worth keeping.
    ///
    /// Not every transaction tells when it was made. Such a one may be as new as the next one that does.
    pub fn revision_at(&self, time: u64) -> usize {
        let mut result = 0;
        for transaction in self.transactions() {
            match info(&self.operations()[transaction.start]).map(|info| info.time) {
                None | Some(0) => {}
                Some(t) if t < time => result = transaction.end,
                Some(_) => break,
            }
        }
        result
    }

    /// The time of the first transaction in the history that has one, without the first state of a compacted document
    pub fn oldest_time(&self) -> Option<u64> {
        let mut transactions = self.transactions_from(self.beginning());
        transactions.find_map(|t| {
            let info = info(&self.operations()[t.start]);
            info.map(|info| info.time).filter(|time| *time > 0)
        })
    }
}

/// An edit whose elements may still have to be packed, which is done in parallel
enum Edit<'a> {
    Ready(Operation),
    Set {
        node: NodeId,
        attribute: usize,
        array: &'a Array,
    },
    Update {
        node: NodeId,
        attribute: usize,
        array: &'a Array,
        start: Vec<usize>,
        size: Vec<usize>,
    },
}

impl Edit<'_> {
    /// `None` if it is ready
    fn pack(&self) -> Option<Operation> {
        match self {
            Edit::Ready(_) => None,
            Edit::Set {
                node,
                attribute,
                array,
            } => {
                let value = AttributeValue::Array((*array).clone());
                let (node, attribute) = (*node, *attribute);
                let set = Operation::SetAttribute {
                    node,
                    attribute,
                    value,
                };
                Some(set.into_stored())
            }
            Edit::Update {
                node,
                attribute,
                array,
                start,
                size,
            } => {
                let part = array.range(start, size).expect("it is a part of the array");
                Some(Operation::UpdateArray {
                    node: *node,
                    attribute: *attribute,
                    element: array.element(),
                    start: start.clone(),
                    size: size.clone(),
                    data: Data::pack(&part),
                })
            }
        }
    }
}

fn pack(edits: Vec<Edit>) -> Vec<Operation> {
    let is_open = |(_, edit): &(usize, &Edit)| !matches!(edit, Edit::Ready(_));
    let open = edits.iter().enumerate().filter(is_open);
    let open: Vec<usize> = open.map(|(index, _)| index).collect();
    let packed = in_parallel(open.len(), |i| edits[open[i]].pack());
    let mut packed = packed.into_iter().flatten();
    let operations = edits.into_iter().map(|edit| match edit {
        Edit::Ready(operation) => operation,
        _ => packed.next().expect("there is one for each"),
    });
    operations.collect()
}

fn add_content<'a>(node: &'a Node, edits: &mut Vec<Edit<'a>>) {
    let id = node.id;
    if let Some(name) = &node.name {
        let name = name.clone();
        edits.push(Edit::Ready(Operation::SetName { node: id, name }));
    }
    let mut attributes: Vec<_> = node.attributes.iter().collect();
    attributes.sort_by_key(|a| a.key);
    for entry in attributes {
        let attribute = entry.key;
        match &entry.value {
            // Otherwise a picture that was painted in many small steps would become one operation, which can be too
            // large for a connection
            AttributeValue::Array(array)
                if array.byte_length() / array.element().size() > BLOCK =>
            {
                edits.push(Edit::Ready(Operation::SetArray {
                    node: id,
                    attribute,
                    element: array.element(),
                    size: array.size().to_vec(),
                    data: Data::zeros(),
                }));
                let parts = array.parts(BLOCK).into_iter();
                edits.extend(parts.map(|(start, size)| Edit::Update {
                    node: id,
                    attribute,
                    array,
                    start,
                    size,
                }));
            }
            AttributeValue::Array(array) => edits.push(Edit::Set {
                node: id,
                attribute,
                array,
            }),
            value => edits.push(Edit::Ready(Operation::SetAttribute {
                node: id,
                attribute,
                value: value.clone(),
            })),
        }
        if let Some(unit) = node.get_unit(attribute) {
            edits.push(Edit::Ready(Operation::SetUnit {
                node: id,
                attribute,
                unit: unit.to_string(),
            }));
        }
    }
    let mut tags = node.tags.clone();
    tags.sort();
    let tags = tags.into_iter();
    edits.extend(tags.map(|tag| Edit::Ready(Operation::SetTag { node: id, tag })));
}

/// Which comments go into the first state
#[derive(Default)]
struct Kept {
    /// With everything
    whole: BTreeSet<CommentId>,
    /// Only that there was one, for the answers to it
    shells: BTreeSet<CommentId>,
}

impl Kept {
    fn new(state: &NodeStore, later: &[Operation]) -> Kept {
        let is_shown = |c: &&Comment| !c.is_removed && state.exists(c.node);
        let shown = state.comments().filter(is_shown);
        let mut whole: BTreeSet<_> = shown.map(|c| c.id).collect();
        // The history that is kept can restore a comment, or the node that it is on
        let mut keep = |id: CommentId| {
            if state.comment(id).is_some() {
                whole.insert(id);
            }
        };
        for operation in later {
            match operation {
                Operation::SetCommentText { id, .. }
                | Operation::ResolveComment { id, .. }
                | Operation::RemoveComment { id, .. } => keep(*id),
                Operation::AddComment {
                    parent: Some(id), ..
                } => keep(*id),
                Operation::AddNode { id, .. } if !state.exists(*id) => {
                    state.comments_on(*id).for_each(|c| keep(c.id));
                }
                _ => {}
            }
        }
        // A parent has a lower id
        let mut shells = BTreeSet::new();
        for comment in state.comments().rev() {
            if let Some(parent) = comment.parent
                && (whole.contains(&comment.id) || shells.contains(&comment.id))
                && !whole.contains(&parent)
            {
                shells.insert(parent);
            }
        }
        Kept { whole, shells }
    }

    fn contains(&self, id: CommentId) -> bool {
        self.whole.contains(&id) || self.shells.contains(&id)
    }
}

fn add_comments(state: &NodeStore, later: &[Operation], operations: &mut Vec<Operation>) {
    let kept = Kept::new(state, later);
    let comments = state.comments().filter(|c| kept.contains(c.id));
    let comments: Vec<&Comment> = comments.collect();
    // A comment can only be added while its node exists
    let gone = comments.iter().filter(|c| !state.exists(c.node));
    let gone: BTreeSet<NodeId> = gone.map(|c| c.node).collect();
    let end = state.root().children.len();
    operations.extend(
        gone.iter()
            .zip(end..)
            .map(|(id, index)| add_node(*id, 0, index)),
    );
    for comment in comments {
        let id = comment.id;
        let is_whole = kept.whole.contains(&id);
        let is_edited = is_whole && comment.edited != 0;
        let (author, text) = match is_whole {
            true => (comment.author.clone(), comment.text.clone()),
            false => Default::default(),
        };
        operations.push(Operation::AddComment {
            id,
            node: comment.node,
            parent: comment.parent,
            time: if is_whole { comment.time } else { 0 },
            author,
            text: if is_edited {
                String::new()
            } else {
                text.clone()
            },
        });
        if is_edited {
            let time = comment.edited;
            operations.push(Operation::SetCommentText { id, time, text });
        }
        if comment.is_resolved {
            let is_resolved = true;
            operations.push(Operation::ResolveComment { id, is_resolved });
        }
        if comment.is_removed || !is_whole {
            let is_removed = true;
            operations.push(Operation::RemoveComment { id, is_removed });
        }
    }
    operations.extend(gone.iter().map(|id| Operation::RemoveNode { id: *id }));

    // The next one must not get an id that was used
    if let Some(last) = state.comments().next_back()
        && !kept.contains(last.id)
    {
        operations.push(Operation::AddComment {
            id: last.id,
            node: NodeId::ROOT_NODE,
            parent: None,
            time: 0,
            author: String::new(),
            text: String::new(),
        });
        let (id, is_removed) = (last.id, true);
        operations.push(Operation::RemoveComment { id, is_removed });
    }
}

fn add_node(id: NodeId, node_type: usize, index_in_parent: usize) -> Operation {
    Operation::AddNode {
        id,
        node_type,
        parent: NodeId::ROOT_NODE,
        index_in_parent,
    }
}

/// Operations that make a state from an empty document. `later` are those that follow.
fn make_state(state: &NodeStore, later: &[Operation]) -> Vec<Operation> {
    let mut edits = vec![];
    let mut define = |names: &NameDictionary, define: fn(usize, String) -> Operation| {
        let names = names.iter();
        edits.extend(names.map(|(id, name)| Edit::Ready(define(id, name.to_string()))));
    };
    define(&state.type_names, |id, name| Operation::DefineTypeName {
        id,
        name,
    });
    define(&state.attribute_names, |id, name| {
        Operation::DefineAttributeName { id, name }
    });
    define(&state.tag_names, |id, name| Operation::DefineTagName {
        id,
        name,
    });

    edits.extend(state.sources().map(|(id, source)| {
        let source = source.clone();
        Edit::Ready(Operation::SetSource { id, source })
    }));

    // A new node gets the id after the highest one that was ever used (SP5)
    let last = NodeId::new(state.next_node_id - 1);
    if !state.exists(last) {
        edits.push(Edit::Ready(add_node(last, 0, 0)));
        edits.push(Edit::Ready(Operation::RemoveNode { id: last }));
    }

    let root = state.root();
    if let Some(type_id) = root.type_id {
        let node = root.id;
        edits.push(Edit::Ready(Operation::SetType { node, type_id }));
    }
    add_content(root, &mut edits);
    // Not recursive, since the tree can be deeper than the stack
    let children = |node: &Node| {
        let children = node.children.clone().into_iter().enumerate();
        children.rev().collect::<Vec<_>>()
    };
    let mut next = children(root);
    while let Some((index_in_parent, id)) = next.pop() {
        let node = state.get(id).expect("children exist");
        edits.push(Edit::Ready(Operation::AddNode {
            id,
            node_type: node.type_id.unwrap_or(0),
            parent: node.parent.expect("only the root has no parent"),
            index_in_parent,
        }));
        add_content(node, &mut edits);
        next.extend(children(node));
    }
    let mut operations = pack(edits);
    add_comments(state, later, &mut operations);
    operations
}

/// Writes operations, with a checkpoint (SP12) whenever it is time for one
#[derive(Default)]
struct Writer {
    journal: Journal,
    hash: RunningHash,
}

impl Writer {
    fn add_checkpoint(&mut self) {
        let hash = self.hash.value();
        let checkpoint = Journal::from_operations(vec![Operation::Checkpoint { hash }]);
        let end = self.journal.len();
        self.journal.append(checkpoint.expect("it is complete"));
        self.hash.add(&self.journal, end..end + 1);
    }

    fn is_full(&self) -> bool {
        self.hash.piece_length() >= Journal::CHECKPOINT_DISTANCE
    }

    fn add(&mut self, operations: Vec<Operation>) {
        let end = self.journal.len();
        let new = Journal::from_operations(operations).expect("it is a transaction");
        self.journal.append(new);
        self.hash.add(&self.journal, end..self.journal.len());
        if self.is_full() {
            self.add_checkpoint();
        }
    }

    /// Add everything from a revision on as it is, except for the checkpoints, whose hashes are different now
    fn copy(&mut self, other: &Journal, revision: usize) {
        let mut start = revision;
        for transaction in other.transactions_from(revision) {
            if is_checkpoint(&other.operations()[transaction.start]) {
                self.journal.append(other.part(start..transaction.start));
                start = transaction.end;
                continue;
            }
            self.hash.add(other, transaction.clone());
            if self.is_full() {
                self.journal.append(other.part(start..transaction.end));
                start = transaction.end;
                self.add_checkpoint();
            }
        }
        self.journal.append(other.part(start..other.len()));
    }
}

/// Whether two documents are the same, except for comments that don't count
fn is_same(a: &NodeStore, b: &NodeStore) -> bool {
    a.type_names == b.type_names
        && a.attribute_names == b.attribute_names
        && a.tag_names == b.tag_names
        && a.sources == b.sources
        && a.next_node_id == b.next_node_id
        && a.comments.next_id == b.comments.next_id
        && compare(a, b).is_empty()
}

impl Document {
    /// Remove the history before a revision, see SP11 (`docs/spec-proposals/sp11-compaction.md`). Returns the new
    /// document, or `None` if there is nothing to remove. In the middle of a transaction, that stays.
    ///
    /// Everything that is in the document now is in the new one, with the same ids. But revisions and hashes are others,
    /// earlier versions and who made them are gone, and so is what was removed from the document. It can't be undone,
    /// so only do this if somebody wants it.
    ///
    /// Fails if the document has operations, or fields of them, that this version doesn't know: they could need
    /// something that is left out.
    pub fn compact(&self, revision: usize) -> Result<Option<Document>, Error> {
        if self.journal.has_unknown() {
            return Err(Error::CantCompact(
                "the document was edited with a newer version, so its history can't be removed here",
            ));
        }
        let mut revision = revision.min(self.revision());
        if !self.journal.is_boundary(revision) {
            revision = self.journal.previous_boundary(revision);
        }
        if revision <= self.journal.beginning() {
            return Ok(None);
        }

        let earlier = &self.journal.operations()[..revision];
        let time = earlier.iter().rev().filter_map(info).map(|info| info.time);
        let time = time.filter(|time| *time > 0).max().unwrap_or(0);
        let state = self.nodes_at(revision, None);
        let operations = make_state(&state, &self.journal.operations()[revision..]);

        // In parts, so that a large document can be sent in several messages
        let mut parts = vec![vec![]];
        let mut length = 0;
        let mut buffer = vec![];
        for operation in operations {
            buffer.clear();
            operation.encode_to(&mut buffer);
            if length > 0 && length + buffer.len() > Journal::CHECKPOINT_DISTANCE {
                parts.push(vec![]);
                length = 0;
            }
            length += buffer.len();
            parts.last_mut().expect("there is one").push(operation);
        }
        let mut writer = Writer {
            hash: RunningHash::new(),
            ..Default::default()
        };
        let count = parts.len();
        for (index, mut operations) in parts.into_iter().enumerate() {
            let message = match count {
                1 => MESSAGE.to_string(),
                _ => format!("{MESSAGE} ({} of {count})", index + 1),
            };
            let info = TransactionInfo {
                id: Some(Uuid::new_v4()),
                time,
                author: String::new(),
                message,
            };
            let count = operations.len();
            operations.insert(0, Operation::Transaction { count, info });
            writer.add(operations);
        }
        writer.copy(&self.journal, revision);

        // Somebody is about to replace the only copy, so make sure that it is right
        let mut document = Document::new(writer.journal)?;
        document.set_max_array_size(self.nodes.max_array_size);
        if !is_same(&self.nodes, &document.nodes) {
            return Err(Error::CantCompact(
                "the document would not be the same afterwards, which is a bug",
            ));
        }
        Ok(Some(document))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::array::ElementType;
    use crate::transaction::Transaction;

    const ROOT: NodeId = NodeId::ROOT_NODE;
    const YEAR: u64 = 365 * 24 * 3600 * 1000;

    fn at(time: u64) -> TransactionInfo {
        TransactionInfo {
            time,
            ..Default::default()
        }
    }

    fn save(document: &Document) -> Vec<u8> {
        let mut bytes = vec![];
        document.write(&mut bytes).unwrap();
        bytes
    }

    fn compact(document: &Document, revision: usize) -> Document {
        let new = document.compact(revision).unwrap().unwrap();
        Document::read(&mut save(&new).as_slice()).unwrap()
    }

    #[test]
    fn ages() {
        assert_eq!(parse_age("2y"), Some(2 * YEAR));
        assert_eq!(parse_age("8w"), parse_age("56d"));
        assert_eq!(parse_age("nothing"), Some(0));
        for text in ["", "y", "1", "0d", "-1d", "1h", "1é", "99999999999999999y"] {
            assert_eq!(parse_age(text), None, "{text}");
        }
    }

    #[test]
    fn age() {
        let mut document = Document::default();
        let mut add = |info| {
            let add = |tx: &mut Transaction| tx.add_node("", ROOT);
            document.transact_with(info, add).unwrap();
            document.revision()
        };
        add(at(0));
        add(at(YEAR));
        let second = add(at(2 * YEAR));
        // Nobody knows how old this one is, but it isn't older than the one before
        add(at(0));
        add(at(4 * YEAR));
        // Somebody's clock was wrong
        add(at(YEAR));
        add(at(0));
        let journal = &document.journal;
        assert_eq!(journal.oldest_time(), Some(YEAR));
        assert_eq!(journal.revision_at(YEAR), 0);
        assert_eq!(journal.revision_at(3 * YEAR), second);
        assert_eq!(journal.revision_at(4 * YEAR), second);
        assert_eq!(journal.revision_at(9 * YEAR), document.revision() - 1);

        let new = compact(&document, second);
        assert_eq!(new.journal.oldest_time(), Some(4 * YEAR));
        // There is nothing left to remove
        let beginning = new.journal.beginning();
        assert_eq!(new.journal.revision_at(3 * YEAR), beginning);
        assert!(new.compact(beginning).unwrap().is_none());
        assert!(document.compact(0).unwrap().is_none());
    }

    #[test]
    fn undo_keeps_the_beginning() {
        let mut document = Document::default();
        for _ in 0..4 {
            document
                .transact_with(at(1), |tx| tx.add_node("", ROOT))
                .unwrap();
        }
        let middle = document.journal.transactions().nth(1).unwrap().end;
        let mut new = compact(&document, middle);
        while new.can_undo() {
            new.undo();
        }
        assert_eq!(new.node_count(), 3);
        new.redo();
        new.redo();
        assert!(!new.can_redo());
        assert_eq!(new.node_count(), 5);
        // The id of a node that is gone is not used again
        new.transact(|tx| tx.remove_node(NodeId::new(4))).unwrap();
        let mut new = compact(&new, new.revision());
        let id = new.transact(|tx| tx.add_node("", ROOT)).unwrap();
        assert_eq!(id, NodeId::new(5));
        // Nothing is left of an empty document but that
        let mut empty = Document::default();
        empty.add_snapshot(at(1)).unwrap();
        let empty = compact(&empty, 1);
        assert_eq!((empty.revision(), empty.node_count()), (1, 1));
    }

    /// What was removed is really gone, unless the history that is kept needs it
    #[test]
    fn comments() {
        let mut document = Document::default();
        let node = document.transact(|tx| tx.add_node("", ROOT)).unwrap();
        let mut add = |node, parent, text: &str| {
            let add = |tx: &mut Transaction| tx.add_comment(node, parent, 1, "ann", text);
            document.transact(add).unwrap()
        };
        let secret = add(ROOT, None, "secret");
        let first = add(ROOT, None, "first");
        let answer = add(ROOT, Some(first), "answer");
        let restored = add(ROOT, None, "restored");
        let on_node = add(node, None, "on a node");
        let last = add(ROOT, None, "last");
        let edit = |tx: &mut Transaction| {
            for id in [secret, first, restored, last] {
                tx.remove_comment(id)?;
            }
            tx.set_comment_text(answer, 7, "edited")?;
            tx.resolve_comment(answer, true)?;
            tx.remove_node(node)
        };
        document.transact(edit).unwrap();
        let revision = document.revision();
        let all = compact(&document, revision);
        let has = |document: &Document, text: &str| {
            let bytes = save(document);
            bytes.windows(text.len()).any(|w| w == text.as_bytes())
        };
        for text in ["secret", "first", "answer", "restored", "on a node", "last"] {
            assert!(has(&document, text) && !has(&all, text), "{text}");
        }
        let ids: Vec<_> = all.nodes.comments().map(|c| c.id).collect();
        assert_eq!(ids, [first, answer, last]);
        assert_eq!(
            all.nodes.comment(answer),
            document.nodes.comment(answer),
            "with the time of the edit"
        );
        let discussions = all.nodes.discussions(ROOT);
        assert_eq!(discussions.len(), 2);

        // Undo restores a comment, and the node of another one
        let is_removed = false;
        let restore = Operation::RemoveComment {
            id: restored,
            is_removed,
        };
        document.apply(restore).unwrap();
        document.apply(add_node(node, 0, 0)).unwrap();
        let new = compact(&document, revision);
        assert!(!has(&new, "secret"));
        for id in [restored, on_node] {
            assert_eq!(new.nodes.comment(id), document.nodes.comment(id));
        }
        assert_eq!(new.nodes.comment_count(node), 1);
    }

    #[test]
    fn large_arrays_are_in_parts() {
        let mut document = Document::default();
        let mut expected = vec![];
        for (name, size) in [
            ("a", &[3, 700, 3, 201][..]),
            ("b", &[2_000_003]),
            ("c", &[1]),
        ] {
            let count: usize = size.iter().product();
            let elements: Vec<u32> = (0..count as u32).map(|n| n.wrapping_mul(n)).collect();
            let elements: Vec<u8> = elements.iter().flat_map(|n| n.to_be_bytes()).collect();
            let array = Array::from_bytes(ElementType::I24, size, &elements[..count * 3]);
            let array = array.unwrap();
            expected.push(array.clone());
            document
                .transact(|tx| tx.set_attribute(ROOT, name, array))
                .unwrap();
        }
        // Much larger than the memory, but nearly everything is zero
        document
            .transact(|tx| {
                let zeros = Array::zeros(ElementType::U8, &[1 << 20, 1 << 40])?;
                tx.set_attribute(ROOT, "d", zeros)?;
                let one = Array::new(&[1, 2], &[1u8, 2])?;
                tx.update_array(ROOT, "d", &[1 << 19, 5 << 18], &one)
            })
            .unwrap();
        let new = compact(&document, document.revision());
        let operations = new.journal.operations().iter();
        let largest = operations.map(|o| o.encode().len()).max().unwrap();
        assert!(largest < BLOCK * 3 + 100, "{largest}");
        for (attribute, array) in expected.iter().enumerate() {
            match new.nodes.root().get_attribute(attribute) {
                Some(AttributeValue::Array(a)) => assert!(a == array),
                other => panic!("{other:?}"),
            }
        }
        // There are checkpoints, so that the hash of what follows is fast
        assert!(new.journal.last_checkpoint(new.revision()).is_some());
    }

    #[test]
    fn not_with_what_is_unknown() {
        let mut document = Document::default();
        document.transact(|tx| tx.add_node("", ROOT)).unwrap();
        let mut new = vec![];
        document
            .journal
            .write_operations(0..document.revision(), &mut new)
            .unwrap();
        // One more byte at the end of the last operation
        let start = new.len() - Operation::encode(&document.journal.operations()[0]).len();
        assert_eq!(start, 0);
        let mut longer = new.clone();
        longer[1] += 1;
        longer.push(7);
        let informational = Operation::UnknownOperation {
            operation: 190,
            data: vec![],
        };
        new.extend(informational.encode());
        for operations in [longer, new] {
            let journal = Journal::parse_operations(&operations).unwrap();
            let document = Document::new(journal).unwrap();
            assert!(document.is_complete());
            let result = document.compact(1);
            assert!(matches!(result, Err(Error::CantCompact(_))));
        }
    }
}
