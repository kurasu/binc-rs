//! Comments on nodes (SP14). They are next to the nodes and not inside them, so that nothing about a node changes, and
//! removing a node doesn't touch what people wrote about it.

use crate::alias::IdKind;
use crate::error::InvalidOperation;
use crate::node_id::NodeId;
use crate::node_store::{FIRST_ALIAS, NodeStore};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Formatter};

/// The id of a comment, from 1. "No comment" is `Option<CommentId>`.
#[derive(PartialEq, Clone, Copy, Debug, Eq, Hash, PartialOrd, Ord)]
pub struct CommentId {
    pub(crate) id: usize,
}

impl CommentId {
    pub const fn new(id: usize) -> CommentId {
        CommentId { id }
    }

    pub fn index(&self) -> usize {
        self.id
    }
}

impl Display for CommentId {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: CommentId,
    /// It may be gone. Then the comment doesn't count, until undo adds the node again.
    pub node: NodeId,
    /// The comment that this one answers. It is on the same node.
    pub parent: Option<CommentId>,
    /// Milliseconds since 1970-01-01 UTC, or 0 if unknown
    pub time: u64,
    pub author: String,
    pub text: String,
    /// When the text was last changed, or 0
    pub edited: u64,
    /// Whether it is settled, together with the answers below it
    pub is_resolved: bool,
    /// Whether somebody has removed it. Then it doesn't count, but it can be restored, and may have answers.
    pub is_removed: bool,
}

/// All comments that were ever added, also those that don't count
#[derive(Debug, Clone)]
pub(crate) struct Comments {
    by_id: BTreeMap<CommentId, Comment>,
    by_node: BTreeSet<(NodeId, CommentId)>,
    pub next_id: usize,
}

impl Default for Comments {
    fn default() -> Self {
        Comments {
            by_id: BTreeMap::new(),
            by_node: BTreeSet::new(),
            next_id: 1,
        }
    }
}

impl Comments {
    /// Put a comment back as it was, or remove one that didn't exist
    pub fn restore(&mut self, id: CommentId, comment: Option<Comment>) {
        if let Some(old) = self.by_id.remove(&id) {
            self.by_node.remove(&(old.node, id));
        }
        if let Some(comment) = comment {
            self.by_node.insert((comment.node, id));
            self.by_id.insert(id, comment);
        }
    }
}

impl NodeStore {
    /// All comments that were ever added, by id. That includes those that are removed, or whose node is.
    pub fn comments(&self) -> impl DoubleEndedIterator<Item = &Comment> {
        self.comments.by_id.values()
    }

    pub fn comment(&self, id: CommentId) -> Option<&Comment> {
        self.comments.by_id.get(&self.resolve_comment(id))
    }

    /// The comments on a node, by id, which is the order in which they were added. That includes those that are
    /// removed. See `discussions` for showing them.
    pub fn comments_on(&self, node: NodeId) -> impl DoubleEndedIterator<Item = &Comment> {
        let node = self.resolve(node);
        let range = (node, CommentId::new(0))..=(node, CommentId::new(usize::MAX));
        let ids = self.comments.by_node.range(range);
        ids.filter_map(|(_, id)| self.comments.by_id.get(id))
    }

    /// The number of comments on a node that are not removed
    pub fn comment_count(&self, node: NodeId) -> usize {
        self.comments_on(node).filter(|c| !c.is_removed).count()
    }

    /// The comments on a node in the order in which they are read: each one is followed by its answers. The number is
    /// how deep it is, from 0. Removed ones are left out, unless there are answers below that are not.
    pub fn discussions(&self, node: NodeId) -> Vec<(usize, &Comment)> {
        // An answer has a higher id than its parent
        let mut shown = BTreeSet::new();
        let mut answers: BTreeMap<_, Vec<&Comment>> = BTreeMap::new();
        for comment in self.comments_on(node).rev() {
            if !comment.is_removed || shown.contains(&comment.id) {
                shown.extend(comment.parent);
                answers.entry(comment.parent).or_default().push(comment);
            }
        }
        // Not recursive, since it can be deeper than the stack. The lists begin with the newest.
        let mut result = vec![];
        let first = answers.remove(&None).unwrap_or_default();
        let mut next: Vec<_> = first.into_iter().map(|c| (0, c)).collect();
        while let Some((depth, comment)) = next.pop() {
            result.push((depth, comment));
            let answers = answers.remove(&Some(comment.id)).unwrap_or_default();
            next.extend(answers.into_iter().map(|c| (depth + 1, c)));
        }
        result
    }

