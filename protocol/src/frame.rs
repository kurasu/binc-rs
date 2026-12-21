//! Messages on a TCP connection, each of which is preceded by its size

use binc::readwrite::{ReadExt, WriteExt};
use std::io;

/// Returns what to send for a message
pub fn encode(message: &[u8]) -> Vec<u8> {
    let mut bytes = vec![];
    bytes
        .write_bytes(message)
        .expect("writing to memory can't fail");
    bytes
}

/// Puts messages together from bytes that arrive in any number of parts
pub struct Decoder {
    buffer: Vec<u8>,
    max_size: usize,
}

impl Decoder {
    pub fn new(max_size: usize) -> Decoder {
        let buffer = vec![];
        Decoder { buffer, max_size }
    }

    /// Where to add the bytes that arrived
    pub fn buffer(&mut self) -> &mut Vec<u8> {
        &mut self.buffer
    }

    /// The next message, or `None` if more bytes are needed
    pub fn next_message(&mut self) -> io::Result<Option<Vec<u8>>> {
        let rest = &mut self.buffer.as_slice();
        let size = match rest.read_length() {
            Ok(size) => size,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        };
        if size > self.max_size {
            let text = "the message is too large";
            return Err(io::Error::new(io::ErrorKind::InvalidData, text));
        }
        if rest.len() < size {
            return Ok(None);
        }
        let message = rest[..size].to_vec();
        let used = self.buffer.len() - (rest.len() - size);
        self.buffer.drain(..used);
        Ok(Some(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_arrive_in_parts() {
        let messages = [vec![], vec![1], vec![2; 200], vec![3; 70_000]];
        let bytes: Vec<u8> = messages.iter().flat_map(|m| encode(m)).collect();
        for part in [1, 7, 1000, bytes.len()] {
            let mut decoder = Decoder::new(70_000);
            let mut received = vec![];
            for part in bytes.chunks(part) {
                decoder.buffer().extend(part);
                while let Some(message) = decoder.next_message().unwrap() {
                    received.push(message);
                }
            }
            assert_eq!(received, messages);
            assert!(decoder.buffer().is_empty());
        }
    }

    #[test]
    fn too_large() {
        let mut decoder = Decoder::new(10);
        decoder.buffer().extend(&encode(&[0; 11])[..1]);
        assert!(decoder.next_message().is_err());
    }
}
