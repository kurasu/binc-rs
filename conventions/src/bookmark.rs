//! The address of a `binc.bookmark`: whether it is one, where it leads to, and whether it can be opened. It can be from
//! somebody else, so everything that opens addresses should ask here first.

use url::Url;

pub const BOOKMARK: &str = "binc.bookmark";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// When somebody clicks
    Directly,
    /// The whole address has to be shown before, because any program can be behind it
    AfterAsking,
    /// It could run something, or read files
    Never,
}

/// A whole address
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// What to open. It means the same as the text in the document, without what could hide something, such as line breaks.
    pub url: String,
    /// Where it leads to, which has to be shown. Letters that aren't ASCII are encoded, since many look like others.
    pub host: Option<String>,
    pub opening: Opening,
}

const NEVER: [&str; 5] = ["javascript", "vbscript", "data", "blob", "file"];
const WEB: [&str; 2] = ["http", "https"];
const BINC: [&str; 3] = ["binc", "bincs", "binc+tcp"];

impl Address {
    /// `None` if it isn't a whole address, such as `example.com/soup`
    pub fn read(text: &str) -> Option<Address> {
        let url = Url::parse(text).ok()?;
        let scheme = url.scheme();
        if is_host_with_port(&url) {
            return None;
        }
        let host = url.host_str().filter(|host| !host.is_empty());
        let is_binc = BINC.contains(&scheme);
        if is_binc && host.is_none() {
            return None;
        }
        let opening = match scheme {
            _ if NEVER.contains(&scheme) => Opening::Never,
            _ if is_binc || WEB.contains(&scheme) => Opening::Directly,
            _ => Opening::AfterAsking,
        };
        Some(Address {
            host: host.map(str::to_string),
            opening,
            url: url.into(),
        })
    }

    /// Whether it is a document of binc, which browsers don't know
    pub fn is_binc(&self) -> bool {
        let scheme = self.url.split(':').next();
        scheme.is_some_and(|scheme| BINC.contains(&scheme))
    }
}

/// The whole address for what people type, such as `example.com/soup`. `None` if it is whole already, or if it can't be one.
pub fn complete(text: &str) -> Option<String> {
    let text = text.trim();
    if text.contains(char::is_whitespace) || Address::read(text).is_some() {
        return None;
    }
    let whole = format!("https://{}", text.trim_start_matches('/'));
    let host = Address::read(&whole)?.host?;
    let is_likely = host.contains(['.', ':']) || host == "localhost";
    is_likely.then_some(whole)
}

/// `example.com:8080` looks like an address with the scheme `example.com`
fn is_host_with_port(url: &Url) -> bool {
    let is_host = url.scheme().contains('.') || url.scheme() == "localhost";
    let port = url.path().split('/').next().unwrap_or("");
    is_host && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_opened() {
        let opening = |text| Address::read(text).map(|address| address.opening);
        for text in [
            "https://example.com/soup?a=1&b=2#salt",
            "HTTP://example.com",
            "http://[::1]:8080/",
            "binc://localhost/plan.binc",
            "bincs://example.com/a/b.binc",
        ] {
            assert_eq!(opening(text), Some(Opening::Directly), "{text}");
        }
        for text in [
            "mailto:walter@example.com",
            "tel:5550100",
            "ssh://example.com",
        ] {
            assert_eq!(opening(text), Some(Opening::AfterAsking), "{text}");
        }
        for text in [
            "javascript:alert(1)",
            " JavaScript:alert(1)",
            "java\nscript:alert(1)",
            "\u{1}javascript:alert(1)",
            "data:text/html,hello",
            "file:///etc/hosts",
            "vbscript:x",
            "blob:https://example.com/1",
        ] {
            assert_eq!(opening(text), Some(Opening::Never), "{text:?}");
        }
        for text in [
            "",
            "soup",
            "example.com/soup",
            "example.com:8080/soup",
            "localhost:3000",
            "/soup",
            "//example.com/soup",
            "https://",
            "binc:plan",
        ] {
            assert_eq!(opening(text), None, "{text}");
        }
    }

    /// The title and the start of an address can say anything
    #[test]
    fn where_it_leads_to() {
        let host = |text| Address::read(text).unwrap().host;
        let is = |name: &str| Some(name.to_string());
        assert_eq!(host("https://example.com@example.net/"), is("example.net"));
        assert_eq!(host("https:\\\\example.net\\soup"), is("example.net"));
        assert_eq!(host("https://bücher.example/"), is("xn--bcher-kva.example"));
        assert_eq!(host("mailto:walter@example.com"), None);
        let hidden = Address::read("https://exam\nple.com/a\tb").unwrap();
        assert_eq!(hidden.url, "https://example.com/ab");
    }

    #[test]
    fn completing() {
        let whole = |text| complete(text).unwrap_or_default();
        assert_eq!(whole("example.com/soup"), "https://example.com/soup");
        assert_eq!(whole(" example.com:8080 "), "https://example.com:8080");
        assert_eq!(whole("//example.com/a"), "https://example.com/a");
        assert_eq!(whole("localhost:3000"), "https://localhost:3000");
        for text in [
            "",
            "soup",
            "leek soup.",
            "https://example.com",
            "javascript:alert(1)",
        ] {
            assert_eq!(complete(text), None, "{text}");
        }
    }
}
