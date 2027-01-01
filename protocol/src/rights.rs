//! Who may do what in the folders of a server (SP27)

use crate::moves::{after_move, is_below};
use crate::people::People;
use binc::document::Document;
use binc::error::Error;
use binc::node_id::NodeId;
use binc::node_ref::NodeRef;
use binc::node_store::NodeStore;
use binc::transaction::Transaction;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The document with the rights for the folder that it is in. Lists leave it out, as everything that starts with a dot.
pub const RIGHTS: &str = ".rights.binc";

/// The `binc.type` of such a document
pub const RIGHTS_TYPE: &str = "urn:uuid:331b5e7c-719a-4e6c-bf0d-93531110e6e3";

const PERSON: &str = "person";
const GROUP: &str = "group";
const EVERYBODY: &str = "everybody";
/// The attribute with the right
const MAY: &str = "may";

/// What somebody may do. Each includes those before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Right {
    /// For them, it doesn't exist
    #[default]
    None,
    Read,
    /// Change, create, move and delete
    Write,
    /// Change the rights, and remove from the trash
    Manage,
}

/// 2 is for the right to add something without changing what others have made, which may come later
const NUMBERS: [(Right, u64); 4] = [
    (Right::None, 0),
    (Right::Read, 1),
    (Right::Write, 3),
    (Right::Manage, 4),
];

impl Right {
    /// The number in the protocol
    pub fn number(self) -> u64 {
        let found = NUMBERS.iter().find(|(right, _)| *right == self);
        found.map_or(0, |(_, number)| *number)
    }

    /// One that isn't known counts as the next lower one
    pub fn from_number(number: u64) -> Right {
        let known = NUMBERS.iter().rev().find(|(_, n)| *n <= number);
        known.map_or(Right::None, |(right, _)| *right)
    }

