//! The elements in an operation on an array (SP10), which may be compressed.
//!
//! Compressed elements are in blocks that don't depend on each other, so that all processor cores can work on
//! them. A block is a frame of Zstandard (RFC 8878).

use crate::array::{Array, ElementType};
use crate::error::InvalidOperation;
use crate::readwrite::{ReadExt, WriteExt};
use std::borrow::Cow;
use std::fmt::{Debug, Formatter};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The number of elements in every block, except for the last one
pub const BLOCK: usize = 1 << 18;

/// The largest window that a frame may ask for, which every decoder of Zstandard should support
const MAX_WINDOW_LOG: u32 = 23;

/// How many blocks are in memory at the same time, when they are not all needed
const BATCH: usize = 32;

type Result<T> = std::result::Result<T, InvalidOperation>;

fn invalid<T>(reason: &'static str) -> Result<T> {
    Err(InvalidOperation::Array(reason))
}

const WRONG_COUNT: &str = "the number of elements doesn't match the size";
const DAMAGED: &str = "the elements can't be decompressed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compression {
    None,
    Zstd,
    /// The differences to an earlier element, with the first bytes of all of them, then the second ones, and so on
    Differences,
}

impl Compression {
    pub fn number(self) -> u64 {
        match self {
            Compression::None => 0,
            Compression::Zstd => 1,
            Compression::Differences => 2,
        }
    }

    pub fn from_number(number: u64) -> Option<Compression> {
        match number {
            0 => Some(Compression::None),
            1 => Some(Compression::Zstd),
            2 => Some(Compression::Differences),
            _ => None,
        }
    }
}

/// The elements in an operation as they are in the file
#[derive(Clone, PartialEq, Eq)]
pub struct Data {
    pub(crate) compression: Compression,
    pub(crate) bytes: Arc<[u8]>,
}

impl Debug for Data {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Data({:?}, {} bytes)",
            self.compression,
            self.bytes.len()
        )
    }
}

/// Elements that were unpacked. All parts have the same size, except for the last one.
pub(crate) struct Elements<'a>(Vec<Cow<'a, [u8]>>);

impl Elements<'_> {
    /// Call a function with the pieces of a range
    pub fn read(&self, from: usize, length: usize, mut f: impl FnMut(&[u8])) {
        let (mut from, end) = (from, from + length);
        while from < end {
            let part = self.0[0].len();
            let start = from % part;
            let count = (part - start).min(end - from);
            f(&self.0[from / part][start..start + count]);
            from += count;
        }
    }
}

impl Data {
    /// Compress the elements of an array if that makes them smaller
    pub fn pack(array: &Array) -> Data {
        let raw = |bytes: Vec<u8>| Data {
            compression: Compression::None,
            bytes: bytes.into(),
        };
        if array.is_zero() {
            return raw(vec![]);
        }
        let width = array.element().size();
        let count = array.byte_length() / width;
        let block = |index: usize| {
            let start = index * BLOCK;
            array.bytes_at(start * width, BLOCK.min(count - start) * width)
        };
        let blocks = count.div_ceil(BLOCK);
        // In an image, the element before in the same channel, and in a table, the one in the row before
        let distance = match array.size() {
            [_] => 1,
            size => size[size.len() - 1],
        };
        // What is best for one block is most likely best for all
        let sample = block(blocks / 2);
        let plain = compress(&sample);
        let differences = compress(&split(&sample, width, distance));
        let is_plain = plain.len() <= differences.len();
        let first = if is_plain { plain } else { differences };

        let packed = match blocks {
            1 => vec![first],
            _ => in_parallel(blocks, |index| match is_plain {
                true => compress(&block(index)),
                false => compress(&split(&block(index), width, distance)),
            }),
        };
        let mut bytes = vec![];
        let result = (|| {
            if !is_plain {
                bytes.write_length(distance)?;
            }
            packed.iter().try_for_each(|b| bytes.write_bytes(b))
        })();
        result.expect("writing to memory doesn't fail");
        if bytes.len() >= array.byte_length() {
            return raw(array.to_bytes());
        }
        Data {
            compression: match is_plain {
                true => Compression::Zstd,
                false => Compression::Differences,
            },
            bytes: bytes.into(),
        }
    }