    /// The id that an alias stands for, or the id itself. Use this before comparing ids.
    pub fn resolve_comment(&self, id: CommentId) -> CommentId {
        CommentId::new(self.resolve_id(IdKind::Comment, id.index()))
    }

    pub(crate) fn comment_mut(&mut self, id: CommentId) -> Result<&mut Comment, InvalidOperation> {
        let comment = self.comments.by_id.get_mut(&id);
        comment.ok_or(InvalidOperation::CommentNotFound(id))
    }

    pub(crate) fn add_comment(&mut self, comment: Comment) -> Result<(), InvalidOperation> {
        let id = comment.id;
        self.check_id(id.index())?;
        if id.index() == 0 {
            return Err(InvalidOperation::CommentZero);
        }
        if self.comments.by_id.contains_key(&id) {
            return Err(InvalidOperation::CommentExists(id));
        }
        if !self.exists(comment.node) {
            return Err(InvalidOperation::NodeNotFound(comment.node));
        }
        if let Some(parent) = comment.parent {
            let is_valid = |p: &Comment| p.id < id && p.node == comment.node;
            if !self.comments.by_id.get(&parent).is_some_and(is_valid) {
                return Err(InvalidOperation::CommentParent(parent));
            }
        }
        self.comments.restore(id, Some(comment));
        if id.index() >= FIRST_ALIAS {
            self.mark_used(IdKind::Comment, id.index());
        } else {
            self.comments.next_id = self.comments.next_id.max(id.index() + 1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    const ROOT: NodeId = NodeId::ROOT_NODE;

    #[test]
    fn discussions() {
        let mut document = Document::default();
        let texts = |document: &Document| -> Vec<String> {
            let comments = document.nodes.discussions(ROOT).into_iter();
            comments.map(|(d, c)| format!("{d}{}", c.text)).collect()
        };
        let ids = document.transact(|tx| {
            let a = tx.add_comment(ROOT, None, 1, "ann", "a")?;
            let b = tx.add_comment(ROOT, None, 2, "ann", "b")?;
            let c = tx.add_comment(ROOT, Some(a), 3, "bob", "c")?;
            let d = tx.add_comment(ROOT, Some(c), 4, "ann", "d")?;
            let e = tx.add_comment(ROOT, Some(a), 5, "ann", "e")?;
            Ok([a, b, c, d, e])
        });
        let [a, _, c, d, e] = ids.unwrap();
        assert_eq!(texts(&document), ["0a", "1c", "2d", "1e", "0b"]);

        // Removed ones stay while there are answers
        document.transact(|tx| tx.remove_comment(c)).unwrap();
        document.transact(|tx| tx.remove_comment(e)).unwrap();
        assert_eq!(texts(&document), ["0a", "1c", "2d", "0b"]);
        assert_eq!(document.nodes.comment_count(ROOT), 3);
        document.transact(|tx| tx.remove_comment(a)).unwrap();
        document.transact(|tx| tx.remove_comment(d)).unwrap();
        assert_eq!(texts(&document), ["0b"]);
    }

    /// 100,000 answers to each other
    #[test]
    fn deep_discussions_do_not_overflow_the_stack() {
        let mut document = Document::default();
        let add = document.transact(|tx| {
            (0..100_000).try_fold(None, |parent, _| {
                tx.add_comment(ROOT, parent, 0, "", "").map(Some)
            })
        });
        add.unwrap();
        assert_eq!(document.nodes.discussions(ROOT).len(), 100_000);
    }
}
