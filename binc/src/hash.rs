//! The hash of a document (SP12).
//!
//! A `Checkpoint` in the journal starts a new piece, and has the hash of the piece before it. So the hash of the
//! last piece stands for everything before it as well, and a long history doesn't make it slower.

use crate::journal::{Hash, Journal};
use crate::operation::Operation;
use std::convert::Infallible;
use std::ops::Range;

/// Operations are collected up to this size, and then hashed together, on several cores if there are enough
const BUFFER: usize = 1 << 24;
/// It is worth using several processor cores for this many bytes at the start of a piece. In the middle it takes more,
/// because BLAKE3 can only divide them at certain positions. Below that, one core is several times faster.
#[cfg(not(target_arch = "wasm32"))]
const LARGE_AT_START: usize = 1 << 18;
#[cfg(not(target_arch = "wasm32"))]
const LARGE: usize = 1 << 21;

/// The hash after some operations, which can go on with those after them
#[derive(Debug, Clone, Default)]
pub struct RunningHash {
    hasher: blake3::Hasher,
    length: usize,
}

impl RunningHash {
    /// At the start of a file
    pub(crate) fn new() -> RunningHash {
        let mut header = vec![];
        Journal::new()
            .write(&mut header)
            .expect("writing to memory can't fail");
        let mut hash = RunningHash::default();
        hash.update(&header);
        hash
    }

    pub fn value(&self) -> Hash {
        self.hasher.finalize().into()
    }

    /// The number of bytes since the last checkpoint. It is time for a new one after `Journal::CHECKPOINT_DISTANCE`.
    pub fn piece_length(&self) -> usize {
        self.length
    }

    /// Go on with the next operations of a journal
    pub fn add(&mut self, journal: &Journal, mut range: Range<usize>) {
        if let Some(checkpoint) = journal.last_checkpoint(range.end)
            && checkpoint >= range.start
        {
            // Nothing before it matters any more
            *self = RunningHash::default();
            range.start = checkpoint;
        }
        let mut buffer = vec![];
        let Ok(()) = journal.for_each_encoded(range, |bytes| {
            if buffer.len() + bytes.len() > BUFFER {
                self.update(&buffer);
                buffer.clear();
            }
            if bytes.len() > BUFFER {
                self.update(bytes);
            } else {
                buffer.extend(bytes);
            }
            Ok::<_, Infallible>(())
        });
        self.update(&buffer);
    }

    fn update(&mut self, bytes: &[u8]) {
        #[cfg(not(target_arch = "wasm32"))]
        let large = match self.length {
            0 => LARGE_AT_START,
            _ => LARGE,
        };
        self.length += bytes.len();
        #[cfg(not(target_arch = "wasm32"))]
        if bytes.len() >= large {
            self.hasher.update_rayon(bytes);
            return;
        }
        self.hasher.update(bytes);
    }
}

/// Whether an operation starts a new piece
pub(crate) fn is_checkpoint(operation: &Operation) -> bool {
    matches!(operation, Operation::Checkpoint { .. })
}