    /// The size in the file
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Whether there is no data, which means that all elements are zero
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty() && self.compression == Compression::None
    }

    /// The elements, or `None` if they are all zero. Fails if they don't have exactly the expected number of bytes.
    pub(crate) fn unpack(
        &self,
        element: ElementType,
        length: usize,
    ) -> Result<Option<Elements<'_>>> {
        if self.is_empty() {
            return Ok(None);
        }
        let mut parts = vec![];
        self.unpack_with(element, length, |part| parts.push(part))?;
        Ok(Some(Elements(parts)))
    }

    /// Like `unpack`, but calls a function with one part after the other, so that they are not all in memory at
    /// the same time. It isn't called if all elements are zero.
    pub(crate) fn unpack_with<'a>(
        &'a self,
        element: ElementType,
        length: usize,
        mut f: impl FnMut(Cow<'a, [u8]>),
    ) -> Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let mut r = &self.bytes[..];
        let malformed = |_| InvalidOperation::Array(DAMAGED);
        let distance = match self.compression {
            Compression::None => {
                if r.len() != length {
                    return invalid(WRONG_COUNT);
                }
                f(Cow::Borrowed(r));
                return Ok(());
            }
            Compression::Zstd => None,
            Compression::Differences => match r.read_varint().map_err(malformed)? {
                0 => return invalid("an element can't be the difference to itself"),
                distance => Some(distance.min(BLOCK as u64) as usize),
            },
        };

        let width = element.size();
        let size = BLOCK * width;
        let mut frames: Vec<&[u8]> = vec![];
        let mut rest = length;
        while !r.is_empty() {
            let length = r.read_length().map_err(malformed)?;
            let Some((frame, after)) = r.split_at_checked(length) else {
                return invalid(DAMAGED);
            };
            if rest == 0 {
                return invalid(WRONG_COUNT);
            }
            rest -= size.min(rest);
            frames.push(frame);
            r = after;
        }
        if rest > 0 {
            return invalid(WRONG_COUNT);
        }
        for (batch, frames) in frames.chunks(BATCH).enumerate() {
            let blocks = in_parallel(frames.len(), |index| {
                let start = (batch * BATCH + index) * size;
                let bytes = decompress(frames[index], size.min(length - start))?;
                Ok(match distance {
                    Some(distance) => join(&bytes, width, distance),
                    None => bytes,
                })
            });
            for block in blocks {
                f(Cow::Owned(block?));
            }
        }
        Ok(())
    }
}

