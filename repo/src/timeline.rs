use crate::View;
use crate::view::Source;
use binc::diff::{Difference, compare};
use binc::document::Document;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::operation::{Operation, TransactionInfo};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// A transaction in the history of a document
#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Its operations, including the one that starts the transaction, as revisions. `None` if the server has not
    /// confirmed it yet.
    pub range: Option<Range<usize>>,
    /// Who made it, when, and why, as far as that was stored
    pub info: TransactionInfo,
    /// The number of edits. None at all means that it only labels the document.
    pub count: usize,
    /// The first edit
    pub first: Option<Operation>,
}

impl LogEntry {
    pub(crate) fn new(range: Option<Range<usize>>, operations: &[Operation]) -> LogEntry {
        let (info, edits) = match operations {
            [Operation::Transaction { info, .. }, edits @ ..] => (info.clone(), edits),
            edits => (TransactionInfo::default(), edits),
        };
        LogEntry {
            range,
            info,
            count: edits.len(),
            first: edits.first().cloned(),
        }
    }
}

/// The transactions of a journal up to a revision, at most `limit`. The last one is the newest.
pub(crate) fn log(document: &Document, revision: usize, limit: usize) -> Vec<LogEntry> {
    let journal = &document.journal;
    let transactions = journal.transactions().rev();
    let done = transactions.skip_while(|range| range.end > revision);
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
    entries.reverse();
    entries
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

    /// The edits of a transaction, see `LogEntry::range`
    pub fn operations(&self, range: Range<usize>) -> &[Operation] {
        &self.document.journal.operations()[range]
    }

    /// The document as it was. A revision in the middle of a transaction means the one before it.
    pub fn view_at(&mut self, revision: usize) -> View {
        View(Source::Nodes(self.nodes_at(revision)))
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
