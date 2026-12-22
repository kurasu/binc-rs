use std::collections::BTreeMap;

/// Names of types, attributes or tags. Two ids never have the same name.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NameDictionary {
    // A map, since an id comes from the file and may be large
    names: BTreeMap<usize, String>,
}

impl NameDictionary {
    pub(crate) fn insert(&mut self, id: usize, name: &str) {
        self.names.insert(id, name.to_string());
    }

    /// Go back to an earlier name, or none
    pub(crate) fn restore(&mut self, id: usize, name: Option<String>) {
        match name {
            Some(name) => _ = self.names.insert(id, name),
            None => _ = self.names.remove(&id),
        }
    }

    pub fn get(&self, id: usize) -> Option<&str> {
        self.names.get(&id).map(String::as_str)
    }

    pub fn get_index(&self, name: &str) -> Option<usize> {
        self.iter().find(|(_, n)| *n == name).map(|(id, _)| id)
    }

    /// Ids and names, ordered by id
    pub fn iter(&self) -> impl Iterator<Item = (usize, &str)> {
        self.names.iter().map(|(id, name)| (*id, name.as_str()))
    }

    /// The id after the highest one in use
    pub(crate) fn next_id(&self, first: usize) -> usize {
        self.names
            .last_key_value()
            .map_or(first, |(id, _)| (id + 1).max(first))
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}
