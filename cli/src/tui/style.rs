//! Colours, and small pieces that several screens use. Only the 16 colours of the terminal, so that they fit to its
//! theme, whether it is light or dark.

use crate::text::safe;
use binc_repo::Presence;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

pub const ACCENT: Color = Color::Cyan;
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
/// How long something glows after others have changed it
pub const GLOW: Duration = Duration::from_millis(1600);
const FLASH: Duration = Duration::from_millis(300);

/// Whether something may move or flash. `BINC_EFFECTS=off` stops that, for people who don't like it, and for slow
/// connections.
pub fn has_effects() -> bool {
    static EFFECTS: OnceLock<bool> = OnceLock::new();
    *EFFECTS.get_or_init(|| {
        let value = std::env::var("BINC_EFFECTS").unwrap_or_default();
        !matches!(value.to_lowercase().as_str(), "off" | "0" | "no" | "false")
    })
}

/// How long to wait before something that moves is drawn again
pub fn frame_delay() -> Duration {
    Duration::from_millis(if has_effects() { 80 } else { 500 })
}

pub fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

pub fn accent() -> Style {
    Style::new().fg(ACCENT)
}

pub fn selected() -> Style {
    // Without the other colours of the row, which can be unreadable on this one
    Style::new()
        .fg(Color::Reset)
        .bg(Color::Reset)
        .add_modifier(Modifier::REVERSED | Modifier::BOLD)
        .remove_modifier(Modifier::DIM)
}

/// The style of something that was changed this long ago
pub fn glow(age: Duration) -> Style {
    let style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
    match age < FLASH && has_effects() {
        true => style.add_modifier(Modifier::REVERSED),
        false => style,
    }
}

pub fn panel(title: &str) -> Block<'static> {
    // The border is dim, and terminals disagree about text that is both
    let style = Style::new()
        .add_modifier(Modifier::BOLD)
        .remove_modifier(Modifier::DIM);
    let title = match title {
        "" => Line::default(),
        title => Line::from(Span::styled(format!(" {title} "), style)),
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(dim())
        .title(title)
}

/// Space for a list and for what belongs to the selected row: next to each other, or one below the other if the window
/// is narrow. `None` if there is only space for one of them.
pub fn two_panels(area: Rect) -> Option<[Rect; 2]> {
    let parts = [Constraint::Fill(3), Constraint::Fill(2)];
    match (area.width, area.height) {
        (76.., _) => Some(Layout::horizontal(parts).areas(area)),
        (_, 18..) => Some(Layout::vertical(parts).areas(area)),
        _ => None,
    }
}

pub fn spinner(since: Duration) -> &'static str {
    if !has_effects() {
        return "…";
    }
    SPINNER[(since.as_millis() / 80) as usize % SPINNER.len()]
}

pub fn person_name(person: &Presence) -> String {
    match person.name.as_str() {
        "" => "Someone".to_string(),
        name => short(name, 30),
    }
}

/// A color for each person, which is the same everywhere
pub fn person_color(person: &Presence) -> Color {
    name_color(&person.name)
}

pub fn name_color(name: &str) -> Color {
    let hash = name.bytes().fold(7u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte.into())
    });
    let colors = [
        Color::Magenta,
        Color::Green,
        Color::Blue,
        Color::Yellow,
        Color::Red,
        Color::Cyan,
    ];
    colors[hash as usize % colors.len()]
}

/// Text that is safe to show, and never longer than this number of characters. A name can have megabytes.
pub fn short(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", safe(&text[..end])),
        None => safe(text).into_owned(),
    }
}

pub fn count(number: usize, what: &str) -> String {
    match number {
        1 => format!("1 {what}"),
        _ => format!("{number} {what}s"),
    }
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} B"),
        1000..1_000_000 => format!("{} kB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// The last part of a type, such as `todo` of `https://example.com/todo`
pub fn short_type(document_type: &str) -> String {
    let mut parts = document_type.rsplit(['/', ':', '#']);
    let last = parts.find(|part| !part.is_empty());
    short(last.unwrap_or(document_type), 14)
}

pub fn age(time: SystemTime) -> String {
    // The clocks of two computers can disagree
    let seconds = time.elapsed().unwrap_or_default().as_secs();
    match seconds {
        0..60 => "now".to_string(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        86400..31_536_000 => format!("{}d", seconds / 86400),
        _ => format!("{}y", seconds / 31_536_000),
    }
}

/// Keep a selected row on the screen, by returning the first row that is shown
pub fn scroll(top: usize, selected: usize, height: usize, count: usize) -> usize {
    let height = height.max(1);
    let lowest = (selected + 1).saturating_sub(height);
    let top = top.clamp(lowest, selected.max(lowest));
    top.min(count.saturating_sub(height))
}

/// Break a text into lines that are not wider than this, between words if possible
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    let mut line_width = 0;
    for c in text.chars() {
        let char_width = Span::raw(c.to_string()).width();
        if line_width + char_width > width && !line.is_empty() {
            let rest = match line.rfind(' ') {
                Some(space) if c != ' ' => line.split_off(space + 1),
                _ => String::new(),
            };
            line_width = Span::raw(rest.as_str()).width();
            lines.push(std::mem::replace(&mut line, rest));
            // The space between two words is where the line ends
            if c == ' ' {
                continue;
            }
        }
        line.push(c);
        line_width += char_width;
    }
    lines.push(line);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling() {
        assert_eq!(scroll(0, 5, 10, 100), 0);
        assert_eq!(scroll(0, 10, 10, 100), 1);
        assert_eq!(scroll(50, 10, 10, 100), 10);
        assert_eq!(scroll(95, 99, 10, 100), 90);
        assert_eq!(scroll(7, 2, 10, 3), 0);
        assert_eq!(scroll(0, 0, 0, 0), 0);
    }

    #[test]
    fn texts() {
        assert_eq!(short("a\x1bäöü", 3), "a\\u{1b}ä…");
        assert_eq!(short("aä", 2), "aä");
        assert_eq!(short_type("https://example.com/todo/"), "todo");
        assert_eq!(short_type("urn:x"), "x");
        assert_eq!(short_type("recipes"), "recipes");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(48_000), "48 kB");
        assert_eq!(size(1_250_000), "1.2 MB");
        assert_eq!(age(SystemTime::now() + Duration::from_secs(9)), "now");
        assert_eq!(age(SystemTime::now() - Duration::from_secs(7300)), "2h");
    }
}
