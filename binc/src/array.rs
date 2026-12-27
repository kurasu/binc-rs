//! Arrays with any number of dimensions (SP10).

use crate::error::InvalidOperation;
pub use crate::packed::Data;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Debug, Display, Formatter};
use std::sync::Arc;

/// The largest number of bytes in an array, and also the largest size of a dimension. This is a limit of the
/// format. What a program can handle is less, see `InvalidOperation::TooLarge`.
pub const MAX_ARRAY_SIZE: u64 = i64::MAX as u64;
pub const MAX_DIMENSIONS: usize = 8;

/// An edit in the middle of the last dimensions touches a piece of the array for every row. With more than this,
/// it would take minutes.
const MAX_PIECES: usize = 1 << 30;

type Result<T> = std::result::Result<T, InvalidOperation>;

fn invalid<T>(reason: &'static str) -> Result<T> {
    Err(InvalidOperation::Array(reason))
}

macro_rules! element_types {
    ($($variant:ident $number:literal $size:literal $name:literal,)*) => {
        /// The type of the elements of an array
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ElementType {
            $($variant,)*
        }

        impl ElementType {
            /// The number in files, which is the id of the operation that sets a single value of this type
            pub fn number(self) -> u64 {
                match self {
                    $(ElementType::$variant => $number,)*
                }
            }

            pub fn from_number(number: u64) -> Option<ElementType> {
                match number {
                    $($number => Some(ElementType::$variant),)*
                    _ => None,
                }
            }

            /// The size of an element in bytes
            pub fn size(self) -> usize {
                match self {
                    $(ElementType::$variant => $size,)*
                }
            }

            pub fn name(self) -> &'static str {
                match self {
                    $(ElementType::$variant => $name,)*
                }
            }
        }
    };
}

element_types! {
    Bool 8 1 "bool",
    U8 67 1 "u8",
    U16 68 2 "u16",
    U24 69 3 "u24",
    U32 70 4 "u32",
    U64 71 8 "u64",
    I8 72 1 "i8",
    I16 73 2 "i16",
    I24 74 3 "i24",
    I32 75 4 "i32",
    I64 76 8 "i64",
    F16 77 2 "f16",
    F32 78 4 "f32",
    F64 79 8 "f64",
}

/// A type of Rust that can be in an array. There is none for `ElementType::F16` and `U24`, so use the bytes of those.
pub trait Element: Copy {
    const TYPE: ElementType;
    fn write(self, bytes: &mut Vec<u8>);
    /// `bytes` has the size of one element
    fn read(bytes: &[u8]) -> Self;
}

macro_rules! elements {
    ($($type:ty => $variant:ident),*) => {
        $(impl Element for $type {
            const TYPE: ElementType = ElementType::$variant;

            fn write(self, bytes: &mut Vec<u8>) {
                bytes.extend(self.to_be_bytes());
            }

            fn read(bytes: &[u8]) -> Self {
                <$type>::from_be_bytes(bytes.try_into().expect("the size of one element"))
            }
        })*
    };
}

elements!(u8 => U8, u16 => U16, u32 => U32, u64 => U64, i8 => I8, i16 => I16, i32 => I32, i64 => I64,
    f32 => F32, f64 => F64);

/// A signed integer with 24 bits, big-endian
impl Element for [u8; 3] {
    const TYPE: ElementType = ElementType::I24;

    fn write(self, bytes: &mut Vec<u8>) {
        bytes.extend(self);
    }

    fn read(bytes: &[u8]) -> Self {
        bytes.try_into().expect("the size of one element")
    }
}

impl Element for bool {
    const TYPE: ElementType = ElementType::Bool;

    fn write(self, bytes: &mut Vec<u8>) {
        bytes.push(self.into());
    }

    fn read(bytes: &[u8]) -> Self {
        bytes[0] != 0
    }
}

/// The number of bytes in an array with these dimensions. Fails if there can't be such an array.
pub(crate) fn byte_length(element: ElementType, size: &[usize]) -> Result<usize> {
    if size.is_empty() || size.len() > MAX_DIMENSIONS {
        return invalid("an array has 1 to 8 dimensions");
    }
    let limit = |n: &u64| *n <= MAX_ARRAY_SIZE;
    let mut length = Some(element.size() as u64);
    for n in size {
        let n = Some(*n as u64).filter(limit);
        let n = n.ok_or(InvalidOperation::Array(LARGER_THAN_FORMAT))?;
        length = length.and_then(|l| l.checked_mul(n)).filter(limit);
    }
    if size.contains(&0) {
        return Ok(0);
    }
    let length = length.ok_or(InvalidOperation::Array(LARGER_THAN_FORMAT))?;
    // Only on computers with 32 bits
    usize::try_from(length).map_err(|_| InvalidOperation::TooLarge)
}

