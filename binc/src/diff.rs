//! What is different between two states of a document

use crate::attributes::AttributeValue;
use crate::comments::{Comment, CommentId};
use crate::node_id::NodeId;
use crate::node_store::{Node, NodeStore};
use crate::reverse::is_same_value;
use std::collections::{BTreeSet, HashMap};

/// A difference of one node. Names of attributes, types and tags are those after the change.
#[derive(Debug, Clone)]
pub enum Difference {
    Added,
    /// Everything below it is removed as well, and not mentioned if it was there before
    Removed,
    /// To another parent, or to another place among the siblings that are in both states
    Moved,
    Name {
        old: Option<String>,
        new: Option<String>,
    },
    Type {
        old: Option<usize>,
        new: Option<usize>,
    },
    Attribute {
        id: usize,
        old: Option<AttributeValue>,
        new: Option<AttributeValue>,
    },
    /// What an attribute is measured in (SP21). Not mentioned if the attribute itself is new or gone.
    Unit {
        id: usize,
        old: Option<String>,
        new: Option<String>,
    },
    Tag {
        id: usize,
        is_set: bool,
    },
    /// A comment on the node, or `None` where it doesn't exist or is removed
    Comment {
        old: Option<Comment>,
        new: Option<Comment>,
    },
}

/// The nodes that are different, by id. What a new node has is not mentioned, only that it is new.
pub fn compare(old: &NodeStore, new: &NodeStore) -> Vec<(NodeId, Difference)> {
    let mut result = vec![];
    for node in old.nodes() {
        let was_below_removed = || node.parent.is_some_and(|p| new.get(p).is_none());
        if new.get(node.id).is_none() && !was_below_removed() {
            result.push((node.id, Difference::Removed));
        }
    }
    let mut moved = BTreeSet::new();
    for node in new.nodes() {
        let Some(before) = old.get(node.id) else {
            result.push((node.id, Difference::Added));
            continue;
        };
        if before.parent != node.parent {
            moved.insert(node.id);
        }
        if before.children != node.children {
            moved.extend(moved_children(before, node));
        }
        compare_content(before, node, &mut result);
    }
    let find = |nodes: &NodeStore, id: CommentId| {
        let comment = nodes.comment(id).filter(|c| !c.is_removed);
        comment.cloned()
    };
    // None is ever taken out, so the new state has all of them, unless it is the older one
    let comments = old.comments().chain(new.comments());
    for (id, node) in comments.map(|c| (c.id, c.node)).collect::<BTreeSet<_>>() {
        if old.exists(node) && new.exists(node) {
            let (old, new) = (find(old, id), find(new, id));
            if old != new {
                result.push((node, Difference::Comment { old, new }));
            }
        }
    }
    result.extend(moved.into_iter().map(|id| (id, Difference::Moved)));
    // Stable, so that the differences of one node stay in order
    result.sort_by_key(|(id, _)| *id);
    result
}

/// The fewest children that have to move to get from one order to the other. Those that are only in one of the
/// states don't count.
fn moved_children(old: &Node, new: &Node) -> Vec<NodeId> {
    let positions: HashMap<_, _> = old.children.iter().zip(0..).collect();
    let common: Vec<(NodeId, usize)> = new
        .children
        .iter()
        .filter_map(|id| Some((*id, *positions.get(id)?)))
        .collect();

    // All but the longest increasing subsequence have moved. `ends` has the index of the last element of the
    // best one of each length, and `previous` the one before each element.
    let mut ends: Vec<usize> = vec![];
    let mut previous = vec![None; common.len()];
    for (i, (_, position)) in common.iter().enumerate() {
        let length = ends.partition_point(|end| common[*end].1 < *position);
        previous[i] = length.checked_sub(1).map(|l| ends[l]);
        match ends.get_mut(length) {
            Some(end) => *end = i,
            None => ends.push(i),
        }
    }
    let mut stays = vec![false; common.len()];
    let mut next = ends.last().copied();
    while let Some(i) = next {
        stays[i] = true;
        next = previous[i];
    }
    let moved = common.iter().zip(stays).filter(|(_, stays)| !stays);
    moved.map(|((id, _), _)| *id).collect()
}

