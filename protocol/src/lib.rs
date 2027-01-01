//! The live sync protocol: any number of clients edit the same documents through a server. It is specified
//! in `docs/spec-proposals/live-sync-protocol.md`.
//!
//! Except for the optional `transport` and `directory`, nothing here does any I/O. [`client::Client`] and [`server::Server`] take the messages that arrived, and
//! return those to send. That makes it possible to test them with a simulated network, and to use them
//! with threads, async code, or in a browser.

pub mod client;
#[cfg(not(target_arch = "wasm32"))]
pub mod directory;
mod follow;
pub mod frame;
pub mod message;
pub mod moves;
pub mod people;
pub mod rights;
pub mod server;
#[cfg(feature = "transport")]
#[cfg_attr(target_arch = "wasm32", path = "transport_web.rs")]
pub mod transport;
pub mod url;