const LARGER_THAN_FORMAT: &str = "an array can't have 2^63 bytes or more";

/// Whether a range is in so many pieces that this program gives up. Without elements, there are none.
fn check_pieces(sizes: &[usize]) -> Result<()> {
    let pieces = sizes
        .iter()
        .try_fold(1usize, |n, size| n.checked_mul(*size));
    match pieces {
        Some(pieces) if pieces <= MAX_PIECES => Ok(()),
        _ => Err(InvalidOperation::TooLarge),
    }
}

const CHUNK: usize = 1 << 16;

/// Bytes in chunks that are shared between copies until they are changed. A document is often copied, for
/// views and for undoing failed transactions, and an edit must not copy a whole image each time.
#[derive(Clone, Default)]
struct Chunks {
    /// Missing ones are zero. All have the size `CHUNK`, except that the last one ends at `length`.
    chunks: BTreeMap<usize, Arc<Vec<u8>>>,
    length: usize,
}

impl Chunks {
    fn zeros(length: usize) -> Chunks {
        Chunks {
            chunks: BTreeMap::new(),
            length,
        }
    }

    /// Call a function with each part of a range: the index of the chunk, and the range in it
    fn parts(from: usize, length: usize, mut f: impl FnMut(usize, std::ops::Range<usize>)) {
        let (mut position, end) = (from, from + length);
        while position < end {
            let start = position % CHUNK;
            let count = (CHUNK - start).min(end - position);
            f(position / CHUNK, start..start + count);
            position += count;
        }
    }

    fn read(&self, from: usize, length: usize, out: &mut Vec<u8>) {
        Self::parts(from, length, |index, range| match self.chunks.get(&index) {
            Some(chunk) => out.extend(&chunk[range]),
            None => out.resize(out.len() + range.len(), 0),
        });
    }

    fn write(&mut self, from: usize, mut bytes: &[u8]) {
        let total = self.length;
        Self::parts(from, bytes.len(), |index, range| {
            let (now, later) = bytes.split_at(range.len());
            bytes = later;
            if !self.chunks.contains_key(&index) && is_zero(now) {
                return;
            }
            let size = CHUNK.min(total - index * CHUNK);
            let chunk = self.chunks.entry(index);
            let chunk = chunk.or_insert_with(|| Arc::new(vec![0; size]));
            Arc::make_mut(chunk)[range].copy_from_slice(now);
        });
    }

    fn fill_zero(&mut self, from: usize, length: usize) {
        if length == 0 {
            return;
        }
        let end = from + length;
        // Only those that exist, because there can be a lot more
        for (index, chunk) in self.chunks.range_mut(from / CHUNK..=(end - 1) / CHUNK) {
            let start = index * CHUNK;
            let range = from.max(start) - start..end.min(start + CHUNK) - start;
            Arc::make_mut(chunk)[range].fill(0);
        }
    }

    /// Cut off the end, or add zeros
    fn resize(&mut self, length: usize) {
        let old_end = self.length.div_ceil(CHUNK);
        let end = length.div_ceil(CHUNK);
        self.chunks.split_off(&end);
        self.length = length;
        if let Some(last) = old_end.min(end).checked_sub(1)
            && let Some(chunk) = self.chunks.get_mut(&last)
        {
            let size = CHUNK.min(length - last * CHUNK);
            if chunk.len() != size {
                Arc::make_mut(chunk).resize(size, 0);
            }
        }
    }

    /// Copy a range, and skip what is zero. This has to be zero there before.
    fn copy_from(&mut self, to: usize, other: &Chunks, from: usize, length: usize) {
        if length == 0 {
            return;
        }
        let end = from + length;
        for (index, chunk) in other.chunks.range(from / CHUNK..=(end - 1) / CHUNK) {
            let start = index * CHUNK;
            let range = from.max(start)..end.min(start + CHUNK);
            let part = &chunk[range.start - start..range.end - start];
            self.write(to + range.start - from, part);
        }
    }
}

fn is_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| *b == 0)
}

