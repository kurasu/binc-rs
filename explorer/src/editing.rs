//! Adding, moving and removing nodes. Every action is one transaction, so that undo takes it back as a whole.

use crate::store::{ROOT, Store};
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use gpui::Context;

/// Where something is dropped at a row
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Before,
    In,
    After,
}

/// One step for a node
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    /// Into the node above it
    In,
    /// Out of its parent
    Out,
}

/// The parent and the index there, which counts without the node itself, as in `MoveNode`
type Position = (NodeId, usize);

/// The position for a node that is dropped at another one, or `None` if it can't be there
pub fn drop_position(
    nodes: &NodeStore,
    id: NodeId,
    target: NodeId,
    zone: Zone,
) -> Option<Position> {
    if id == ROOT || nodes.is_in_subtree(target, id) {
        return None;
    }
    let node = nodes.get(target)?;
    let (parent, sibling) = match node.parent.filter(|_| zone != Zone::In) {
        Some(parent) => (parent, Some(target)),
        None => (target, None),
    };
    let mut others = nodes.get(parent)?.children.iter().filter(|c| **c != id);
    let index = match sibling {
        None => others.count(),
        Some(sibling) => {
            let index = others.position(|c| *c == sibling)?;
            index + usize::from(zone == Zone::After)
        }
    };
    Some((parent, index))
}

/// The position after one step, or `None` if there is nowhere to go
pub fn step_position(nodes: &NodeStore, id: NodeId, step: Step) -> Option<Position> {
    let parent = nodes.get(id)?.parent?;
    let siblings = &nodes.get(parent)?.children;
    let index = siblings.iter().position(|c| *c == id)?;
    match step {
        Step::Up => Some((parent, index.checked_sub(1)?)),
        Step::Down => (index + 1 < siblings.len()).then_some((parent, index + 1)),
        Step::In => {
            let above = siblings[index.checked_sub(1)?];
            Some((above, nodes.get(above)?.children.len()))
        }
        Step::Out => {
            let above = nodes.get(parent)?.parent?;
            let index = nodes
                .get(above)?
                .children
                .iter()
                .position(|c| *c == parent)?;
            Some((above, index + 1))
        }
    }
}

impl Store {
    /// A new node after the selected one, or as the last one in it. Most lists have nodes of only one type, so it gets the
    /// type of its neighbour.
    pub fn add_node(&mut self, is_inside: bool, cx: &mut Context<Self>) -> Option<NodeId> {
        let id = self.selected();
        let nodes = self.shown().nodes();
        let node = nodes.get(id)?;
        let (parent, neighbour) = match node.parent.filter(|_| !is_inside) {
            Some(parent) => (parent, Some(id)),
            None => (id, node.children.last().copied()),
        };
        let siblings = &nodes.get(parent)?.children;
        let index = match parent == id {
            true => siblings.len(),
            false => siblings.iter().position(|c| *c == id)? + 1,
        };
        let kind = neighbour.and_then(|id| nodes.get(id)?.type_id);
        let kind = kind.map_or(String::new(), |id| nodes.type_name(Some(id)));
        self.insert_node(&kind, (parent, index), cx)
    }

    /// A new node with a type at the end of another one
    pub fn add_typed(
        &mut self,
        type_name: &str,
        parent: NodeId,
        cx: &mut Context<Self>,
    ) -> Option<NodeId> {
        let index = self.shown().get(parent)?.children.len();
        self.insert_node(type_name, (parent, index), cx)
    }

    fn insert_node(
        &mut self,
        type_name: &str,
        (parent, index): Position,
        cx: &mut Context<Self>,
    ) -> Option<NodeId> {
        let new = self.try_edit(cx, |tx| {
            let id = tx.insert_node(type_name, parent, index)?;
            crate::conventions::prepare(tx, id, type_name, crate::services::now())?;
            Ok(id)
        })?;
        self.select(new, cx);
        Some(new)
    }

    pub fn remove_node(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if id == ROOT {
            return self.tell("The root of a document can't be removed.", cx);
        }
        // The next one is selected, so that several can be removed one after the other
        let nodes = self.shown().nodes();
        let next = nodes.get(id).and_then(|node| {
            let siblings = &nodes.get(node.parent?)?.children;
            let index = siblings.iter().position(|c| *c == id)?;
            let before = index.checked_sub(1).and_then(|i| siblings.get(i));
            siblings.get(index + 1).or(before).copied()
        });
        let was_selected = nodes.is_in_subtree(self.selected(), id);
        if self.try_edit(cx, |tx| tx.remove_node(id)).is_some()
            && was_selected
            && let Some(next) = next
        {
            self.select(next, cx);
        }
    }

    pub fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        let id = self.selected();
        if let Some(position) = step_position(self.shown().nodes(), id, step) {
            self.move_to(id, position, cx);
        }
    }

    pub fn drop_node(&mut self, id: NodeId, target: NodeId, zone: Zone, cx: &mut Context<Self>) {
        if let Some(position) = drop_position(self.shown().nodes(), id, target, zone) {
            self.move_to(id, position, cx);
        }
    }

    fn move_to(&mut self, id: NodeId, (parent, index): Position, cx: &mut Context<Self>) {
        let moved = self.try_edit(cx, |tx| tx.move_node(id, parent, index));
        if moved.is_some() {
            self.select(id, cx);
        }
    }

    pub fn toggle_tag(&mut self, id: NodeId, tag: &str, cx: &mut Context<Self>) {
        let nodes = self.shown().nodes();
        let tag_id = nodes.tag_names.get_index(tag);
        let is_set = nodes
            .get(id)
            .is_some_and(|n| tag_id.is_some_and(|tag| n.tags.contains(&tag)));
        self.try_edit(cx, |tx| match is_set {
            true => tx.remove_tag(id, tag),
            false => tx.set_tag(id, tag),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc_repo::Repo;

    #[test]
    fn positions() {
        let doc = Repo::new().create();
        let [a, b, c] = doc
            .transact(|tx| {
                let a = tx.add_node("", ROOT)?;
                let b = tx.add_node("", ROOT)?;
                Ok([a, b, tx.add_node("", b)?])
            })
            .unwrap();
        let view = doc.view();
        let at = |id, target, zone| drop_position(view.nodes(), id, target, zone);
        assert_eq!(at(a, b, Zone::Before), Some((ROOT, 0)));
        assert_eq!(at(a, b, Zone::After), Some((ROOT, 1)));
        assert_eq!(at(a, b, Zone::In), Some((b, 1)));
        assert_eq!(at(c, a, Zone::Before), Some((ROOT, 0)));
        // Nothing is next to the root
        assert_eq!(at(c, ROOT, Zone::Before), Some((ROOT, 2)));
        assert_eq!(at(b, c, Zone::In), None);
        assert_eq!(at(b, b, Zone::After), None);
        let step = |id, step| step_position(view.nodes(), id, step);
        assert_eq!(step(a, Step::Up), None);
        assert_eq!(step(a, Step::Down), Some((ROOT, 1)));
        assert_eq!(step(b, Step::Down), None);
        assert_eq!(step(b, Step::In), Some((a, 0)));
        assert_eq!(step(c, Step::Out), Some((ROOT, 2)));
        assert_eq!(step(a, Step::Out), None);
    }
}