/// Call a function with every index, on several processor cores if there are any
fn in_parallel<R: Send>(count: usize, f: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut results = vec![];
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                return results;
            }
            results.push((index, f(index)));
        }
    };
    let threads = match count {
        0 | 1 => 1,
        _ => std::thread::available_parallelism().map_or(1, |n| n.get().min(count)),
    };
    let mut results = std::thread::scope(|scope| {
        // Without threads, such as in a browser, this one does everything
        let start = |_| std::thread::Builder::new().spawn_scoped(scope, work).ok();
        let others: Vec<_> = (1..threads).map_while(start).collect();
        let mut results = work();
        for other in others {
            match other.join() {
                Ok(more) => results.extend(more),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        results
    });
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Call a function with the size of an element as a constant, which makes it much faster
macro_rules! for_width {
    ($function:ident, $width:expr, $($argument:expr),*) => {
        match $width {
            1 => $function::<1>($($argument),*),
            2 => $function::<2>($($argument),*),
            3 => $function::<3>($($argument),*),
            4 => $function::<4>($($argument),*),
            _ => $function::<8>($($argument),*),
        }
    };
}

/// Replace each element by the difference to the one at some distance before it, and sort the bytes by their
/// position in the elements. Neighbours are often similar, so many bytes become zero.
fn split(bytes: &[u8], width: usize, distance: usize) -> Vec<u8> {
    for_width!(split_elements, width, bytes, distance)
}

fn join(bytes: &[u8], width: usize, distance: usize) -> Vec<u8> {
    for_width!(join_elements, width, bytes, distance)
}

fn read_element<const W: usize>(bytes: &[u8; W]) -> u64 {
    bytes.iter().fold(0, |n, b| (n << 8) | u64::from(*b))
}

fn split_elements<const W: usize>(bytes: &[u8], distance: usize) -> Vec<u8> {
    let (elements, _) = bytes.as_chunks::<W>();
    let mut result = vec![0; bytes.len()];
    for (byte, plane) in result.chunks_exact_mut(elements.len()).enumerate() {
        let shift = 8 * (W - 1 - byte);
        let first = distance.min(elements.len());
        for (out, element) in plane.iter_mut().zip(&elements[..first]) {
            *out = element[byte];
        }
        let pairs = elements[first..].iter().zip(elements);
        for (out, (element, before)) in plane[first..].iter_mut().zip(pairs) {
            let difference = read_element(element).wrapping_sub(read_element(before));
            *out = (difference >> shift) as u8;
        }
    }
    result
}

fn join_elements<const W: usize>(bytes: &[u8], distance: usize) -> Vec<u8> {
    let count = bytes.len() / W;
    let planes: [&[u8]; W] = std::array::from_fn(|byte| &bytes[byte * count..(byte + 1) * count]);
    let mut result = vec![0; bytes.len()];
    let (elements, _) = result.as_chunks_mut::<W>();
    for i in 0..count {
        let mut element = planes.iter().fold(0, |n, p| (n << 8) | u64::from(p[i]));
        if i >= distance {
            element = element.wrapping_add(read_element(&elements[i - distance]));
        }
        elements[i] = std::array::from_fn(|byte| (element >> (8 * (W - 1 - byte))) as u8);
    }
    result
}

/// Check what the decoders treat differently: there is one frame that isn't skipped, it has no dictionary, its
/// window is not too large, and if it tells the size, that is right
fn check_header(frame: &[u8], length: usize) -> Result<()> {
    let damaged = InvalidOperation::Array(DAMAGED);
    let Some(([0x28, 0xb5, 0x2f, 0xfd, descriptor], rest)) = frame.split_first_chunk::<5>() else {
        return Err(damaged);
    };
    let is_single_segment = descriptor & 0x20 != 0;
    let has_dictionary = descriptor & 3 != 0;
    let has_reserved_bit = descriptor & 8 != 0;
    if has_dictionary || has_reserved_bit {
        return Err(damaged);
    }
    let rest = match (is_single_segment, rest.split_first()) {
        (true, _) => rest,
        // Exponent and mantissa of the window
        (false, Some((window, rest))) if u32::from(*window) <= (MAX_WINDOW_LOG - 10) << 3 => rest,
        _ => return Err(damaged),
    };
    let (bytes, offset) = match (descriptor >> 6, is_single_segment) {
        (0, false) => return Ok(()),
        (0, true) => (1, 0),
        (1, _) => (2, 256),
        (2, _) => (4, 0),
        _ => (8, 0),
    };
    let size = rest.get(..bytes).ok_or(damaged)?;
    let size = size.iter().rev().fold(0, |n, b| (n << 8) | u64::from(*b));
    match size.checked_add(offset) == Some(length as u64) {
        true => Ok(()),
        false => invalid(WRONG_COUNT),
    }
}

/// Decompress a block, which has to have exactly this many bytes
fn decompress(frame: &[u8], length: usize) -> Result<Vec<u8>> {
    check_header(frame, length)?;
    zstd_library::decompress(frame, length)
}

fn compress(bytes: &[u8]) -> Vec<u8> {
    zstd_library::compress(bytes)
}

#[cfg(target_arch = "wasm32")]
use zstd_in_rust as zstd_library;

#[cfg(not(target_arch = "wasm32"))]
mod zstd_library {
    use super::*;
    use std::cell::RefCell;
    use zstd::bulk::{Compressor, Decompressor};
    use zstd::zstd_safe::find_frame_compressed_size;

    // They have large buffers, which would take longer to create than a small block to compress
    thread_local! {
        static COMPRESSOR: RefCell<Compressor<'static>> =
            RefCell::new(Compressor::new(1).expect("1 is a valid level"));
        static DECOMPRESSOR: RefCell<Decompressor<'static>> =
            RefCell::new(Decompressor::new().expect("there is enough memory"));
    }

    pub fn compress(bytes: &[u8]) -> Vec<u8> {
        let result = COMPRESSOR.with_borrow_mut(|c| c.compress(bytes));
        result.expect("the output has enough room")
    }

    pub fn decompress(frame: &[u8], length: usize) -> Result<Vec<u8>> {
        if find_frame_compressed_size(frame) != Ok(frame.len()) {
            return invalid(DAMAGED);
        }
        // The length is at most that of a block
        let result = DECOMPRESSOR.with_borrow_mut(|d| d.decompress(frame, length));
        match result {
            Ok(bytes) if bytes.len() == length => Ok(bytes),
            Ok(_) => invalid(WRONG_COUNT),
            Err(_) => invalid(DAMAGED),
        }
    }
}

/// Slower than the library in C, but that one is hard to build for web pages
#[cfg(any(test, target_arch = "wasm32"))]
mod zstd_in_rust {
    use super::*;
    use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    pub fn compress(bytes: &[u8]) -> Vec<u8> {
        compress_to_vec(bytes, CompressionLevel::Fastest)
    }

    pub fn decompress(mut frame: &[u8], length: usize) -> Result<Vec<u8>> {
        let mut decoder = FrameDecoder::new();
        let damaged = InvalidOperation::Array(DAMAGED);
        if decoder.reset(&mut frame).is_err() {
            return Err(damaged);
        }
        let mut bytes = vec![];
        while !decoder.is_finished() {
            let one = BlockDecodingStrategy::UptoBlocks(1);
            if decoder.decode_blocks(&mut frame, one).is_err() {
                return Err(damaged);
            }
            bytes.extend(decoder.collect().unwrap_or_default());
            if bytes.len() > length {
                return invalid(WRONG_COUNT);
            }
        }
        let checksum = decoder.get_checksum_from_data();
        if !frame.is_empty()
            || checksum.is_some_and(|c| Some(c) != decoder.get_calculated_checksum())
        {
            return Err(damaged);
        }
        match bytes.len() == length {
            true => Ok(bytes),
            false => invalid(WRONG_COUNT),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(data: &Data, element: ElementType, length: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![];
        data.unpack_with(element, length, |part| bytes.extend_from_slice(&part))?;
        Ok(bytes)
    }

    /// Similar to a picture or a sound: neighbours are similar, with some noise
    fn wave(count: usize, width: usize) -> Vec<u8> {
        let element = |i: usize| {
            let noise = (i * 7919 % 13) as f64;
            let value = ((i as f64 / 50.0).sin() * 100.0 + noise) as i64;
            (value << (8 * (width - 1))).to_be_bytes()[8 - width..].to_vec()
        };
        (0..count).flat_map(element).collect()
    }

    #[test]
    fn blocks_of_all_types() {
        for element in [
            ElementType::U8,
            ElementType::I16,
            ElementType::I24,
            ElementType::F32,
            ElementType::F64,
        ] {
            for count in [5, 1000, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK + 7] {
                let bytes = wave(count, element.size());
                let array = Array::from_bytes(element, &[count], &bytes).unwrap();
                let data = Data::pack(&array);
                assert!(count == 5 || data.len() < bytes.len());
                assert!(unpack(&data, element, bytes.len()).unwrap() == bytes);
                assert!(unpack(&data, element, bytes.len() + element.size()).is_err());
                assert!(unpack(&data, element, bytes.len() - element.size()).is_err());
            }
        }
    }

    #[test]
    fn differences_are_reversible() {
        for width in [1, 2, 3, 4, 8] {
            let bytes: Vec<u8> = (0..width * 50).map(|n| (n * n * 31) as u8).collect();
            for distance in [1, 2, 4, 49, 50, 51, BLOCK] {
                let differences = split(&bytes, width, distance);
                assert_eq!(join(&differences, width, distance), bytes);
            }
        }
        // 256, 258, and 255 as big-endian numbers with 16 bits
        assert_eq!(split(&[1, 0, 1, 2, 0, 255], 2, 1), [1, 0, 255, 0, 2, 253]);
    }

    fn data(compression: Compression, bytes: Vec<u8>) -> Data {
        let bytes = bytes.into();
        Data { compression, bytes }
    }

    fn block(frame: &[u8]) -> Vec<u8> {
        let mut bytes = vec![];
        bytes.write_bytes(frame).unwrap();
        bytes
    }

    #[test]
    fn data_has_to_match() {
        let array = Array::new(&[1000], &[5u8; 1000]).unwrap();
        let packed = Data::pack(&array);
        assert!(packed.compression == Compression::Zstd && packed.len() < 50);
        let frame = compress(&[5; 1000]);
        let check = |bytes: Vec<u8>, length| {
            unpack(&data(Compression::Zstd, bytes), ElementType::U8, length).is_ok()
        };
        assert!(check(block(&frame), 1000));
        assert!(!check(block(&frame), 999) && !check(block(&frame), 1001));
        assert!(!check(block(&frame[..frame.len() - 1]), 1000));
        assert!(!check(block(&[&frame[..], &[0]].concat()), 1000));
        assert!(!check(block(&[&frame[..], &frame].concat()), 2000));
        assert!(!check([block(&frame), block(&frame)].concat(), 2000));
        assert!(!check([block(&frame), vec![0]].concat(), 1000));
        assert!(!check(vec![], 1000));
        // No blocks for no elements
        assert!(check(vec![], 0));
        assert!(!check(block(&compress(&[])), 0));
        let zero = data(Compression::Differences, [vec![0], block(&frame)].concat());
        assert!(unpack(&zero, ElementType::U8, 1000).is_err());

        let small = Array::new(&[3], &[1u8, 2, 3]).unwrap();
        assert_eq!(Data::pack(&small).compression, Compression::None);
        assert!(Data::pack(&Array::zeros(ElementType::U8, &[100]).unwrap()).is_empty());
    }

    /// What the decoder in web pages makes of damaged data, compared with the other one
    #[test]
    fn both_libraries_agree() {
        let bytes = wave(3000, 1);
        let with_checksum = zstd_in_rust::compress(&bytes);
        for frame in [compress(&bytes), with_checksum] {
            assert!(decompress(&frame, 3000).unwrap() == bytes);
            assert!(zstd_in_rust::decompress(&frame, 3000).unwrap() == bytes);
            for position in 0..frame.len() {
                for change in [1, 0x10, 0x80, 0xff] {
                    let mut damaged = frame.clone();
                    damaged[position] ^= change;
                    if check_header(&damaged, 3000).is_err() {
                        continue;
                    }
                    let one = zstd_library::decompress(&damaged, 3000).ok();
                    let other = zstd_in_rust::decompress(&damaged, 3000).ok();
                    // The one in Rust overlooks a few mistakes that don't change the content
                    let is_lenient = one.is_none() && other.as_ref() == Some(&bytes);
                    assert!(one == other || is_lenient, "byte {position} ^ {change}");
                }
            }
        }
    }
}
