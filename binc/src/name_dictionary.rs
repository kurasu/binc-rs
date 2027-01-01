use std::collections::BTreeMap;
use std::sync::Arc;

/// Names of types, attributes or tags. Two ids never have the same name.
#[derive(Debug, Default, Clone)]
pub struct NameDictionary {
    // A map, since an id comes from the file and may be large
    names: BTreeMap<usize, Arc<str>>,
    ids: BTreeMap<Arc<str>, usize>,
    /// The id after the highest one that was ever used, also without a name
    pub(crate) next: usize,
}

/// Only the names count
impl PartialEq for NameDictionary {
    fn eq(&self, other: &Self) -> bool {
        self.names == other.names
    }
}

impl Eq for NameDictionary {}

impl NameDictionary {
    pub(crate) fn insert(&mut self, id: usize, name: &str) {
        self.remove(id);
        let name: Arc<str> = name.into();
        self.names.insert(id, name.clone());
        self.ids.insert(name, id);
        self.mark_used(id);
    }

    /// A node can have an id that has no name. Nothing new gets that id.
    pub(crate) fn mark_used(&mut self, id: usize) {
        self.next = self.next.max(id + 1);
    }

    fn remove(&mut self, id: usize) {
        // The name may belong to another id by now
        if let Some(name) = self.names.remove(&id)
            && self.ids.get(&name) == Some(&id)
        {
            self.ids.remove(&name);
        }
    }

    /// Go back to an earlier name, or none
    pub(crate) fn restore(&mut self, id: usize, name: Option<String>) {
        match name {
            Some(name) => self.insert(id, &name),
            None => self.remove(id),
        }
    }

    pub fn get(&self, id: usize) -> Option<&str> {
        self.names.get(&id).map(|name| &**name)
    }

    pub fn get_index(&self, name: &str) -> Option<usize> {
        self.ids.get(name).copied()
    }

    /// Ids and names, ordered by id
    pub fn iter(&self) -> impl Iterator<Item = (usize, &str)> {
        self.names.iter().map(|(id, name)| (*id, &**name))
    }

    /// The id for something new: the one after the highest that was ever used (SP5)
    pub(crate) fn next_id(&self, first: usize) -> usize {
        self.next.max(first)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_follow_names() {
        let mut names = NameDictionary::default();
        names.insert(5, "a");
        names.insert(7, "b");
        assert_eq!(names.get_index("a"), Some(5));

        names.insert(5, "c");
        assert_eq!(
            (names.get_index("a"), names.get_index("c")),
            (None, Some(5))
        );
        // The old name is free for another id
        names.insert(7, "a");
        assert_eq!(
            (names.get_index("a"), names.get_index("b")),
            (Some(7), None)
        );

        names.restore(7, Some("b".into()));
        names.restore(5, Some("a".into()));
        assert_eq!(
            (names.get_index("a"), names.get_index("b")),
            (Some(5), Some(7))
        );
        names.restore(7, None);
        assert_eq!(
            (names.get_index("b"), names.get(7), names.len()),
            (None, None, 1)
        );
    }

    /// While a backup is restored, two ids can have the same name for a moment
    #[test]
    fn in_any_order() {
        let mut names = NameDictionary::default();
        names.insert(1, "b");
        names.insert(2, "a");
        names.restore(1, Some("a".into()));
        names.restore(2, None);
        assert_eq!(
            (names.get_index("a"), names.get_index("b")),
            (Some(1), None)
        );
    }
}
