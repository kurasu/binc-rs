//! Finding things by words

use crate::units::{digits_of, plain_text};
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc_repo::View;
use std::collections::HashMap;

/// The words that somebody looks for. Each of them has to occur, also inside of others, and in any order. Upper and
/// lower case are the same.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    words: Vec<String>,
}

impl Query {
    pub fn new(text: &str) -> Query {
        let words = text.split_whitespace().map(str::to_lowercase);
        Query {
            words: words.collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Whether all words are in a text
    pub fn matches(&self, text: &str) -> bool {
        self.words.iter().all(|word| contains(text, word))
    }

    /// Whether all words are in some texts together
    fn matches_any(&self, texts: &[&str]) -> bool {
        let is_somewhere = |word: &String| texts.iter().any(|text| contains(text, word));
        self.words.iter().all(is_somewhere)
    }
}

/// The word is in lower case and not empty
fn contains(text: &str, word: &str) -> bool {
    if !word.is_ascii() {
        return text.to_lowercase().contains(word);
    }
    // These bytes are never a part of other characters, so nothing has to be copied
    let (first, rest) = (word.as_bytes()[0], &word.as_bytes()[1..]);
    let text = text.as_bytes();
    let last = text.len().saturating_sub(rest.len());
    text[..last].iter().enumerate().any(|(i, byte)| {
        byte.to_ascii_lowercase() == first && text[i + 1..i + word.len()].eq_ignore_ascii_case(rest)
    })
}

/// The nodes with all words in their name, type, tags, attributes or comments together, in the order of the tree. Also
/// returns how many of them come before the node `at`.
pub fn find(view: &View, query: &Query, at: NodeId) -> (Vec<NodeId>, usize) {
    if query.is_empty() {
        return (vec![], 0);
    }
    let mut comments: HashMap<NodeId, Vec<&str>> = HashMap::new();
    for comment in view.nodes().comments().filter(|c| !c.is_removed) {
        comments
            .entry(comment.node)
            .or_default()
            .push(&comment.text);
    }
    let types: HashMap<usize, &str> = view.nodes().type_names.iter().collect();
    let tags: HashMap<usize, &str> = view.nodes().tag_names.iter().collect();
    let mut found = vec![];
    let mut before = 0;
    let mut next = vec![NodeId::ROOT_NODE];
    let mut texts: Vec<&str> = vec![];
    let mut numbers: Vec<String> = vec![];
    while let Some(node) = next.pop().and_then(|id| view.get(id)) {
        next.extend(node.children.iter().rev());
        if node.id == at {
            before = found.len();
        }
        texts.clear();
        numbers.clear();
        texts.extend(node.get_name());
        texts.extend(node.type_id.and_then(|id| types.get(&id)));
        texts.extend(node.tags.iter().filter_map(|id| tags.get(id)));
        for attribute in node.attributes.iter() {
            match &attribute.value {
                AttributeValue::String(text) => texts.push(text),
                AttributeValue::Bool(_)
                | AttributeValue::Binary(_)
                | AttributeValue::Image(_)
                | AttributeValue::Array(_) => {}
                number => {
                    numbers.push(plain_text(number, digits_of(node, attribute.key)));
                }
            }
        }
        texts.extend(comments.get(&node.id).into_iter().flatten());
        let mut all = texts.clone();
        all.extend(numbers.iter().map(String::as_str));
        if query.matches_any(&all) {
            found.push(node.id);
        }
    }
    (found, before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc_repo::Repo;

    #[test]
    fn words() {
        for (words, text, expected) in [
            ("soup", "Tomato Soup", true),
            ("sou tom", "Tomato Soup", true),
            ("soup x", "Tomato Soup", false),
            ("ÄPFEL", "zwei äpfel", true),
            ("p", "p", true),
            ("ab", "a", false),
            ("ab", "aab", true),
            ("b", "ä b", true),
            ("a", "", false),
            ("", "a", true),
        ] {
            assert_eq!(Query::new(words).matches(text), expected, "{words}");
        }
    }

    #[test]
    fn nodes() {
        let doc = Repo::new().create();
        let ids = doc
            .transact(|tx| {
                let a = tx.add_node("recipe", NodeId::ROOT_NODE)?;
                tx.set_name(a, "Tomato soup")?;
                let b = tx.add_node("recipe", a)?;
                tx.set_string(b, "text", "Cook it for a while")?;
                tx.set_attribute(b, "minutes", 45u8)?;
                let c = tx.add_node("shop", NodeId::ROOT_NODE)?;
                tx.add_comment(c, None, 0, "", "Has good tomatoes")?;
                Ok([a, b, c])
            })
            .unwrap();
        let find_at = |words: &str, at| find(&doc.view(), &Query::new(words), at);
        let find = |words: &str| find_at(words, NodeId::ROOT_NODE).0;
        assert_eq!(find("tomato"), [ids[0], ids[2]]);
        assert_eq!(find("recipe"), ids[..2]);
        assert_eq!(find("recipe 45 COOK"), [ids[1]]);
        assert_eq!(find(""), []);
        assert_eq!(find("nothing"), []);
        assert_eq!(find_at("tomato", ids[1]).1, 1);
        assert_eq!(find_at("tomato", ids[2]).1, 1);
    }
}