fn compare_content(old: &Node, new: &Node, result: &mut Vec<(NodeId, Difference)>) {
    let mut add = |difference| result.push((new.id, difference));
    if old.name != new.name {
        add(Difference::Name {
            old: old.name.clone(),
            new: new.name.clone(),
        });
    }
    if old.type_id != new.type_id {
        add(Difference::Type {
            old: old.type_id,
            new: new.type_id,
        });
    }
    let ids = old.attributes.iter().chain(new.attributes.iter());
    for id in ids.map(|a| a.key).collect::<BTreeSet<_>>() {
        let values = (old.get_attribute(id), new.get_attribute(id));
        if !is_same_value(values.0, values.1) {
            add(Difference::Attribute {
                id,
                old: values.0.cloned(),
                new: values.1.cloned(),
            });
        }
        let units = (old.get_unit(id), new.get_unit(id));
        if values.0.is_some() && values.1.is_some() && units.0 != units.1 {
            add(Difference::Unit {
                id,
                old: units.0.map(str::to_string),
                new: units.1.map(str::to_string),
            });
        }
    }
    let tags = |node: &Node| node.tags.iter().copied().collect::<BTreeSet<_>>();
    let (old_tags, new_tags) = (tags(old), tags(new));
    for id in old_tags.symmetric_difference(&new_tags).copied() {
        let is_set = new_tags.contains(&id);
        add(Difference::Tag { id, is_set });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::error::Error;
    use crate::transaction::Transaction;

    const ROOT: NodeId = NodeId::ROOT_NODE;

    fn n(id: usize) -> NodeId {
        NodeId::new(id)
    }

    /// The differences after an edit of a document with 1 to 4 in the root, and 5 in 1
    fn after(edit: impl FnOnce(&mut Transaction) -> Result<(), Error>) -> Vec<String> {
        let mut document = Document::default();
        document
            .transact(|tx| {
                (0..4).try_for_each(|_| tx.add_node("", ROOT).map(|_| ()))?;
                tx.add_node("", n(1))?;
                tx.set_attribute(n(1), "nan", f32::NAN)?;
                tx.set_tag(n(1), "tag")
            })
            .unwrap();
        let old = document.nodes.clone();
        assert!(compare(&old, &old).is_empty());
        document.transact(edit).unwrap();
        let differences = compare(&old, &document.nodes);
        let text = |(id, d): &(NodeId, Difference)| format!("{id} {d:?}");
        differences.iter().map(text).collect()
    }

    #[test]
    fn structure() {
        let first_to_last = after(|tx| tx.move_node(n(1), ROOT, 3));
        assert_eq!(first_to_last, ["1 Moved"]);
        let last_to_first = after(|tx| tx.move_node(n(4), ROOT, 0));
        assert_eq!(last_to_first, ["4 Moved"]);
        let swapped = after(|tx| {
            tx.move_node(n(1), ROOT, 1)?;
            tx.move_node(n(4), ROOT, 2)
        });
        assert_eq!(swapped.len(), 2);
        assert_eq!(after(|tx| tx.move_node(n(5), n(2), 0)), ["5 Moved"]);
        assert_eq!(after(|tx| tx.remove_node(n(1))), ["1 Removed"]);
        // Others don't move because of that
        let added = after(|tx| {
            let new = tx.insert_node("", ROOT, 0)?;
            tx.set_name(new, "new")?;
            tx.move_node(n(5), new, 0)?;
            tx.remove_node(n(1))
        });
        assert_eq!(added, ["1 Removed", "5 Moved", "6 Added"]);
    }

    #[test]
    fn comments() {
        let add = |tx: &mut Transaction| tx.add_comment(n(1), None, 0, "ann", "a");
        let changed = |edit: &dyn Fn(&mut Transaction) -> Result<(), Error>| {
            after(|tx| add(tx).and_then(|_| edit(tx))).len()
        };
        assert_eq!(changed(&|_| Ok(())), 1);
        assert_eq!(changed(&|tx| tx.remove_comment(CommentId::new(1))), 0);
        // What a new node has is not mentioned, nor what a removed one had
        assert_eq!(changed(&|tx| tx.remove_node(n(1))), 1);
    }

    #[test]
    fn content() {
        let changed = after(|tx| {
            tx.set_name(n(1), "a")?;
            tx.set_type(n(1), "t")?;
            tx.set_string(n(1), "s", "x")?;
            tx.remove_tag(n(1), "tag")
        });
        assert_eq!(
            changed,
            [
                r#"1 Name { old: None, new: Some("a") }"#,
                "1 Type { old: None, new: Some(1) }",
                r#"1 Attribute { id: 1, old: None, new: Some(String("x")) }"#,
                "1 Tag { id: 0, is_set: false }",
            ]
        );
    }
}
