use crate::alias::{Aliases, IdKind, defined_name};
use crate::attributes::{AttributeStore, AttributeValue};
use crate::comments::{Comment, CommentId, Comments};
use crate::document::Document;
use crate::error::InvalidOperation;
use crate::name_dictionary::NameDictionary;
use crate::node_id::NodeId;
use crate::operation::Operation;
use crate::source::Source;
use crate::unit::Unit;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// The first id that is an alias (SP5). Aliases are never used in a document.
pub const FIRST_ALIAS: usize = 1 << 31;

type Result = std::result::Result<(), InvalidOperation>;

/// The tree of nodes at some revision. It only changes by applying operations, which either succeed or
/// leave it as it was.
#[derive(Debug, Clone)]
pub struct NodeStore {
    // A map, since an id comes from the file and may be large
    nodes: BTreeMap<NodeId, Node>,
    pub(crate) next_node_id: usize,
    pub(crate) comments: Comments,
    /// SP17. Two of them are never the same document.
    pub(crate) sources: BTreeMap<usize, Source>,
    is_complete: bool,
    /// The largest number of bytes in an array that this program wants to handle
    pub(crate) max_array_size: usize,
    /// Only in a `Replica`. Otherwise aliases are not valid.
    pub(crate) aliases: Option<Aliases>,
    pub type_names: NameDictionary,
    pub attribute_names: NameDictionary,
    pub tag_names: NameDictionary,
}

impl Default for NodeStore {
    fn default() -> Self {
        Self::new()
    }
}

/// What some operations changed, to go back to how it was before them
#[derive(Default)]
pub(crate) struct Backup {
    /// The nodes that were changed or removed, or `None` for those that didn't exist
    nodes: BTreeMap<NodeId, Option<Node>>,
    /// In the order in which they were defined
    names: Vec<(IdKind, usize, Option<String>)>,
    /// Like the nodes
    comments: BTreeMap<CommentId, Option<Comment>>,
    sources: BTreeMap<usize, Option<Source>>,
    /// The aliases of nodes that were removed
    removed: BTreeSet<NodeId>,
    state: Option<State>,
}

/// What a backup always has
struct State {
    next_node_id: usize,
    next_comment_id: usize,
    /// Of types, attributes and tags
    next_ids: [usize; 3],
    is_complete: bool,
}

fn check_index(index: usize, count: usize) -> Result {
    if index <= count {
        Ok(())
    } else {
        Err(InvalidOperation::IndexOutOfRange { index, count })
    }
}

impl NodeStore {
    pub fn new() -> NodeStore {
        let root = Node::new(NodeId::ROOT_NODE, 0, None);
        NodeStore {
            nodes: BTreeMap::from([(root.id, root)]),
            next_node_id: 1,
            comments: Comments::default(),
            sources: BTreeMap::new(),
            is_complete: true,
            max_array_size: usize::MAX,
            aliases: None,
            type_names: NameDictionary::default(),
            attribute_names: NameDictionary::default(),
            tag_names: NameDictionary::default(),
        }
    }

    /// All nodes including the root, ordered by id
    pub fn nodes(&self) -> impl DoubleEndedIterator<Item = &Node> {
        self.nodes.values()
    }

    /// The number of nodes, including the root
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    pub fn root(&self) -> &Node {
        self.get(NodeId::ROOT_NODE).expect("the root always exists")
    }

    pub fn find_roots(&self) -> &Vec<NodeId> {
        &self.root().children
    }

