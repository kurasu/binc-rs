//! Which name belongs to whom on a server (SP27), so that nobody can take that of somebody else

use crate::message::Presence;
use std::collections::BTreeMap;

/// Names of people who have logged in, each of which belongs to one of them for ever
#[derive(Debug, Clone, Default)]
pub struct People {
    /// The id of the person for each name, as `key` writes it
    owners: BTreeMap<String, String>,
    /// The names of each person, by id. The last one is the newest.
    names: BTreeMap<String, Vec<String>>,
}

/// Longer names are cut off, so that there is room for a number behind them
const MAX_LENGTH: usize = Presence::MAX_NAME - 16;

/// Characters that nobody sees, or that change the order of others
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
    ) || matches!(c, '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}')
        || matches!(c, '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
        || matches!(c, '\u{ffa0}' | '\u{fff0}'..='\u{fff8}' | '\u{e0000}'..='\u{e0fff}')
}

/// A name without anything that could hide that it is not the one of somebody else
fn clean(name: &str) -> String {
    let visible = name.chars().filter(|c| !is_invisible(*c));
    let visible: String = visible
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = visible.split_whitespace().collect();
    words.join(" ")
}

/// The same for names that people would take for the same
fn key(name: &str) -> String {
    clean(name).to_lowercase()
}

impl People {
    /// Add a name that somebody got before
    pub fn add(&mut self, id: &str, name: &str) {
        let owner = self.owners.entry(key(name));
        if owner.or_insert_with(|| id.to_string()) == id {
            let names = self.names.entry(id.to_string()).or_default();
            names.retain(|n| n != name);
            names.push(name.to_string());
        }
    }

    /// The id of the person who has a name
    pub fn owner(&self, name: &str) -> Option<&str> {
        self.owners.get(&key(name)).map(String::as_str)
    }

    /// All names of a person. Those that they had before are still theirs, and the last one is the newest.
    pub fn names(&self, id: &str) -> &[String] {
        self.names.get(id).map_or(&[], Vec::as_slice)
    }

    /// The name for somebody who would like to have this one, or with a number behind it if it belongs to somebody else.
    /// It is only theirs after `add`.
    pub fn choose(&self, id: &str, name: &str) -> String {
        let mut name = clean(name);
        name.truncate(name.floor_char_boundary(MAX_LENGTH));
        name.truncate(name.trim_end().len());
        if name.is_empty() {
            name = "Somebody".to_string();
        }
        let is_free = |name: &String| self.owner(name).is_none_or(|owner| owner == id);
        let others = (2..).map(|n: u64| format!("{name} ({n})"));
        let mut names = std::iter::once(name.clone()).chain(others);
        names.find(is_free).expect("there is always another number")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(people: &mut People, id: &str, name: &str) -> String {
        let name = people.choose(id, name);
        people.add(id, &name);
        name
    }

    #[test]
    fn names() {
        let mut people = People::default();
        assert_eq!(enter(&mut people, "1", "Ann Berg"), "Ann Berg");
        assert_eq!(enter(&mut people, "2", "Ann Berg"), "Ann Berg (2)");
        for name in [
            "ann  berg ",
            "Ann\tBerg",
            "Ann Berg\n",
            "A\u{200b}nn Berg",
            "\u{202e}Ann Berg",
        ] {
            assert_eq!(people.owner(name), Some("1"), "{name:?}");
            let other = people.choose("3", name);
            assert!(other.ends_with(" (3)"), "{other:?}");
        }
        // The same again, whoever comes first
        assert_eq!(enter(&mut people, "2", "Ann Berg"), "Ann Berg (2)");
        assert_eq!(enter(&mut people, "1", "Ann Berg"), "Ann Berg");
        // Somebody is really called like that
        assert_eq!(enter(&mut people, "3", "Ann Berg (2)"), "Ann Berg (2) (2)");

        // A name that was given up isn't free
        assert_eq!(enter(&mut people, "1", "Ann Cole"), "Ann Cole");
        assert_eq!(enter(&mut people, "4", "Ann Berg"), "Ann Berg (3)");
        assert_eq!(people.names("1"), ["Ann Berg", "Ann Cole"]);
        assert_eq!(enter(&mut people, "1", "Ann Berg"), "Ann Berg");
        assert_eq!(people.names("1"), ["Ann Cole", "Ann Berg"]);
        // The same person can write it in another way
        assert_eq!(enter(&mut people, "1", "ANN BERG"), "ANN BERG");
        assert_eq!(people.names("1").len(), 3);
        assert_eq!(people.owner("nobody"), None);
        assert!(people.names("nobody").is_empty());
    }

    #[test]
    fn strange_names() {
        let mut people = People::default();
        assert_eq!(enter(&mut people, "1", " \u{200b}\n"), "Somebody");
        assert_eq!(enter(&mut people, "2", ""), "Somebody (2)");
        let long = "ä".repeat(1000);
        let first = enter(&mut people, "1", &long);
        let second = enter(&mut people, "2", &long);
        assert_ne!(first, second);
        assert!(second.len() <= Presence::MAX_NAME);
        assert!(!enter(&mut people, "1", "a\tb\nc").contains(['\t', '\n']));
    }
}