    /// The word in the document
    pub fn name(self) -> &'static str {
        match self {
            // Not for documents: whoever isn't in them has none
            Right::None => "none",
            Right::Read => "read",
            Right::Write => "write",
            Right::Manage => "manage",
        }
    }

    pub fn from_name(name: &str) -> Option<Right> {
        let mut all = NUMBERS.iter().map(|(right, _)| *right);
        all.find(|right| *right != Right::None && right.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// A name that belongs to them on this server
    Person(String),
    /// As the provider calls it
    Group(String),
    Everybody,
}

/// What a document says about its folder. Without any, nobody may do anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rights(pub Vec<(Who, Right)>);

impl Rights {
    /// Only children of the root count. What isn't known gives nobody a right.
    pub fn read(nodes: &NodeStore) -> Rights {
        let root = nodes.node(NodeId::ROOT_NODE);
        let children = root.into_iter().flat_map(|root| root.children());
        let rights = children.filter_map(|node| {
            let right = Right::from_name(node.get::<&str>(MAY)?)?;
            Some((Rights::who(node)?, right))
        });
        Rights(rights.collect())
    }

    /// Like `read`, for a document that may have come from anywhere. Fails if it isn't clear what it says.
    pub(crate) fn parse(document: &Document) -> Result<Rights, String> {
        if !document.nodes.is_complete() {
            return Err("the document is from a later version".to_string());
        }
        let kind = document.string_attribute(NodeId::ROOT_NODE, Document::TYPE_ATTRIBUTE);
        if kind != Some(RIGHTS_TYPE) {
            return Err("this is not a document with rights".to_string());
        }
        let root = document.nodes.node(NodeId::ROOT_NODE);
        for node in root.into_iter().flat_map(|root| root.children()) {
            // Programs can add a node first, and say later what it may do
            if let Some(right) = node.get::<&str>(MAY)
                && Rights::who(node).is_some()
                && Right::from_name(right).is_none()
            {
                return Err(format!("the right “{right}” is not known here"));
            }
        }
        Ok(Rights::read(&document.nodes))
    }

    fn who(node: NodeRef) -> Option<Who> {
        let name = || node.name().to_string();
        match () {
            () if node.has_type(PERSON) => Some(Who::Person(name())),
            () if node.has_type(GROUP) => Some(Who::Group(name())),
            () if node.has_type(EVERYBODY) => Some(Who::Everybody),
            () => None,
        }
    }

    /// Why a server doesn't accept a document. `old` are the rights before, whose names were checked already.
    pub fn check(document: &Document, old: &Rights, people: &People) -> Result<Rights, String> {
        let rights = Rights::parse(document)?;
        for (who, _) in rights
            .0
            .iter()
            .filter(|r| !old.0.iter().any(|o| o.0 == r.0))
        {
            // Otherwise whoever comes first with the name would get the right
            if let Who::Person(name) = who
                && !name.is_empty()
                && people.owner(name).is_none()
            {
                return Err(format!(
                    "nobody with the name “{name}” has logged in here yet"
                ));
            }
        }
        let can_manage = |(who, right): &(Who, Right)| {
            let has_name = !matches!(who, Who::Person(name) | Who::Group(name) if name.is_empty());
            has_name && *right == Right::Manage
        };
        match rights.0.iter().any(can_manage) {
            true => Ok(rights),
            false => Err("nobody could change the rights any more".to_string()),
        }
    }

    /// A new document that says this
    pub fn to_document(&self) -> Result<Document, Error> {
        let mut document = Document::default();
        document.get_or_assign_id()?;
        document.transact(|tx| self.write(tx))?;
        Ok(document)
    }

    /// Let a document say this. What is the same already stays, and so does what has nothing to do with rights.
    pub fn write(&self, tx: &mut Transaction) -> Result<(), Error> {
        let root = NodeId::ROOT_NODE;
        let nodes = tx.nodes();
        if nodes.string_attribute(root, Document::TYPE_ATTRIBUTE) != Some(RIGHTS_TYPE) {
            tx.set_string(root, Document::TYPE_ATTRIBUTE, RIGHTS_TYPE)?;
        }
        let root_node = tx.nodes().node(root).into_iter();
        let old = root_node
            .flat_map(|root| root.children())
            .filter_map(|node| {
                let right = node.get::<&str>(MAY).and_then(Right::from_name);
                Some((node.id(), Rights::who(node)?, right))
            });
        let old: Vec<_> = old.collect();
        for (who, right) in &self.0 {
            let mut found = old.iter().filter(|(_, w, _)| w == who);
            let node = match found.next() {
                Some((_, _, old)) if *old == Some(*right) => continue,
                Some((node, ..)) => *node,
                None => {
                    let (kind, name) = match who {
                        Who::Person(name) => (PERSON, name.as_str()),
                        Who::Group(name) => (GROUP, name.as_str()),
                        Who::Everybody => (EVERYBODY, ""),
                    };
                    let node = tx.add_node(kind, root)?;
                    if !name.is_empty() {
                        tx.set_name(node, name)?;
                    }
                    node
                }
            };
            tx.set_string(node, MAY, right.name())?;
        }
        let mut seen = vec![];
        for (node, who, _) in old {
            // The same twice would count as the higher of the two
            if seen.contains(&who) || !self.0.iter().any(|(w, _)| *w == who) {
                tx.remove_node(node)?;
            }
            seen.push(who);
        }
        Ok(())
    }
}

/// Somebody on this server. The default is somebody who has not logged in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    /// Never changes, and nobody else has it. Empty for somebody who has not logged in.
    pub id: String,
    /// What others see. The server gives it a number if it belongs to somebody else already.
    pub name: String,
    /// The groups at the provider
    pub groups: Vec<String>,
}

/// What the settings of a server say
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightsConfig {
    /// For everybody, where no document says anything
    pub default: Right,
    /// Those who may manage everything
    pub manager_users: Vec<String>,
    pub manager_groups: Vec<String>,
}