    pub fn exists(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&self.resolve(id))
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&self.resolve(id))
    }

    /// The id for a new node: the one after the highest that was ever used
    pub fn next_node_id(&self) -> NodeId {
        NodeId::new(self.next_id(IdKind::Node))
    }

    /// Whether `node` is `ancestor`, or somewhere below it
    pub fn is_in_subtree(&self, node: NodeId, ancestor: NodeId) -> bool {
        let ancestor = self.resolve(ancestor);
        let mut next = Some(self.resolve(node));
        while let Some(id) = next {
            if id == ancestor {
                return true;
            }
            next = self.get(id).and_then(|n| n.parent);
        }
        false
    }

    /// False if an operation was skipped that this version doesn't know, and that may have changed the
    /// document (SP8)
    pub fn is_complete(&self) -> bool {
        self.is_complete
    }

    pub(crate) fn set_incomplete(&mut self) {
        self.is_complete = false;
    }

    /// Whether something can have this id
    pub(crate) fn check_id(&self, id: usize) -> Result {
        // The largest number of 32 bits is not used, so that an implementation can use it for "none"
        let end = match self.aliases {
            Some(_) => u32::MAX as usize,
            None => FIRST_ALIAS,
        };
        if id < end {
            Ok(())
        } else {
            Err(InvalidOperation::IdOutOfRange(id))
        }
    }

    /// Remember what an operation is about to change. Aliases in it have to be
    /// replaced already.
    pub(crate) fn back_up(&self, operation: &Operation, backup: &mut Backup) {
        if backup.state.is_none() {
            let names = [&self.type_names, &self.attribute_names, &self.tag_names];
            backup.state = Some(State {
                next_node_id: self.next_node_id,
                next_comment_id: self.comments.next_id,
                next_ids: names.map(|names| names.next),
                is_complete: self.is_complete,
            });
            if let Some(aliases) = &self.aliases {
                backup.removed.clone_from(&aliases.removed);
            }
        }
        let mut keep = |id: NodeId| {
            let node = || self.nodes.get(&id).cloned();
            backup.nodes.entry(id).or_insert_with(node);
        };
        match operation {
            Operation::AddNode { id, parent, .. } => {
                keep(*id);
                keep(*parent);
            }
            Operation::MoveNode { id, new_parent, .. } => {
                keep(*id);
                keep(*new_parent);
                self.get(*id).and_then(|n| n.parent).map(keep);
            }
            Operation::RemoveNode { id } => {
                self.get(*id).and_then(|n| n.parent).map(&mut keep);
                let mut below = vec![*id];
                while let Some(id) = below.pop() {
                    keep(id);
                    below.extend(self.get(id).iter().flat_map(|n| &n.children));
                }
            }
            Operation::SetType { node, .. }
            | Operation::SetName { node, .. }
            | Operation::SetAttribute { node, .. }
            | Operation::SetArray { node, .. }
            | Operation::UpdateArray { node, .. }
            | Operation::SpliceArray { node, .. }
            | Operation::RemoveAttribute { node, .. }
            | Operation::SetUnit { node, .. }
            | Operation::SetTag { node, .. }
            | Operation::RemoveTag { node, .. } => keep(*node),
            Operation::SpliceText { text, .. } | Operation::FormatText { text, .. } => {
                keep(text.node);
            }
            Operation::MoveText { from, to, .. } => {
                keep(from.node);
                keep(to.node);
            }
            Operation::AddComment { id, .. }
            | Operation::SetCommentText { id, .. }
            | Operation::ResolveComment { id, .. }
            | Operation::RemoveComment { id, .. } => {
                let comment = || self.comment(*id).cloned();
                backup.comments.entry(*id).or_insert_with(comment);
            }
            Operation::DefineTypeName { .. }
            | Operation::DefineAttributeName { .. }
            | Operation::DefineTagName { .. } => {
                if let Some((kind, id, _)) = defined_name(operation) {
                    let old = self.names(kind).and_then(|n| n.get(id));
                    backup.names.push((kind, id, old.map(str::to_string)));
                }
            }
            Operation::SetSource { id, .. } => {
                let source = || self.sources.get(id).cloned();
                backup.sources.entry(*id).or_insert_with(source);
            }
            Operation::Transaction { .. }
            | Operation::Checkpoint { .. }
            | Operation::Snapshot { .. }
            | Operation::UnknownOperation { .. } => {}
        }
    }

    /// Go back to how everything was before the operations of the backup
    pub(crate) fn restore(&mut self, backup: Backup) {
        for (id, node) in backup.nodes {
            match node {
                Some(node) => _ = self.nodes.insert(id, node),
                None => _ = self.nodes.remove(&id),
            }
        }
        for (id, comment) in backup.comments {
            self.comments.restore(id, comment);
        }
        for (id, source) in backup.sources {
            match source {
                Some(source) => _ = self.sources.insert(id, source),
                None => _ = self.sources.remove(&id),
            }
        }
        for (kind, id, name) in backup.names.into_iter().rev() {
            let names = match kind {
                IdKind::Node | IdKind::Comment | IdKind::Source => continue,
                IdKind::Type => &mut self.type_names,
                IdKind::Attribute => &mut self.attribute_names,
                IdKind::Tag => &mut self.tag_names,
            };
            names.restore(id, name);
        }
        if let Some(state) = backup.state {
            self.comments.next_id = state.next_comment_id;
            self.next_node_id = state.next_node_id;
            self.is_complete = state.is_complete;
            [
                self.type_names.next,
                self.attribute_names.next,
                self.tag_names.next,
            ] = state.next_ids;
            if let Some(aliases) = &mut self.aliases {
                aliases.removed = backup.removed;
            }
        }
    }

    pub fn string_attribute(&self, node: NodeId, attribute: &str) -> Option<&str> {
        let key = self.attribute_names.get_index(attribute)?;
        self.get(node)?.get_string_attribute(key)
    }

    /// The identity of the document, if it has one (SP4)
    pub fn document_id(&self) -> Option<Uuid> {
        let key = self.attribute_names.get_index(Document::ID_ATTRIBUTE)?;
        match self.get(NodeId::ROOT_NODE)?.get_attribute(key)? {
            AttributeValue::Uuid(id) => Some(*id),
            _ => None,
        }
    }

    /// The name of a type, or a description if it has none
    pub fn type_name(&self, id: Option<usize>) -> String {
        let Some(id) = id else {
            return "None".to_string();
        };
        let name = self.type_names.get(id).map(str::to_string);
        name.unwrap_or_else(|| format!("Type #{id}"))
    }

    pub fn attribute_name(&self, id: usize) -> String {
        let name = self.attribute_names.get(id).map(str::to_string);
        name.unwrap_or_else(|| format!("Attribute #{id}"))
    }

    pub fn tag_name(&self, id: usize) -> String {
        let name = self.tag_names.get(id).map(str::to_string);
        name.unwrap_or_else(|| format!("Tag #{id}"))
    }

    /// Whether a type, an attribute or a tag has a name
    pub(crate) fn has_name(&self, kind: IdKind, id: usize) -> bool {
        let names = match kind {
            IdKind::Type => &self.type_names,
            IdKind::Attribute => &self.attribute_names,
            IdKind::Tag => &self.tag_names,
            IdKind::Node | IdKind::Comment | IdKind::Source => return false,
        };
        names.get(id).is_some()
    }

    /// Don't use an id for something new again
    pub(crate) fn mark_used(&mut self, kind: IdKind, id: usize) {
        if id >= FIRST_ALIAS {
            if let Some(aliases) = &mut self.aliases {
                let next = &mut aliases.next[kind as usize];
                *next = (id + 1).max(*next);
            }
            return;
        }
        match kind {
            IdKind::Node => self.next_node_id = self.next_node_id.max(id + 1),
            IdKind::Type => self.type_names.mark_used(id),
            IdKind::Attribute => self.attribute_names.mark_used(id),
            IdKind::Tag => self.tag_names.mark_used(id),
            // Those have all that was ever used
            IdKind::Comment | IdKind::Source => {}
        }
    }

    pub(crate) fn node_mut(
        &mut self,
        id: NodeId,
    ) -> std::result::Result<&mut Node, InvalidOperation> {
        self.nodes
            .get_mut(&id)
            .ok_or(InvalidOperation::NodeNotFound(id))
    }

    pub(crate) fn add(
        &mut self,
        id: NodeId,
        type_id: usize,
        parent: NodeId,
        index_in_parent: usize,
    ) -> Result {
        self.check_id(id.index())?;
        self.check_id(type_id)?;
        if id.is_root() {
            return Err(InvalidOperation::RootNode);
        }
        if self.exists(id) {
            return Err(InvalidOperation::NodeExists(id));
        }
        let siblings = &mut self.node_mut(parent)?.children;
        check_index(index_in_parent, siblings.len())?;

        siblings.insert(index_in_parent, id);
        self.nodes.insert(id, Node::new(id, type_id, Some(parent)));
        self.mark_used(IdKind::Node, id.index());
        Ok(())
    }

    /// Remove a node and everything below it
    pub(crate) fn remove(&mut self, id: NodeId) -> Result {
        let node = self.get(id).ok_or(InvalidOperation::NodeNotFound(id))?;
        let parent = node.parent.ok_or(InvalidOperation::RootNode)?;
        self.node_mut(parent)?.children.retain(|child| *child != id);

        // Not recursive, since the tree can be deeper than the stack
        let mut to_remove = vec![id];
        while let Some(id) = to_remove.pop() {
            if let Some(node) = self.nodes.remove(&id) {
                to_remove.extend(node.children);
            }
            if let Some(aliases) = &mut self.aliases
                && id.index() >= FIRST_ALIAS
            {
                aliases.removed.insert(id);
            }
        }
        Ok(())
    }

    /// The index is the position of the node after the move: the node is first removed from its old
    /// parent, and then inserted.
    pub(crate) fn move_node(
        &mut self,
        id: NodeId,
        new_parent: NodeId,
        index_in_new_parent: usize,
    ) -> Result {
        let node = self.get(id).ok_or(InvalidOperation::NodeNotFound(id))?;
        let old_parent = node.parent.ok_or(InvalidOperation::RootNode)?;
        let target = self
            .get(new_parent)
            .ok_or(InvalidOperation::NodeNotFound(new_parent))?;
        if self.is_in_subtree(new_parent, id) {
            return Err(InvalidOperation::MoveIntoItself(id));
        }
        let count = target.children.len() - usize::from(old_parent == new_parent);
        check_index(index_in_new_parent, count)?;

        self.node_mut(old_parent)?
            .children
            .retain(|child| *child != id);
        self.node_mut(new_parent)?
            .children
            .insert(index_in_new_parent, id);
        self.node_mut(id)?.parent = Some(new_parent);
        Ok(())
    }

    pub(crate) fn define_name(&mut self, kind: IdKind, id: usize, name: &str) -> Result {
        self.check_id(id)?;
        let names = match kind {
            IdKind::Node | IdKind::Comment | IdKind::Source => {
                unreachable!("these are not defined by name")
            }
            IdKind::Type if id == 0 => return Err(InvalidOperation::UndefinedTypeName),
            IdKind::Type => &mut self.type_names,
            IdKind::Attribute => &mut self.attribute_names,
            IdKind::Tag => &mut self.tag_names,
        };
        match names.get_index(name) {
            Some(other) if other != id => Err(InvalidOperation::DuplicateName {
                name: name.to_string(),
                id: other,
            }),
            _ => {
                names.insert(id, name);
                self.mark_used(kind, id);
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: NodeId,
    pub name: Option<String>,
    /// The type, or `None` if it is undefined
    pub type_id: Option<usize>,
    /// The parent, or `None` for the root
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub attributes: AttributeStore,
    /// Each one only once. The order has no meaning.
    pub tags: Vec<usize>,
}

impl Node {
    fn new(id: NodeId, type_id: usize, parent: Option<NodeId>) -> Node {
        let mut node = Node {
            id,
            parent,
            name: None,
            type_id: None,
            children: vec![],
            attributes: AttributeStore::default(),
            tags: vec![],
        };
        node.set_type(type_id);
        node
    }

    /// Type 0 is the undefined type
    pub(crate) fn set_type(&mut self, id: usize) {
        self.type_id = (id != 0).then_some(id);
    }

    pub(crate) fn set_name(&mut self, label: &str) {
        self.name = if label.is_empty() {
            None
        } else {
            Some(label.to_string())
        };
    }

    pub(crate) fn set_tag(&mut self, tag: usize) {
        if !self.tags.contains(&tag) {
            self.tags.push(tag);
        }
    }

    pub(crate) fn clear_tag(&mut self, tag: usize) {
        self.tags.retain(|x| *x != tag);
    }

    pub fn get_name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn get_type(&self) -> Option<usize> {
        self.type_id
    }

    pub(crate) fn set_attribute(&mut self, key: usize, value: AttributeValue) {
        self.attributes.set(key, value);
    }

    pub fn get_attribute(&self, key: usize) -> Option<&AttributeValue> {
        self.attributes.get(key)
    }

    /// What a number or the elements of an array are measured in (SP21): a code of UCUM such as `kg`, or of ISO 4217 for
    /// money, and how many digits of a whole number are behind the point. It is as it was stored, and means nothing if the
    /// attribute has [another value](AttributeValue::can_have_unit).
    pub fn get_unit(&self, key: usize) -> Option<&Unit> {
        self.attributes.unit(key)
    }

    pub fn get_string_attribute(&self, key: usize) -> Option<&str> {
        match self.attributes.get(key) {
            Some(AttributeValue::String(s)) => Some(s),
            _ => None,
        }
    }

    pub fn get_bool_attribute(&self, key: usize) -> Option<bool> {
        match self.attributes.get(key) {
            Some(AttributeValue::Bool(s)) => Some(*s),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InvalidOperation::*;

    const ROOT: NodeId = NodeId::ROOT_NODE;

    fn n(id: usize) -> NodeId {
        NodeId::new(id)
    }

    /// 1, 2 and 3 in the root, and 4 in 1
    fn example() -> NodeStore {
        let mut store = NodeStore::new();
        for (id, parent, index) in [(1, ROOT, 0), (2, ROOT, 1), (3, ROOT, 2), (4, n(1), 0)] {
            store.add(n(id), 0, parent, index).unwrap();
        }
        store
    }

    #[test]
    fn add_and_remove() {
        let mut store = example();
        assert_eq!(store.len(), 5);
        assert_eq!(store.get(n(4)).unwrap().parent, Some(n(1)));
        assert_eq!(store.root().parent, None);

        store.remove(n(1)).unwrap();
        assert_eq!(store.find_roots(), &[n(2), n(3)]);
        assert!(!store.exists(n(4)));
        assert_eq!(store.next_node_id(), n(5));

        // The id of a removed node can be used again
        store.add(n(1), 7, n(2), 0).unwrap();
        assert_eq!(store.get(n(1)).unwrap().type_id, Some(7));
    }

    #[test]
    fn move_within_parent() {
        let mut store = example();
        for (index, expected) in [(1, [2, 1, 3]), (2, [2, 3, 1]), (0, [1, 2, 3])] {
            store.move_node(n(1), ROOT, index).unwrap();
            assert_eq!(store.find_roots(), &expected.map(n));
        }
    }

    #[test]
    fn invalid_operations_change_nothing() {
        let mut store = example();
        store.define_name(IdKind::Type, 1, "a").unwrap();
        let before = format!("{store:?}");
        let out_of_range = |index, count| Err(IndexOutOfRange { index, count });

        assert_eq!(store.add(ROOT, 0, n(1), 0), Err(RootNode));
        assert_eq!(store.add(n(2), 0, ROOT, 0), Err(NodeExists(n(2))));
        assert_eq!(store.add(n(5), 0, n(9), 0), Err(NodeNotFound(n(9))));
        assert_eq!(store.add(n(5), 0, ROOT, 4), out_of_range(4, 3));
        assert_eq!(
            store.add(n(FIRST_ALIAS), 0, ROOT, 0),
            Err(IdOutOfRange(FIRST_ALIAS))
        );
        assert_eq!(store.remove(ROOT), Err(RootNode));
        assert_eq!(store.remove(n(9)), Err(NodeNotFound(n(9))));
        assert_eq!(store.move_node(ROOT, n(1), 0), Err(RootNode));
        assert_eq!(store.move_node(n(1), n(1), 0), Err(MoveIntoItself(n(1))));
        assert_eq!(store.move_node(n(1), n(4), 0), Err(MoveIntoItself(n(1))));
        assert_eq!(store.move_node(n(1), n(9), 0), Err(NodeNotFound(n(9))));
        assert_eq!(store.move_node(n(1), ROOT, 3), out_of_range(3, 2));
        assert_eq!(store.move_node(n(4), ROOT, 4), out_of_range(4, 3));
        assert_eq!(
            store.define_name(IdKind::Type, 0, "b"),
            Err(UndefinedTypeName)
        );
        assert_eq!(
            store.define_name(IdKind::Type, 2, "a"),
            Err(DuplicateName {
                name: "a".to_string(),
                id: 1
            })
        );

        assert_eq!(format!("{store:?}"), before);
    }

    #[test]
    fn deep_trees_do_not_overflow_the_stack() {
        let mut store = NodeStore::new();
        for id in 1..200_000 {
            store.add(n(id), 0, n(id - 1), 0).unwrap();
        }
        store.remove(n(1)).unwrap();
        assert!(store.is_empty());
    }
}
