//! Connections over WebSocket, for clients in a browser. The other `transport` has the same names.

use crate::url::{DocumentUrl, WEBSOCKET_PROTOCOL};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use gloo_net::websocket::futures::WebSocket;
use gloo_net::websocket::{Message, State, WebSocketError};
use std::future::poll_fn;
use std::io;
use std::time::Duration;

/// If the server doesn't answer for this time, the connection is lost
pub const SILENCE: Duration = Duration::from_secs(75);

pub enum Received {
    Message(Vec<u8>),
    /// Browsers answer pings on their own, and don't tell about them
    Ping,
}

pub struct Reader(SplitStream<WebSocket>);

pub struct Writer(SplitSink<WebSocket, Message>);

fn io_error(e: WebSocketError) -> io::Error {
    match e {
        // Browsers don't tell why, so that a page can't find out what is in a network
        WebSocketError::ConnectionError => io::Error::other("the server can't be reached"),
        WebSocketError::ConnectionClose(_) => io::Error::other("the server closed the connection"),
        e => io::Error::other(e.to_string()),
    }
}

/// Connect to the server of a document
pub async fn connect(url: &DocumentUrl) -> io::Result<(Reader, Writer)> {
    let address = url.websocket_url();
    let address = address.ok_or(io::Error::other("a browser can't use TCP"))?;
    let socket = WebSocket::open_with_protocol(&address, WEBSOCKET_PROTOCOL);
    let mut socket = socket.map_err(|e| io::Error::other(e.to_string()))?;
    // This is also ready if the connection has failed
    poll_fn(|cx| socket.poll_ready_unpin(cx))
        .await
        .map_err(io_error)?;
    if !matches!(socket.state(), State::Open) {
        return Err(io_error(WebSocketError::ConnectionError));
    }
    let (writer, reader) = socket.split();
    Ok((Reader(reader), Writer(writer)))
}

impl Reader {
    /// Wait for the next message. Returns `None` when the connection is closed. If this is cancelled, nothing
    /// gets lost.
    pub async fn receive(&mut self) -> io::Result<Option<Received>> {
        match self.0.next().await {
            Some(Ok(Message::Bytes(bytes))) => Ok(Some(Received::Message(bytes))),
            Some(Ok(Message::Text(_))) => Err(io::Error::other("a text message")),
            Some(Err(e)) => Err(io_error(e)),
            None => Ok(None),
        }
    }

    /// Whether pings from the server are noticed
    pub fn has_pings(&self) -> bool {
        false
    }
}

impl Writer {
    pub async fn send(&mut self, message: Vec<u8>) -> io::Result<()> {
        self.0.send(Message::Bytes(message)).await.map_err(io_error)
    }

    pub async fn close(&mut self) {
        let _ = self.0.close().await;
    }
}
