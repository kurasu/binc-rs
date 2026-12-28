//! The address of a document: `binc://host/path`, `bincs://host/path` or `binc+tcp://host:port/path`

use crate::moves::Deleted;
use std::fmt::{Display, Formatter};

/// The port of `binc://` if none is given
pub const DEFAULT_PORT: u16 = 2525;
/// The port of `bincs://` if none is given, which is that of HTTPS
pub const DEFAULT_TLS_PORT: u16 = 443;
/// The name of the WebSocket subprotocol
pub const WEBSOCKET_PROTOCOL: &str = "binc";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    WebSocket,
    /// WebSocket with TLS
    SecureWebSocket,
    Tcp,
}

const SCHEMES: [(&str, Transport); 3] = [
    ("binc", Transport::WebSocket),
    ("bincs", Transport::SecureWebSocket),
    ("binc+tcp", Transport::Tcp),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentUrl {
    pub transport: Transport,
    /// A name or an address. An IPv6 address is in brackets.
    pub host: String,
    pub port: u16,
    /// The path as it is used in messages, so without a slash at the start, and not percent-encoded
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidUrl(&'static str);

impl Display for InvalidUrl {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid address: {}", self.0)
    }
}

impl std::error::Error for InvalidUrl {}

/// Replace percent-encoded bytes. `None` if there is something wrong with them.
pub fn decode_path(path: &str) -> Option<String> {
    let mut bytes = vec![];
    let mut rest = path.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        rest = tail;
        if *first == b'%' {
            let digit = |b: &u8| char::from(*b).to_digit(16);
            let (high, low) = (digit(tail.first()?)?, digit(tail.get(1)?)?);
            bytes.push((high * 16 + low) as u8);
            rest = &tail[2..];
        } else {
            bytes.push(*first);
        }
    }
    String::from_utf8(bytes).ok()
}

/// Percent-encode everything that is not allowed in the path of an address
pub fn encode_path(path: &str) -> String {
    let mut result = String::new();
    for byte in path.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                result.push(char::from(byte));
            }
            _ => result.push_str(&format!("%{byte:02X}")),
        }
    }
    result
}

impl DocumentUrl {
    pub fn parse(url: &str) -> Result<DocumentUrl, InvalidUrl> {
        let (scheme, rest) = url.split_once("://").ok_or(InvalidUrl("no scheme"))?;
        let transport = SCHEMES.iter().find(|(s, _)| s.eq_ignore_ascii_case(scheme));
        let (_, transport) = *transport.ok_or(InvalidUrl("unknown scheme"))?;
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if path.contains(['?', '#']) {
            return Err(InvalidUrl("'?' and '#' have to be percent-encoded"));
        }
        let path = decode_path(path).ok_or(InvalidUrl("wrong percent-encoding"))?;

        // The colons of an IPv6 address are inside of the brackets
        let after_host = authority.rfind(']').unwrap_or(0);
        let colon = authority[after_host..].find(':').map(|i| i + after_host);
        let (host, port) = match colon {
            Some(i) => {
                let port = authority[i + 1..].parse();
                (
                    &authority[..i],
                    Some(port.map_err(|_| InvalidUrl("wrong port"))?),
                )
            }
            None => (authority, None),
        };
        if host.is_empty() || host.contains(['@', ' ']) {
            return Err(InvalidUrl("wrong host"));
        }
        let port = match (port, transport) {
            (Some(port), _) => port,
            (None, Transport::WebSocket) => DEFAULT_PORT,
            (None, Transport::SecureWebSocket) => DEFAULT_TLS_PORT,
            (None, Transport::Tcp) => return Err(InvalidUrl("TCP needs a port")),
        };
        let host = host.to_string();
        Ok(DocumentUrl {
            transport,
            host,
            port,
            path,
        })
    }

    /// The address of the server, without a document
    pub fn server(&self) -> DocumentUrl {
        DocumentUrl {
            path: String::new(),
            ..self.clone()
        }
    }

    /// Where this was before it was put into the trash (SP18). The same address if it isn't there.
    pub fn without_trash(&self) -> DocumentUrl {
        let old = Deleted::read(&self.path).map_or(self.path.as_str(), |deleted| deleted.path);
        DocumentUrl {
            path: old.to_string(),
            ..self.clone()
        }
    }

    /// Whether nobody can read what is sent there, because it is encrypted or stays on this computer
    pub fn is_private(&self) -> bool {
        let local = ["localhost", "127.0.0.1", "[::1]"];
        self.transport == Transport::SecureWebSocket
            || local.iter().any(|h| h.eq_ignore_ascii_case(&self.host))
    }

    /// The address to connect to, unless the transport is TCP
    pub fn websocket_url(&self) -> Option<String> {
        let scheme = match self.transport {
            Transport::WebSocket => "ws",
            Transport::SecureWebSocket => "wss",
            Transport::Tcp => return None,
        };
        Some(format!("{scheme}://{}:{}/binc", self.host, self.port))
    }
}

impl Display for DocumentUrl {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let scheme = SCHEMES.iter().find(|(_, t)| *t == self.transport);
        let scheme = scheme.map_or("", |(s, _)| s);
        let path = encode_path(&self.path);
        write!(f, "{scheme}://{}:{}/{path}", self.host, self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_write() {
        for (text, expected, websocket) in [
            (
                "binc://host/a.binc",
                "binc://host:2525/a.binc",
                Some("ws://host:2525/binc"),
            ),
            (
                "bincs://host/a/b",
                "bincs://host:443/a/b",
                Some("wss://host:443/binc"),
            ),
            (
                "BINC://[::1]:80/a",
                "binc://[::1]:80/a",
                Some("ws://[::1]:80/binc"),
            ),
            (
                "binc://[::1]",
                "binc://[::1]:2525/",
                Some("ws://[::1]:2525/binc"),
            ),
            (
                "binc+tcp://1.2.3.4:5/a%20b%c3%a9",
                "binc+tcp://1.2.3.4:5/a%20b%C3%A9",
                None,
            ),
        ] {
            let url = DocumentUrl::parse(text).unwrap();
            assert_eq!(url.to_string(), expected);
            assert_eq!(url.websocket_url().as_deref(), websocket);
            assert_eq!(DocumentUrl::parse(expected), Ok(url));
        }
        let url = DocumentUrl::parse("binc://h/a%20b%c3%a9").unwrap();
        assert_eq!(url.path, "a bé");
    }

    #[test]
    fn invalid() {
        for text in [
            "host/a",
            "http://host/a",
            "binc:///a",
            "binc://host:x/a",
            "binc://host:99999/a",
            "binc+tcp://host/a",
            "binc://h/%",
            "binc://h/%2",
            "binc://h/%zz",
            "binc://h/%é",
            "binc://h/%ff",
            "binc://h/a?b",
            "binc://user@h/a",
        ] {
            assert!(DocumentUrl::parse(text).is_err(), "{text}");
        }
    }
}