impl PartialEq for Chunks {
    fn eq(&self, other: &Self) -> bool {
        let has = |a: &Chunks, b: &Chunks| {
            a.chunks
                .iter()
                .all(|(index, chunk)| match b.chunks.get(index) {
                    Some(other) => Arc::ptr_eq(chunk, other) || chunk == other,
                    None => is_zero(chunk),
                })
        };
        self.length == other.length && has(self, other) && has(other, self)
    }
}

/// An array of elements with 1 to 8 dimensions, where the last one changes fastest. Copies are cheap, because
/// they share the memory of what is the same.
#[derive(Clone, PartialEq)]
pub struct Array {
    element: ElementType,
    size: Vec<usize>,
    bytes: Chunks,
}

impl Debug for Array {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "Array({self})")
    }
}

/// The type and the size, such as `u8 2×3`
impl Display for Array {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ", self.element.name())?;
        for (i, size) in self.size.iter().enumerate() {
            let separator = if i == 0 { "" } else { "×" };
            write!(f, "{separator}{size}")?;
        }
        Ok(())
    }
}

/// Call a function with the offset and length, in elements, of every part of a range that is in one piece
fn for_each_run(size: &[usize], start: &[usize], count: &[usize], mut f: impl FnMut(usize, usize)) {
    if count.contains(&0) {
        return;
    }
    // Dimensions at the end that are completely in the range don't split it
    let mut last = size.len() - 1;
    let mut run = 1;
    while last > 0 && count[last] == size[last] {
        run *= size[last];
        last -= 1;
    }
    let offset_of = |index: &[usize]| {
        let inner = size.iter().zip(index);
        inner.fold(0, |offset, (size, index)| offset * size + index)
    };
    let mut index = start.to_vec();
    loop {
        f(offset_of(&index), run * count[last]);
        let mut dimension = last;
        loop {
            if dimension == 0 {
                return;
            }
            dimension -= 1;
            index[dimension] += 1;
            if index[dimension] < start[dimension] + count[dimension] {
                break;
            }
            index[dimension] = start[dimension];
        }
    }
}

impl Array {
    /// An array that is filled with zeros, which takes no memory for them
    pub fn zeros(element: ElementType, size: &[usize]) -> Result<Array> {
        let length = byte_length(element, size)?;
        Ok(Array {
            element,
            size: size.to_vec(),
            bytes: Chunks::zeros(length),
        })
    }

    pub fn new<T: Element>(size: &[usize], elements: &[T]) -> Result<Array> {
        let mut bytes = vec![];
        elements.iter().for_each(|e| e.write(&mut bytes));
        Self::from_bytes(T::TYPE, size, &bytes)
    }

    /// The bytes are the elements as in a file, which means big-endian
    pub fn from_bytes(element: ElementType, size: &[usize], bytes: &[u8]) -> Result<Array> {
        let mut array = Self::zeros(element, size)?;
        if bytes.len() != array.bytes.length {
            return invalid("the number of elements doesn't match the size");
        }
        array.bytes.write(0, bytes);
        Ok(array)
    }

    pub(crate) fn from_data(element: ElementType, size: &[usize], data: &Data) -> Result<Array> {
        let mut array = Self::zeros(element, size)?;
        let mut position = 0;
        data.unpack_with(element, array.bytes.length, |bytes| {
            array.bytes.write(position, &bytes);
            position += bytes.len();
        })?;
        Ok(array)
    }

    pub fn element(&self) -> ElementType {
        self.element
    }

    /// The size of each dimension
    pub fn size(&self) -> &[usize] {
        &self.size
    }

    /// The number of bytes of all elements
    pub fn byte_length(&self) -> usize {
        self.bytes.length
    }