impl Default for RightsConfig {
    fn default() -> RightsConfig {
        RightsConfig {
            default: Right::Write,
            manager_users: vec![],
            manager_groups: vec![],
        }
    }
}

/// All rights on a server. Only `server/access.rs` uses them.
#[derive(Debug, Default)]
pub(crate) struct AllRights {
    pub config: RightsConfig,
    /// By the path of each document
    documents: BTreeMap<String, Arc<Rights>>,
    /// Whether there is or was any document with rights on this server
    pub is_used: bool,
}

/// The rights that count somewhere
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Nearest {
    Rights(Arc<Rights>),
    /// No document says anything
    Nothing,
    /// Nobody knows any more, such as for something in the trash whose folder is gone
    Unknown,
}

pub(crate) fn rights_path(folder: &str) -> String {
    match folder {
        "" => RIGHTS.to_string(),
        folder => format!("{folder}/{RIGHTS}"),
    }
}

/// The folder that a document with rights is for, or `None` if it is something else
pub(crate) fn folder_of(path: &str) -> Option<&str> {
    match path.strip_suffix(RIGHTS)? {
        "" => Some(""),
        folder => folder.strip_suffix('/'),
    }
}

impl AllRights {
    pub fn insert(&mut self, path: &str, rights: Rights) {
        self.is_used = true;
        self.documents.insert(path.to_string(), Arc::new(rights));
    }

    pub fn get(&self, path: &str) -> Option<&Arc<Rights>> {
        self.documents.get(path)
    }

    /// Something was moved, which can be a folder with rights in it
    pub fn rename(&mut self, old: &str, new: &str) {
        for path in self.below(old) {
            let rights = self.documents.remove(&path).expect("it was just found");
            let path = after_move(&path, old, new).expect("it is below");
            self.documents.insert(path, rights);
        }
    }

    pub fn remove(&mut self, path: &str) {
        for path in self.below(path) {
            self.documents.remove(&path);
        }
    }

    pub fn all(&self) -> Vec<String> {
        self.documents.keys().cloned().collect()
    }

    /// The documents with rights at a path and below it, but not above the top
    pub fn below(&self, path: &str) -> Vec<String> {
        // Between the two, there can be names such as `a.b` for `a`
        let below = self.documents.range(path.to_string()..);
        let below = below.take_while(|(p, _)| p.starts_with(path));
        let below = below.filter(|(p, _)| path.is_empty() || is_below(p, path));
        below.map(|(p, _)| p.clone()).collect()
    }

    /// The document that counts for a path, which is the one in the nearest folder on the way up. It can be a folder itself.
    pub fn nearest_path(&self, path: &str) -> Option<&str> {
        if self.documents.is_empty() {
            return None;
        }
        let ends = path.rmatch_indices('/').map(|(i, _)| i);
        let folders = [path.len()].into_iter().chain(ends).map(|end| &path[..end]);
        let mut found = folders
            .chain([""])
            .filter_map(|folder| self.documents.get_key_value(&rights_path(folder)));
        found.next().map(|(path, _)| path.as_str())
    }

    pub fn nearest(&self, path: &str) -> Nearest {
        let rights = self.nearest_path(path).and_then(|path| self.get(path));
        rights.map_or(Nearest::Nothing, |r| Nearest::Rights(r.clone()))
    }

    pub fn has_managers(&self) -> bool {
        !(self.config.manager_users.is_empty() && self.config.manager_groups.is_empty())
    }

    pub fn is_manager(&self, person: &Person) -> bool {
        let config = &self.config;
        let is_in = |group: &String| config.manager_groups.contains(group);
        !person.id.is_empty()
            && (config.manager_users.contains(&person.id) || person.groups.iter().any(is_in))
    }

