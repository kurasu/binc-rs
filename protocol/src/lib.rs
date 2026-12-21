//! The live sync protocol: any number of clients edit the same documents through a server. It is specified
//! in `docs/spec-proposals/live-sync-protocol.md`.
//!
//! Except for the optional `transport`, nothing here does any I/O. [`client::Client`] and [`server::Server`] take the messages that arrived, and
//! return those to send. That makes it possible to test them with a simulated network, and to use them
//! with threads, async code, or in a browser.

pub mod client;
pub mod frame;
pub mod message;
pub mod server;
#[cfg(all(feature = "transport", not(target_arch = "wasm32")))]
pub mod transport;
pub mod url;
