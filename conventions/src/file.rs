//! Under which name a `binc.file` can be saved, as in `docs/conventions/file.md`. The name in the document can be from
//! somebody else, so everything that saves files should ask here first.

pub const FILE: &str = "binc.file";

/// An application asks before it adds a larger file, because everybody who opens the document gets it
pub const ASK_ABOVE: usize = 1_000_000;

/// Less than the 255 bytes that most systems allow, so that a program can add a number
const LONGEST: usize = 200;
/// Longer ones aren't endings, and can be cut
const LONGEST_ENDING: usize = 20;

/// A name that is safe on every system, without a folder. The application must still not overwrite anything.
pub fn name_to_save(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let replaced = |c: char| match c {
        '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
        c => c,
    };
    let name: String = name
        .chars()
        .filter(|c| !is_hidden(*c))
        .map(replaced)
        .collect();
    // Files with a point in front are hidden, and Windows leaves out points and spaces at the end
    let name = name.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
    let name = shorten(name);
    let name = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    match name {
        "" => "file".to_string(),
        name if is_device(name) => format!("_{name}"),
        name => name.to_string(),
    }
}

/// Control characters, and those that change the direction, with which `gpj.exe` can look like `exe.jpg`
fn is_hidden(c: char) -> bool {
    let direction = ['\u{61c}', '\u{200e}', '\u{200f}'];
    c.is_control()
        || direction.contains(&c)
        || ('\u{2028}'..='\u{202e}').contains(&c)
        || ('\u{2066}'..='\u{2069}').contains(&c)
}

/// Names that Windows uses itself, also with an ending
fn is_device(name: &str) -> bool {
    let name = name.split('.').next().unwrap_or_default().trim_end();
    let name = name.to_uppercase();
    let is_numbered = ["COM", "LPT"].iter().any(|device| {
        let number = name.strip_prefix(device).map(|n| n.chars());
        number.is_some_and(|mut n| {
            matches!(n.next(), Some('0'..='9' | '¹' | '²' | '³')) && n.next().is_none()
        })
    });
    is_numbered || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&name.as_str())
}

/// Cut it in front of the ending, which says what it is
fn shorten(name: &str) -> String {
    if name.len() <= LONGEST {
        return name.to_string();
    }
    let ending = name.rfind('.').map_or("", |at| &name[at..]);
    let ending = match ending.len() > LONGEST_ENDING {
        true => "",
        false => ending,
    };
    let end = name.floor_char_boundary(LONGEST - ending.len());
    format!("{}{ending}", &name[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (name, expected) in [
            ("ticket.pdf", "ticket.pdf"),
            ("Übersicht (neu).pdf", "Übersicht (neu).pdf"),
            ("../../start.sh", "start.sh"),
            ("C:\\Windows\\a.txt", "a.txt"),
            ("C:a.txt", "C_a.txt"),
            ("folder/", "file"),
            ("", "file"),
            ("..", "file"),
            (". .", "file"),
            (".bashrc", "bashrc"),
            ("a.txt. ", "a.txt"),
            ("a\n\0b.txt", "ab.txt"),
            // It would look like `exe.jpg`
            ("\u{202e}gpj.exe", "gpj.exe"),
            ("a?.txt:b", "a_.txt_b"),
            ("nul", "_nul"),
            ("Com1.txt", "_Com1.txt"),
            ("com¹", "_com¹"),
            ("con .txt", "_con .txt"),
            ("common.txt", "common.txt"),
            ("com10", "com10"),
        ] {
            assert_eq!(name_to_save(name), expected, "{name:?}");
        }
    }

    #[test]
    fn long_names() {
        let long = "ü".repeat(300);
        assert_eq!(name_to_save(&format!("{long}.pdf")).len(), 200);
        assert!(name_to_save(&format!("{long}.pdf")).ends_with("ü.pdf"));
        assert_eq!(name_to_save(&format!("a.{long}")).len(), 200);
        assert_eq!(name_to_save(&long).len(), 200);
        // What is at the end after cutting
        let spaces = format!("a{}b", " ".repeat(300));
        assert_eq!(name_to_save(&spaces), "a");
    }
}
