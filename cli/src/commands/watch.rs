//! Printing changes as they happen

use super::Context;
use crate::address::{Address, is_url};
use crate::json;
use crate::output::{Failure, Result};
use binc_repo::{Event, Location, LogEntry, ServerStatus};

/// Where the entries begin that weren't there before. The last one that is known may have another revision now,
/// because the server has removed old history.
fn first_new(log: &[LogEntry], last: Option<&LogEntry>) -> Option<usize> {
    let Some(last) = last else {
        return Some(0);
    };
    let is_same = |e: &&LogEntry| {
        e.info == last.info && e.count == last.count && e.is_snapshot == last.is_snapshot
    };
    let is_there = |e: &LogEntry| is_same(&e) && e.range == last.range;
    let index = log.iter().rposition(is_there);
    // Without a time and an author, others could look the same
    let has_info = last.info.time != 0;
    let moved = || log.iter().rposition(|e| has_info && is_same(&e));
    index.or_else(moved).map(|i| i + 1)
}

impl Context {
    /// Print transactions until there were `count` of them, or for ever
    pub fn watch(&self, document: &str, count: Option<usize>) -> Result<()> {
        let document = Address::parse_document(document)?;
        if !is_url(&document) {
            let text = "only documents on servers can be watched";
            return Err(Failure::usage(text));
        }
        let doc = self.open(&document)?;
        let events = doc.subscribe();
        let mut last = doc.timeline().log().pop();
        let mut was_live = true;
        let mut printed = 0;
        self.out.note(&format!("Watching {document}"));
        while count.is_none_or(|count| printed < count) {
            // What happened until now. After the first one, this finds everything.
            let Ok(event) = events.recv() else {
                return Ok(());
            };
            let has_changed = [event].into_iter().chain(events.try_iter());
            let has_changed = has_changed.filter(|e| *e == Event::Changed).count() > 0;
            if let Location::Server { status, .. } = doc.location() {
                match &status {
                    ServerStatus::Live if !was_live => self.out.note("Connected again"),
                    ServerStatus::Offline(reason) if was_live => {
                        self.out
                            .note(&format!("No connection: {reason}. Trying again"));
                    }
                    ServerStatus::Failed(_) | ServerStatus::LoginNeeded(_) => {
                        doc.wait(super::PATIENCE)
                            .map_err(|e| Failure::from(e).at(&document))?;
                    }
                    _ => {}
                }
                match status {
                    ServerStatus::Live => was_live = true,
                    ServerStatus::Offline(_) => was_live = false,
                    _ => {}
                }
            }
            if !has_changed {
                continue;
            }
            let timeline = doc.timeline();
            let log = timeline.log();
            let Some(start) = first_new(&log, last.as_ref()) else {
                self.out
                    .note("The server has removed the history that was known here");
                last = log.last().cloned();
                continue;
            };
            let view = doc.view();
            let left = count.map_or(usize::MAX, |count| count - printed);
            for entry in log[start..].iter().take(left) {
                let edits = match &entry.range {
                    Some(range) if !entry.is_beginning => {
                        json::edits(&view, timeline.operations(range.clone()))
                    }
                    _ => vec![],
                };
                self.print_entry(&view, entry, Some(edits))?;
                printed += 1;
            }
            self.out.flush()?;
            last = log.last().cloned().or(last);
        }
        Ok(())
    }
}