    /// All elements as in a file, which means big-endian. An array with zeros can be much larger than the memory, so
    /// look at `byte_length` first if it can come from somebody else.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.bytes_at(0, self.bytes.length)
    }

    /// Some of the bytes that `to_bytes` returns
    pub(crate) fn bytes_at(&self, from: usize, length: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(length);
        self.bytes.read(from, length, &mut bytes);
        bytes
    }

    /// Whether all elements are zero
    pub fn is_zero(&self) -> bool {
        self.bytes.chunks.values().all(|chunk| is_zero(chunk))
    }

    /// All elements, or `None` if they have another type
    pub fn elements<T: Element>(&self) -> Option<Vec<T>> {
        let bytes = (T::TYPE == self.element).then(|| self.to_bytes())?;
        Some(bytes.chunks_exact(T::TYPE.size()).map(T::read).collect())
    }

    /// One element. `None` if it is outside of the array, or if the elements have another type.
    pub fn get<T: Element>(&self, position: &[usize]) -> Option<T> {
        let mut inside = position.iter().zip(&self.size);
        let is_inside = position.len() == self.size.len() && inside.all(|(at, size)| at < size);
        if !is_inside || T::TYPE != self.element {
            return None;
        }
        let index = position.iter().zip(&self.size);
        let index = index.fold(0, |index, (at, size)| index * size + at);
        let width = self.element.size();
        Some(T::read(&self.bytes_at(index * width, width)))
    }

    fn check_range(&self, start: &[usize], size: &[usize]) -> Result<()> {
        if start.len() != self.size.len() || size.len() != self.size.len() {
            return invalid("the array has another number of dimensions");
        }
        let range = start.iter().zip(size);
        let is_inside = |((start, count), size): ((&usize, &usize), &usize)| {
            start.checked_add(*count).is_some_and(|end| end <= *size)
        };
        if !range.zip(&self.size).all(is_inside) {
            return invalid("the range is not inside the array");
        }
        Ok(())
    }

    /// Like `for_each_run`, which has one piece for the last dimensions that are completely in the range
    fn check_pieces_of(&self, count: &[usize]) -> Result<()> {
        let whole = count.iter().zip(&self.size).rev();
        let whole = whole.take_while(|(count, size)| count == size).count();
        check_pieces(&count[..count.len().saturating_sub(whole + 1)])
    }

    fn check_element(&self, element: ElementType) -> Result<()> {
        if element != self.element {
            return invalid("the array has another type of elements");
        }
        Ok(())
    }

    /// Divide the array into ranges with at most `max` elements, each of which is in one piece. Those that are zero
    /// are left out, if that is certain.
    pub(crate) fn parts(&self, max: usize) -> Vec<(Vec<usize>, Vec<usize>)> {
        if self.bytes.length == 0 {
            return vec![];
        }
        // The first dimension of which at least one element fits
        let inner = |axis: usize| self.size[axis + 1..].iter().product::<usize>();
        let axis = (0..self.size.len()).find(|axis| inner(*axis) <= max);
        let axis = axis.expect("there is one element in the last one");
        let inner = inner(axis);
        let count = max / inner;
        let row = self.size[axis] * inner;
        let width = self.element.size();
        let mut found = BTreeSet::new();
        // Only the chunks that exist, because the array can be larger than the memory
        for (index, chunk) in &self.bytes.chunks {
            let start = index * CHUNK;
            let mut position = start / width;
            while position * width < start + chunk.len() {
                let part = position % row / (count * inner);
                found.insert((position / row, part));
                position = position / row * row + ((part + 1) * count * inner).min(row);
            }
        }
        let range = |(mut row, part): (usize, usize)| {
            let mut start = vec![0; self.size.len()];
            let mut size = self.size.clone();
            size[..axis].fill(1);
            for (start, size) in start[..axis].iter_mut().zip(&self.size).rev() {
                *start = row % size;
                row /= size;
            }
            start[axis] = part * count;
            size[axis] = count.min(self.size[axis] - start[axis]);
            (start, size)
        };
        found.into_iter().map(range).collect()
    }

    /// A copy of a range
    pub fn range(&self, start: &[usize], size: &[usize]) -> Result<Array> {
        self.check_range(start, size)?;
        let mut result = Array::zeros(self.element, size)?;
        if result.bytes.length == 0 || self.bytes.chunks.is_empty() {
            return Ok(result);
        }
        self.check_pieces_of(size)?;
        let width = self.element.size();
        let mut position = 0;
        for_each_run(&self.size, start, size, |offset, count| {
            let length = count * width;
            result
                .bytes
                .copy_from(position, &self.bytes, offset * width, length);
            position += length;
        });
        Ok(result)
    }

    /// Replace the elements in a range. Changes nothing if it fails.
    pub(crate) fn update(
        &mut self,
        element: ElementType,
        start: &[usize],
        size: &[usize],
        data: &Data,
    ) -> Result<()> {
        self.check_element(element)?;
        self.check_range(start, size)?;
        let length = byte_length(element, size)?;
        let new = data.unpack(element, length)?;
        if length == 0 || (new.is_none() && self.bytes.chunks.is_empty()) {
            return Ok(());
        }
        self.check_pieces_of(size)?;
        let width = element.size();
        let mut position = 0;
        for_each_run(&self.size, start, size, |offset, count| {
            let length = count * width;
            match &new {
                Some(new) => {
                    let mut to = offset * width;
                    new.read(position, length, |bytes| {
                        self.bytes.write(to, bytes);
                        to += bytes.len();
                    });
                }
                None => self.bytes.fill_zero(offset * width, length),
            }
            position += length;
        });
        Ok(())
    }

    /// The part that a splice removes
    pub(crate) fn slice(&self, axis: usize, start: usize, count: usize) -> Result<Array> {
        if axis >= self.size.len() {
            return invalid("the array doesn't have this dimension");
        }
        let mut from = vec![0; self.size.len()];
        let mut size = self.size.clone();
        from[axis] = start;
        size[axis] = count;
        self.range(&from, &size)
    }

    /// Remove and insert elements along one dimension. Changes nothing if it fails.
    pub(crate) fn splice(
        &mut self,
        element: ElementType,
        splice: &Splice,
        max_length: usize,
    ) -> Result<()> {
        let Splice {
            axis,
            start,
            remove,
            insert,
            data,
        } = splice;
        self.check_element(element)?;
        let Some(old_size) = self.size.get(*axis).copied() else {
            return invalid("the array doesn't have this dimension");
        };
        if start.checked_add(*remove).is_none_or(|end| end > old_size) {
            return invalid("the range is not inside the array");
        }
        let new_size = (old_size - remove).checked_add(*insert);
        let mut size = self.size.clone();
        size[*axis] = new_size.unwrap_or(usize::MAX);
        let length = byte_length(element, &size)?;
        if length > max_length && length > self.bytes.length {
            return Err(InvalidOperation::TooLarge);
        }
        let mut inserted = size.clone();
        inserted[*axis] = *insert;
        let new = data.unpack(element, byte_length(element, &inserted)?)?;
        let is_zero = length == 0 || (self.bytes.chunks.is_empty() && new.is_none());
        if !is_zero {
            check_pieces(&size[..*axis])?;
        }

        self.size = size;
        if is_zero {
            self.bytes = Chunks::zeros(length);
            return Ok(());
        }
        // Before and after the splice, the array has this many parts in one piece
        let parts: usize = self.size[..*axis].iter().product();
        let inner = self.size[axis + 1..].iter().product::<usize>() * element.size();
        let (old_part, new_part) = (old_size * inner, length / parts);
        let (head, gap) = (start * inner, insert * inner);
        let tail = (old_size - start - remove) * inner;

        let old = self.bytes.clone();
        if parts == 1 {
            // Adding at the end is common, so keep the start
            self.bytes.resize(head);
            self.bytes.resize(length);
        } else {
            self.bytes = Chunks::zeros(length);
        }
        for part in 0..parts {
            let (from, to) = (part * old_part, part * new_part);
            if parts > 1 {
                self.bytes.copy_from(to, &old, from, head);
            }
            if let Some(new) = &new {
                let mut to = to + head;
                new.read(part * gap, gap, |bytes| {
                    self.bytes.write(to, bytes);
                    to += bytes.len();
                });
            }
            let rest = from + head + remove * inner;
            self.bytes.copy_from(to + head + gap, &old, rest, tail);
        }
        Ok(())
    }
}