    /// What somebody may do where these rights count
    pub fn right(&self, person: &Person, rights: &Nearest, people: &People) -> Right {
        if self.is_manager(person) {
            return Right::Manage;
        }
        let rights = match rights {
            Nearest::Rights(rights) => rights,
            Nearest::Nothing => return self.config.default,
            Nearest::Unknown => return Right::None,
        };
        let is_meant = |who: &Who| match who {
            Who::Everybody => true,
            // Without a name, `id` is empty, and nobody has that
            Who::Person(name) => {
                !person.id.is_empty() && people.owner(name) == Some(person.id.as_str())
            }
            Who::Group(group) => person.groups.contains(group),
        };
        let rights = rights.0.iter().filter(|(who, _)| is_meant(who));
        rights.map(|(_, right)| *right).max().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str) -> Who {
        Who::Person(name.to_string())
    }

    #[test]
    fn in_a_document() {
        let mut rights = Rights(vec![
            (person("Ann Berg"), Right::Manage),
            (Who::Group("family".to_string()), Right::Read),
            (Who::Everybody, Right::Read),
        ]);
        let mut document = rights.to_document().unwrap();
        assert_eq!(Rights::parse(&document), Ok(rights.clone()));
        let ids = document.nodes.root().children.clone();

        rights.0[1].1 = Right::Write;
        rights.0.remove(2);
        rights.0.push((person("Ben"), Right::Read));
        let count = document.num_operations();
        document.transact(|tx| rights.write(tx)).unwrap();
        assert_eq!(Rights::parse(&document), Ok(rights.clone()));
        assert_eq!(document.nodes.root().children[..2], ids[..2]);
        assert!(document.num_operations() > count);
        let count = document.num_operations();
        document.transact(|tx| rights.write(tx)).unwrap();
        assert_eq!(document.num_operations(), count);

        // The same twice, and a note of somebody
        let twice = |tx: &mut Transaction| {
            let node = tx.add_node(EVERYBODY, NodeId::ROOT_NODE)?;
            tx.set_string(node, MAY, "manage")?;
            let node = tx.add_node(EVERYBODY, NodeId::ROOT_NODE)?;
            tx.set_string(node, MAY, "read")?;
            tx.add_node("note", NodeId::ROOT_NODE)
        };
        document.transact(twice).unwrap();
        rights.0.push((Who::Everybody, Right::Read));
        document.transact(|tx| rights.write(tx)).unwrap();
        assert_eq!(Rights::parse(&document), Ok(rights));
        assert_eq!(document.nodes.root().children.len(), 5);
    }

    #[test]
    fn who_gets_which() {
        let mut people = People::default();
        people.add("1", "Ann Berg");
        people.add("1", "Ann Cole");
        people.add("2", "Ann Berg (2)");
        let rights = Nearest::Rights(Arc::new(Rights(vec![
            (person("ann  berg"), Right::Write),
            (Who::Group("family".to_string()), Right::Manage),
            (Who::Everybody, Right::Read),
        ])));
        let all = AllRights::default();
        let somebody = |id: &str, name: &str, groups: &[&str]| Person {
            id: id.to_string(),
            name: name.to_string(),
            groups: groups.iter().map(|g| g.to_string()).collect(),
        };
        let right = |p: &Person| all.right(p, &rights, &people);
        // Old names still belong to her
        assert_eq!(right(&somebody("1", "Ann Cole", &[])), Right::Write);
        assert_eq!(right(&somebody("2", "Ann Berg (2)", &[])), Right::Read);
        assert_eq!(right(&somebody("2", "", &["family"])), Right::Manage);
        // Nobody else gets them, whatever they say
        assert_eq!(right(&somebody("", "Ann Berg", &[])), Right::Read);
        assert_eq!(right(&somebody("3", "Ann Berg", &[])), Right::Read);
    }

    #[test]
    fn numbers() {
        for (right, number) in NUMBERS {
            assert_eq!(right.number(), number);
            assert_eq!(Right::from_number(number), right);
        }
        // To add things is not yet to change them
        assert_eq!(Right::from_number(2), Right::Read);
        assert_eq!(Right::from_number(99), Right::Manage);
        assert!(Right::Read < Right::Write && Right::None < Right::Read);
    }
}
