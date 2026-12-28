//! A bad connection, for tests. Those of `binc-cli` use it as well.

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Passes everything on between clients and a server, until it is told not to
pub struct Proxy {
    pub port: u16,
    /// Nothing comes back from the server
    pub is_mute: AtomicBool,
    /// Nobody can connect, and the connections end
    pub is_down: AtomicBool,
}

impl Proxy {
    pub fn start(server: std::net::SocketAddr) -> Arc<Proxy> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = Arc::new(Proxy {
            port: listener.local_addr().unwrap().port(),
            is_mute: AtomicBool::new(false),
            is_down: AtomicBool::new(false),
        });
        let result = proxy.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                if proxy.is_down.load(Ordering::Relaxed) {
                    continue;
                }
                let server = TcpStream::connect(server).unwrap();
                let streams = [
                    (client.try_clone().unwrap(), server.try_clone().unwrap()),
                    (server, client),
                ];
                for (is_answer, (from, to)) in [false, true].into_iter().zip(streams) {
                    let proxy = proxy.clone();
                    std::thread::spawn(move || proxy.pass_on(from, to, is_answer));
                }
            }
        });
        result
    }

    fn pass_on(&self, mut from: TcpStream, mut to: TcpStream, is_answer: bool) {
        from.set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        let mut buffer = [0; 4096];
        while !self.is_down.load(Ordering::Relaxed) {
            let count = match from.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    continue;
                }
                Err(_) => break,
            };
            if is_answer && self.is_mute.load(Ordering::Relaxed) {
                continue;
            }
            if to.write_all(&buffer[..count]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
        let _ = from.shutdown(Shutdown::Both);
    }
}
