use crate::View;
use crate::view::Source;
use binc::compact::MESSAGE;
use binc::diff::{Difference, compare};
use binc::document::Document;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::operation::{Operation, TransactionInfo};
use binc::replica::Draft;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// A transaction or a snapshot in the history of a document
#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Its operations, including the one that starts the transaction, as revisions. `None` if the server has not
    /// confirmed it yet.
    pub range: Option<Range<usize>>,
    /// Who made it, when, and why, as far as that was stored
    pub info: TransactionInfo,
    /// Whether this is a snapshot: somebody has marked the document as it was then, with the message as its name, if
    /// there is one. It has no edits.
    pub is_snapshot: bool,
    /// Whether the history starts here, because what was before it has been removed. The edits only make the document
    /// as it was then.
    pub is_beginning: bool,
    /// The number of edits. Definitions of names only count if there is nothing else.
    pub count: usize,
    /// The first edit
    pub first: Option<Operation>,
}

impl LogEntry {
    pub(crate) fn new(range: Option<Range<usize>>, operations: &[Operation]) -> LogEntry {
        let (info, edits, is_snapshot) = match operations {
            [Operation::Transaction { info, .. }, edits @ ..] => (info.clone(), edits, false),
            [Operation::Snapshot { info }, edits @ ..] => (info.clone(), edits, true),
            edits => (TransactionInfo::default(), edits, false),
        };
        let is_definition = |operation: &&Operation| {
            matches!(
                operation,
                Operation::DefineTypeName { .. }
                    | Operation::DefineAttributeName { .. }
                    | Operation::DefineTagName { .. }
            )
        };
        let definitions = edits.iter().filter(is_definition).count();
        let mut edits_only = edits.iter().filter(|o| !is_definition(o));
        LogEntry {
            range,
            info,
            is_snapshot,
            is_beginning: false,
            count: match edits.len() - definitions {
                0 => definitions,
                count => count,
            },
            first: edits_only.next().or(edits.first()).cloned(),
        }
    }
}

impl LogEntry {
    pub(crate) fn of_draft(draft: &Draft) -> LogEntry {
        LogEntry {
            info: draft.info.clone(),
            is_snapshot: draft.is_snapshot,
            ..LogEntry::new(None, &draft.operations)
        }
    }
}

/// The transactions of a journal up to a revision, at most `limit`. The last one is the newest.
pub(crate) fn log(document: &Document, revision: usize, limit: usize) -> Vec<LogEntry> {
    let journal = &document.journal;
    let transactions = journal.transactions().rev();
    let beginning = journal.beginning();
    let done = transactions
        .skip_while(|range| range.end > revision)
        .take_while(|range| range.end > beginning);
    let entry =
        |range: Range<usize>| LogEntry::new(Some(range.clone()), &journal.operations()[range]);
    // A checkpoint is not a change
    let is_checkpoint = |range: &Range<usize>| {
        matches!(
            journal.operations()[range.start],
            Operation::Checkpoint { .. }
        )
    };
    let done = done.filter(|range| !is_checkpoint(range));
    let mut entries: Vec<_> = done.take(limit).map(entry).collect();
    if (1..=revision).contains(&beginning) && entries.len() < limit {
        // What was there before may take several transactions, but nobody made those
        let mut first = LogEntry::new(Some(0..beginning), &journal.operations()[..beginning]);
        first.info.message = MESSAGE.to_string();
        first.is_beginning = true;
        entries.push(first);
    }
    entries.reverse();
    entries
}

/// All snapshots of a journal
pub(crate) fn snapshots(document: &Document) -> Vec<LogEntry> {
    let journal = &document.journal;
    let ranges = journal.snapshots().iter().map(|index| *index..index + 1);
    let entry = |r: Range<usize>| LogEntry::new(Some(r.clone()), &journal.operations()[r]);
    ranges.map(entry).collect()
}

/// All earlier states of a document, as it was when this was made. See `DocHandle::timeline`.
pub struct Timeline {
    document: Arc<Document>,
    revision: usize,
    /// Some states that are known, so that not everything has to be replayed for each one
    known: BTreeMap<usize, Arc<NodeStore>>,
}

