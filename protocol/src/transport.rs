//! Connections over WebSocket and TCP, for clients and servers that use tokio

use crate::frame::{self, Decoder};
use crate::url::{DocumentUrl, Transport, WEBSOCKET_PROTOCOL};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use std::io;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::SEC_WEBSOCKET_PROTOCOL;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

type Stream = MaybeTlsStream<TcpStream>;

/// How often the server sends a ping on a WebSocket connection
pub const PING_INTERVAL: Duration = Duration::from_secs(30);
/// After this time without anything from the other side, a WebSocket connection is lost
pub const SILENCE: Duration = Duration::from_secs(75);

pub enum Received {
    Message(Vec<u8>),
    /// The other side is still there
    Ping,
}

pub enum Reader {
    WebSocket(SplitStream<WebSocketStream<Stream>>),
    Tcp(ReadHalf<Stream>, Decoder),
}

pub enum Writer {
    WebSocket(SplitSink<WebSocketStream<Stream>, Message>),
    Tcp(WriteHalf<Stream>),
}

fn io_error(e: tungstenite::Error) -> io::Error {
    match e {
        tungstenite::Error::Io(e) => e,
        e => io::Error::other(e),
    }
}

pub fn websocket_config(max_size: usize) -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(max_size))
        .max_frame_size(Some(max_size))
}

/// Use a WebSocket connection
pub fn websocket(stream: WebSocketStream<Stream>) -> (Reader, Writer) {
    let (writer, reader) = stream.split();
    (Reader::WebSocket(reader), Writer::WebSocket(writer))
}

/// Use a TCP connection
pub fn tcp(stream: TcpStream, max_size: usize) -> io::Result<(Reader, Writer)> {
    stream.set_nodelay(true)?;
    // There are no pings, so the system has to find out when the other side is gone
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(PING_INTERVAL)
        .with_interval(Duration::from_secs(10));
    socket2::SockRef::from(&stream).set_tcp_keepalive(&keepalive)?;
    let (reader, writer) = tokio::io::split(MaybeTlsStream::Plain(stream));
    let decoder = Decoder::new(max_size);
    Ok((Reader::Tcp(reader, decoder), Writer::Tcp(writer)))
}

/// Connect to the server of a document
pub async fn connect(url: &DocumentUrl) -> io::Result<(Reader, Writer)> {
    // A client gets whole documents, and has no reason to distrust the size
    let max_size = u32::MAX as usize;
    match (url.transport, url.websocket_url()) {
        (Transport::Tcp, _) | (_, None) => {
            let host = url.host.trim_matches(['[', ']']);
            tcp(TcpStream::connect((host, url.port)).await?, max_size)
        }
        (_, Some(address)) => {
            let mut request = address.into_client_request().map_err(io_error)?;
            let protocol = HeaderValue::from_static(WEBSOCKET_PROTOCOL);
            request
                .headers_mut()
                .insert(SEC_WEBSOCKET_PROTOCOL, protocol);
            let config = Some(websocket_config(max_size));
            let result = connect_async_with_config(request, config, true).await;
            Ok(websocket(result.map_err(io_error)?.0))
        }
    }
}

impl Reader {
    /// Wait for the next message. Returns `None` when the connection is closed. If this is cancelled, nothing
    /// gets lost.
    pub async fn receive(&mut self) -> io::Result<Option<Received>> {
        match self {
            Reader::WebSocket(stream) => match stream.next().await {
                Some(Ok(Message::Binary(bytes))) => Ok(Some(Received::Message(bytes.into()))),
                Some(Ok(Message::Close(_))) | None => Ok(None),
                Some(Ok(Message::Text(_))) => Err(io::Error::other("a text message")),
                Some(Ok(_)) => Ok(Some(Received::Ping)),
                Some(Err(tungstenite::Error::ConnectionClosed)) => Ok(None),
                Some(Err(e)) => Err(io_error(e)),
            },
            Reader::Tcp(stream, decoder) => loop {
                if let Some(message) = decoder.next_message()? {
                    return Ok(Some(Received::Message(message)));
                }
                if stream.read_buf(decoder.buffer()).await? == 0 {
                    return Ok(None);
                }
            },
        }
    }

    /// Whether the server sends pings, so that `SILENCE` means something
    pub fn has_pings(&self) -> bool {
        matches!(self, Reader::WebSocket(_))
    }
}

impl Writer {
    pub async fn send(&mut self, message: Vec<u8>) -> io::Result<()> {
        match self {
            Writer::WebSocket(stream) => {
                let message = Message::Binary(message.into());
                stream.send(message).await.map_err(io_error)
            }
            Writer::Tcp(stream) => {
                stream.write_all(&frame::encode(&message)).await?;
                stream.flush().await
            }
        }
    }

    /// Does nothing on a TCP connection
    pub async fn ping(&mut self) -> io::Result<()> {
        match self {
            Writer::WebSocket(stream) => {
                let ping = Message::Ping(Vec::new().into());
                stream.send(ping).await.map_err(io_error)
            }
            Writer::Tcp(_) => Ok(()),
        }
    }

    pub async fn close(&mut self) {
        let _ = match self {
            Writer::WebSocket(stream) => stream.close().await.map_err(io_error),
            Writer::Tcp(stream) => stream.shutdown().await,
        };
    }
}
