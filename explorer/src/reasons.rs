//! Why a server can't be reached, in words. The library only has the texts of the system and of other libraries.

use binc_repo::{DocumentUrl, Error};

/// Parts of those texts in small letters, and what they mean. `{}` is the name of the server. The first one that fits
/// counts.
const REASONS: [(&[&str], &str); 13] = [
    (
        &["connection refused", "actively refused"],
        "No program answers at {}. Maybe the server isn't running, or the address has another number after the colon.",
    ),
    (
        &[
            "lookup address",
            "name or service",
            "no such host",
            "name resolution",
        ],
        "There is no computer with the name {}, or this one isn't connected to the internet.",
    ),
    (
        &[
            "unreachable",
            "no route to host",
            "host is down",
            "network is down",
        ],
        "There is no way to {} from here. Maybe this computer isn't connected to the right network.",
    ),
    (
        &["timed out", "doesn't answer", "is stuck", "is silent"],
        "{} doesn't answer. Maybe it is switched off, or a firewall is in between.",
    ),
    (
        &["certificate expired", "certificate: expired"],
        "The certificate of {} has expired, so nobody can be sure that it is the right server. Whoever runs it has to \
         renew it.",
    ),
    (
        &["not valid for name", "notvalidforname"],
        "The certificate of {} is for another name, so nobody can be sure that it is the right server.",
    ),
    (
        &["certificate"],
        "This computer doesn't trust the certificate of {}, so nobody can be sure that it is the right server.",
    ),
    (
        &["tls", "corrupt message"],
        "{} can't be reached with encryption. Maybe it only works with an address that starts with binc://, where others \
         on the way can read everything.",
    ),
    (
        &["http error: 502", "http error: 503", "http error: 504"],
        "There is a web server at {}, but the binc server behind it doesn't answer.",
    ),
    (
        &["http error: 401", "http error: 403"],
        "{} doesn't let this program in.",
    ),
    (
        &["http error", "httparse", "handshake", "protocol error"],
        "There is a server at {}, but not one for binc documents. Maybe something is missing in the address.",
    ),
    (
        &["server closed the connection"],
        "{} has closed the connection. Maybe it is starting again, or it isn't a server for binc documents.",
    ),
    (
        &[
            "reset",
            "broken pipe",
            "aborted",
            "eof",
            "connection closed",
            "without closing",
        ],
        "The connection to {} broke.",
    ),
];

/// Why there is no connection to the server at this address, as a sentence. What nobody has thought of stays as it is.
pub fn in_words(address: &str, reason: &str) -> String {
    let host = match DocumentUrl::parse(address) {
        Ok(url) => url.host,
        Err(_) => address.to_string(),
    };
    let small = reason.to_lowercase();
    let known = REASONS
        .iter()
        .find(|(parts, _)| parts.iter().any(|part| small.contains(part)));
    match known {
        Some((_, text)) => text.replace("{}", &host),
        None => format!(
            "There is no connection to {host}: {}.",
            reason.trim_end_matches('.')
        ),
    }
}

/// The same for anything that went wrong with something at this address
pub fn of_error(address: &str, error: &Error) -> String {
    match error {
        Error::NoConnection(reason) => in_words(address, reason),
        error => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use binc_repo::Repo;
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener};
    use std::time::Duration;

    /// The address of something that isn't a binc server
    fn server(says: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 2000]);
            let _ = stream.write_all(says.as_bytes());
            let _ = stream.shutdown(Shutdown::Write);
            std::thread::sleep(Duration::from_millis(50));
        });
        address
    }

    /// What the system and the libraries really say
    #[test]
    fn real_reasons() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let free = listener.local_addr().unwrap().to_string();
        drop(listener);
        let gone = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        let broken = "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n";
        for (address, expected) in [
            (format!("binc://{free}"), "No program answers at 127.0.0.1."),
            (format!("binc+tcp://{free}"), "No program answers at"),
            (format!("binc://{}", server(gone)), "not one for binc"),
            (
                format!("binc://{}", server(broken)),
                "the binc server behind it",
            ),
            (
                format!("binc://{}", server("SSH-2.0\r\n")),
                "not one for binc",
            ),
            (
                format!("bincs://{}", server("SSH-2.0\r\n")),
                "with encryption",
            ),
            (format!("bincs://{}", server("")), "with encryption"),
            (
                format!("binc+tcp://{}", server("")),
                "has closed the connection",
            ),
        ] {
            let error = Repo::new().list(&format!("{address}/")).unwrap_err();
            let text = of_error(&address, &error);
            assert!(text.contains(expected), "{address}: {error} is {text}");
        }
    }

    #[test]
    fn other_reasons() {
        for (reason, expected) in [
            (
                "failed to lookup address information: nodename nor servname provided, or not known",
                "There is no computer with the name example.com",
            ),
            ("invalid peer certificate: UnknownIssuer", "doesn't trust"),
            ("invalid peer certificate: Expired", "has expired"),
            (
                "invalid peer certificate: certificate expired: verification time 1",
                "has expired",
            ),
            (
                "invalid peer certificate: certificate not valid for name \"example.com\"",
                "for another name",
            ),
            ("the server doesn't answer", "example.com doesn't answer"),
            ("No route to host (os error 65)", "There is no way to"),
            ("Connection reset by peer (os error 54)", "broke"),
            (
                "something new",
                "There is no connection to example.com: something new.",
            ),
        ] {
            let text = in_words("bincs://example.com/a.binc", reason);
            assert!(text.contains(expected), "{reason} is {text}");
        }
    }
}