/// Each known state is a copy of the document, so there can't be many
const MAX_KNOWN: usize = 16;
/// Replaying fewer operations than this is fast enough
const MIN_DISTANCE: usize = 5000;

impl Timeline {
    pub(crate) fn new(document: Arc<Document>) -> Timeline {
        Timeline {
            revision: document.revision(),
            document,
            known: BTreeMap::new(),
        }
    }

    /// The last revision, which is the number of operations
    pub fn revision(&self) -> usize {
        self.revision
    }

    pub fn log(&self) -> Vec<LogEntry> {
        log(&self.document, self.revision, usize::MAX)
    }

    /// All snapshots. The last one is the newest.
    pub fn snapshots(&self) -> Vec<LogEntry> {
        snapshots(&self.document)
    }

    /// The edits of a transaction, see `LogEntry::range`
    pub fn operations(&self, range: Range<usize>) -> &[Operation] {
        &self.document.journal.operations()[range]
    }

    /// The document as it was. A revision in the middle of a transaction means the one before it.
    pub fn view_at(&mut self, revision: usize) -> View {
        View(Source::Nodes(self.nodes_at(revision)))
    }

    /// The document as it was after a transaction, or at a snapshot. `None` if the server has not confirmed it yet.
    /// The entry has to be from this timeline, or from the document since the last undo.
    pub fn view_of(&mut self, entry: &LogEntry) -> Option<View> {
        Some(self.view_at(entry.range.as_ref()?.end))
    }

    fn nodes_at(&mut self, revision: usize) -> Arc<NodeStore> {
        let journal = &self.document.journal;
        let mut revision = revision.min(self.revision);
        if !journal.is_boundary(revision) {
            revision = journal.previous_boundary(revision);
        }
        let distance = (self.revision / MAX_KNOWN).max(MIN_DISTANCE);
        loop {
            let last = self.known.range(..=revision).next_back();
            let (start, nodes) = last.map_or((0, None), |(r, n)| (*r, Some(n)));
            let next = (start / distance + 1) * distance;
            let target = next.min(revision);
            if let Some(nodes) = nodes
                && start == revision
            {
                return nodes.clone();
            }
            let known = nodes.map(|nodes| (start, &**nodes));
            let nodes = Arc::new(self.document.nodes_at(target, known));
            if target == revision && !target.is_multiple_of(distance) {
                return nodes;
            }
            self.known.insert(target, nodes);
        }
    }

    /// What is different between two revisions
    pub fn compare(&mut self, old: usize, new: usize) -> Vec<(NodeId, Difference)> {
        let (old, new) = (self.nodes_at(old), self.nodes_at(new));
        compare(&old, &new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc::error::Error;

    #[test]
    fn every_revision() {
        let mut document = Document::default();
        for i in 0..20_000 {
            let edit = |tx: &mut binc::transaction::Transaction| -> Result<(), Error> {
                let node = tx.insert_node("", NodeId::ROOT_NODE, 0)?;
                match i % 3 {
                    0 => tx.remove_node(node),
                    _ => tx.set_name(node, &i.to_string()),
                }
            };
            document.transact(edit).unwrap();
        }
        let last = document.revision();
        document.undo();
        let expected = document.clone();
        let mut timeline = Timeline::new(Arc::new(document));
        assert_eq!(timeline.revision(), last - 3);
        assert_eq!(timeline.log().len(), 19_999);
        // Forwards, backwards, and in the middle of a transaction
        for revision in [0, 3, 17_001, 59_990, 45_000, 100, 101, 14_999, last, 59_997] {
            let valid = revision.min(last - 3) / 3 * 3;
            let view = timeline.view_at(revision);
            let nodes = expected.nodes_at(valid, None);
            assert_eq!(view.nodes().len(), nodes.len(), "{revision}");
            assert_eq!(view.root().children, nodes.root().children, "{revision}");
        }
        assert!(timeline.known.len() <= MAX_KNOWN);
        let differences = timeline.compare(0, 6);
        assert!(matches!(differences[..], [(_, Difference::Added)]));
    }
}