/// Elements that are removed and inserted along one dimension of an array
#[derive(Debug, Clone, PartialEq)]
pub struct Splice {
    pub axis: usize,
    pub start: usize,
    /// How many to remove
    pub remove: usize,
    /// How many to insert
    pub insert: usize,
    /// The new elements
    pub data: Data,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(bytes: &[u8]) -> Data {
        Data::pack(&Array::new(&[bytes.len()], bytes).unwrap())
    }

    fn splice(array: &mut Array, axis: usize, start: usize, remove: usize, new: &Array) {
        let splice = Splice {
            axis,
            start,
            remove,
            insert: new.size()[axis],
            data: Data::pack(new),
        };
        array.splice(new.element(), &splice, usize::MAX).unwrap();
    }

    /// The examples in SP10
    #[test]
    fn update_and_splice() {
        let mut array = Array::new(&[2, 3], &[1u8, 2, 3, 4, 5, 6]).unwrap();
        let data = pack(&[7, 8, 9, 10]);
        array
            .update(ElementType::U8, &[0, 1], &[2, 2], &data)
            .unwrap();
        assert_eq!(array.elements::<u8>().unwrap(), [1, 7, 8, 4, 9, 10]);
        splice(
            &mut array,
            1,
            1,
            0,
            &Array::new(&[2, 1], &[11u8, 12]).unwrap(),
        );
        assert_eq!(array.size(), [2, 4]);
        assert_eq!(array.elements::<u8>().unwrap(), [1, 11, 7, 8, 4, 12, 9, 10]);
        splice(
            &mut array,
            0,
            0,
            1,
            &Array::new::<u8>(&[0, 4], &[]).unwrap(),
        );
        assert_eq!(array.elements::<u8>().unwrap(), [4, 12, 9, 10]);
        assert_eq!(array.elements::<u16>(), None);
        assert_eq!(array.to_string(), "u8 1×4");
    }

