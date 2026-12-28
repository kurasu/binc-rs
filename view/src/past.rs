//! Earlier states of a document, and what changed in them

use binc::diff::{Difference, compare};
use binc::node_id::NodeId;
use binc_repo::{LogEntry, Timeline, View};

/// An earlier state of the document, which is shown instead of the current one
pub struct Past {
    timeline: Timeline,
    pub log: Vec<LogEntry>,
    pub snapshots: Vec<LogEntry>,
    pub revision: usize,
    /// Show what has changed since then, instead of what the last transaction before it changed.
    /// For a snapshot, that is everything since the snapshot before it.
    pub compare_with_now: bool,
    pub differences: Vec<(NodeId, Difference)>,
    /// The state that `differences` belong to, besides the one that is shown
    pub other: View,
}

impl Past {
    pub fn new(timeline: Timeline) -> Past {
        Past {
            log: timeline.log(),
            snapshots: timeline.snapshots(),
            timeline,
            revision: 0,
            compare_with_now: false,
            differences: vec![],
            other: View::default(),
        }
    }

    /// The document as it was at a revision
    pub fn show(&mut self, revision: usize, compare_with_now: bool) -> View {
        let mut ranges = self.log.iter().filter_map(|e| e.range.as_ref());
        let mut start = ranges.rfind(|r| r.end <= revision).map_or(0, |r| r.start);
        self.revision = revision;
        if self.is_snapshot() {
            let ends = self.snapshots.iter().filter_map(|e| e.range.as_ref());
            let mut ends = ends.map(|range| range.end);
            start = ends.rfind(|end| *end < revision).unwrap_or(0);
        }
        self.compare_with_now = compare_with_now;
        let (old, new) = match compare_with_now {
            true => (revision, self.timeline.revision()),
            false => (start, revision),
        };
        // Each one may have to be replayed, so only once
        let old = self.timeline.view_at(old);
        let new = self.timeline.view_at(new);
        self.differences = compare(old.nodes(), new.nodes());
        let (shown, other) = match compare_with_now {
            true => (old, new),
            false => (new, old),
        };
        self.other = other;
        shown
    }

    /// Whether the state that is shown is that of a snapshot
    pub fn is_snapshot(&self) -> bool {
        let mut ranges = self.snapshots.iter().filter_map(|e| e.range.as_ref());
        ranges.any(|range| range.end == self.revision)
    }

    pub fn last_revision(&self) -> usize {
        self.timeline.revision()
    }
}
