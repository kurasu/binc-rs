//! Text from documents and servers can come from anybody, so nothing of it may control the terminal

use std::borrow::Cow;

/// Characters that a terminal acts on instead of showing them, and those that change the order of the others
fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// One line of text that is safe to print. Unsafe characters are shown as in source code, such as `\n` or `\u{1b}`.
pub fn safe(text: &str) -> Cow<'_, str> {
    match text.contains(is_unsafe) {
        true => Cow::Owned(escape(text, is_unsafe)),
        false => Cow::Borrowed(text),
    }
}

/// The same for messages, which can have several lines
pub fn safe_lines(text: &str) -> String {
    escape(text, |c| c != '\n' && is_unsafe(c))
}

/// The same for JSON, where such characters are only in strings, so the meaning stays the same
pub fn safe_json(json: &str) -> Cow<'_, str> {
    if !json.contains(is_unsafe) {
        return Cow::Borrowed(json);
    }
    let mut result = String::with_capacity(json.len() + 16);
    for c in json.chars() {
        match is_unsafe(c) {
            true => result += &format!("\\u{:04x}", u32::from(c)),
            false => result.push(c),
        }
    }
    Cow::Owned(result)
}

fn escape(text: &str, is_unsafe: impl Fn(char) -> bool) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match is_unsafe(c) {
            true => result.extend(c.escape_default()),
            false => result.push(c),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_controls_the_terminal() {
        let all = (0..=0x9F).chain(0x2000..0x2070).filter_map(char::from_u32);
        for c in all {
            let text = format!("a{c}b");
            let (line, lines) = (safe(&text), safe_lines(&text));
            assert!(!line.contains(is_unsafe), "{c:?}");
            assert!(!lines.replace('\n', "").contains(is_unsafe), "{c:?}");
            assert_eq!(*line == text, !is_unsafe(c), "{c:?}");
            let json = serde_json::to_string(&text).unwrap();
            assert!(!safe_json(&json).contains(is_unsafe), "{c:?}");
            assert_eq!(
                serde_json::from_str::<String>(&safe_json(&json)).unwrap(),
                text
            );
        }
        assert_eq!(safe("\x1b[31mRED\n\u{9b}1m"), "\\u{1b}[31mRED\\n\\u{9b}1m");
        assert_eq!(safe_lines("a\n\tb\u{202e}"), "a\n\\tb\\u{202e}");
        // Letters with marks, emoji that are joined, and text from right to left stay as they are
        for text in ["Ünïcödé", "👩‍👩‍👧", "שלום", "日本語"] {
            assert_eq!(safe(text), text);
        }
    }
}