    /// Longer than a chunk, compared with a list
    #[test]
    fn long_lists() {
        let mut list: Vec<u16> = (0..100_000).map(|n| n as u16).collect();
        let mut array = Array::new(&[list.len()], &list).unwrap();
        for (start, remove, insert) in [(0, 1, 0), (99_000, 5, 40_000), (30_000, 70_000, 3)] {
            let new: Vec<u16> = (0..insert).map(|n: u16| n.wrapping_mul(7)).collect();
            let new_array = Array::new(&[new.len()], &new).unwrap();
            splice(&mut array, 0, start, remove, &new_array);
            list.splice(start..start + remove, new);
            assert!(array.elements::<u16>().unwrap() == list);
        }
        let end = Array::zeros(ElementType::U16, &[60_000]).unwrap();
        let length = list.len();
        splice(&mut array, 0, length, 0, &end);
        list.resize(length + 60_000, 0);
        assert!(array.elements::<u16>().unwrap() == list);
        assert!(array == Array::new(&[list.len()], &list).unwrap());
    }

    #[test]
    fn copies_share_memory() {
        let mut array = Array::new(&[10, CHUNK], &vec![1u8; 10 * CHUNK]).unwrap();
        let copy = array.clone();
        let data = pack(&[2]);
        array
            .update(ElementType::U8, &[3, 0], &[1, 1], &data)
            .unwrap();
        let shared = array.bytes.chunks.iter();
        let shared = shared.filter(|(i, c)| Arc::ptr_eq(c, &copy.bytes.chunks[i]));
        assert_eq!(shared.count(), 9);
        assert!(array != copy);

        let zeros = Array::zeros(ElementType::F64, &[1 << 27]).unwrap();
        assert!(zeros.bytes.chunks.is_empty());
        let same = Array::from_data(ElementType::U8, &[CHUNK * 3], &pack(&[0; 9]));
        assert!(same.unwrap().bytes.chunks.is_empty());
    }

    #[test]
    fn limits() {
        let zeros = |size: &[usize]| Array::zeros(ElementType::U16, size);
        const MAX: usize = i64::MAX as usize;
        assert_eq!(zeros(&[1 << 61]).unwrap().byte_length(), 1 << 62);
        assert!(zeros(&[1 << 62]).is_err());
        assert!(zeros(&[MAX, 0, MAX]).is_ok());
        assert!(zeros(&[0, MAX + 1]).is_err());
        assert!(zeros(&[]).is_err());
        assert!(zeros(&[1; 9]).is_err());
        assert!(zeros(&[1 << 30; 8]).is_err());
    }

    /// Larger than any memory, but almost everything is zero
    #[test]
    fn huge_arrays() {
        let mut array = Array::zeros(ElementType::U8, &[1 << 50, 2]).unwrap();
        let rows = [(1 << 50) - 1, 0];
        array
            .update(ElementType::U8, &rows, &[1, 2], &pack(&[1, 2]))
            .unwrap();
        splice(
            &mut array,
            0,
            0,
            0,
            &Array::zeros(ElementType::U8, &[5, 2]).unwrap(),
        );
        assert_eq!(array.size(), [(1 << 50) + 5, 2]);
        let last = array.range(&[(1 << 50) + 4, 0], &[1, 2]).unwrap();
        assert_eq!(last.elements::<u8>().unwrap(), [1, 2]);

        // A column has too many pieces. The array stays as it was.
        let before = array.clone();
        let zeros = Data::pack(&Array::zeros(ElementType::U8, &[1]).unwrap());
        let result = array.update(ElementType::U8, &[0, 0], &[1 << 50, 1], &zeros);
        assert_eq!(result, Err(InvalidOperation::TooLarge));
        let column = Splice {
            axis: 1,
            start: 0,
            remove: 1,
            insert: 0,
            data: zeros,
        };
        let result = array.splice(ElementType::U8, &column, usize::MAX);
        assert_eq!(result, Err(InvalidOperation::TooLarge));
        assert!(array == before);
    }
}
