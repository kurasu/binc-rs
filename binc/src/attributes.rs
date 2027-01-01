use crate::array::{Array, ElementType};
use crate::source::Reference;
use crate::text::Text;
use crate::time::Time;
use crate::unit::{Decimal, Unit};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum AttributeValue {
    String(String),
    Bool(bool),
    Uuid(uuid::Uuid),
    U8(u8),
    U16(u16),
    U24(U24),
    U32(u32),
    U64(u64),
    I8(i8),
    I16(i16),
    I24(I24),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    /// Bytes that only the application understands (SP10)
    Binary(Arc<[u8]>),
    Image(Image),
    Array(Array),
    /// A moment, a time on a clock, a day or a length (SP16)
    Time(Time),
    /// A node of this document, or of one of its sources (SP17)
    Reference(Reference),
    /// A text with formats that several people edit at the same time (SP19)
    Text(Text),
}

/// An image in the format of a file, such as PNG (SP10)
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    /// One of the numbers below, or one from a later version
    pub format: u64,
    pub data: Arc<[u8]>,
}

impl Image {
    pub const PNG: u64 = 1;
    pub const JPEG: u64 = 2;
    pub const GIF: u64 = 3;
    pub const WEBP: u64 = 4;

    /// Finds out which format it is. `None` if it is none of those that a document can have.
    pub fn new(data: impl Into<Arc<[u8]>>) -> Option<Image> {
        let data = data.into();
        let format = match &data[..] {
            [0x89, b'P', b'N', b'G', ..] => Image::PNG,
            [0xFF, 0xD8, 0xFF, ..] => Image::JPEG,
            [b'G', b'I', b'F', b'8', ..] => Image::GIF,
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => Image::WEBP,
            _ => return None,
        };
        Some(Image { format, data })
    }

    pub fn format_name(&self) -> &'static str {
        match self.format {
            Image::PNG => "PNG",
            Image::JPEG => "JPEG",
            Image::GIF => "GIF",
            Image::WEBP => "WebP",
            _ => "unknown format",
        }
    }
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}, {} bytes)", self.format, self.data.len())
    }
}

impl From<Vec<u8>> for AttributeValue {
    fn from(value: Vec<u8>) -> Self {
        AttributeValue::Binary(value.into())
    }
}

macro_rules! from_value {
    ($($type:ty => $variant:ident),*) => {
        $(impl From<$type> for AttributeValue {
            fn from(value: $type) -> Self {
                AttributeValue::$variant(value)
            }
        })*
    };
}

from_value!(String => String, bool => Bool, uuid::Uuid => Uuid, u8 => U8, u16 => U16, u32 => U32,
    u64 => U64, i8 => I8, i16 => I16, i32 => I32, i64 => I64, f32 => F32, f64 => F64, Image => Image, Array => Array, Time => Time,
    Reference => Reference, Text => Text);

impl From<&str> for AttributeValue {
    fn from(value: &str) -> Self {
        AttributeValue::String(value.to_string())
    }
}

/// What an attribute can be read as, see [`NodeRef::get`](crate::node_ref::NodeRef::get)
///
/// - An integer can be read from an integer of any size, if the number fits.
/// - A float can be read from every number, and is rounded if needed. So can a [`Decimal`] from every integer, exactly.
/// - **If the unit says that some digits are behind the point,** 1999 is 19.99 for both of them, and can't be read as an
///   integer, because whoever does that has probably not thought of it.
/// - Everything else only from its own type. `&AttributeValue` is whatever there is.
///
/// An application can implement this for types of its own, such as a list of states.
pub trait FromValue<'a>: Sized {
    /// `None` if the value isn't one of these
    fn from_value(value: &'a AttributeValue) -> Option<Self>;

    /// The same for a whole number of which so many digits are behind the point, see [`Unit`]. Only numbers need this.
    fn from_value_with_digits(value: &'a AttributeValue, _digits: u8) -> Option<Self> {
        Self::from_value(value)
    }
}

/// Do the same with a number of any type
macro_rules! with_number {
    ($value:expr, $number:ident => $integer:expr, $float:ident => $other:expr) => {
        match $value {
            AttributeValue::U8($number) => $integer,
            AttributeValue::U16($number) => $integer,
            AttributeValue::U24(bytes) => {
                let $number = &bytes.to_u32();
                $integer
            }
            AttributeValue::U32($number) => $integer,
            AttributeValue::U64($number) => $integer,
            AttributeValue::I8($number) => $integer,
            AttributeValue::I16($number) => $integer,
            AttributeValue::I24(bytes) => {
                let $number = &bytes.to_i32();
                $integer
            }
            AttributeValue::I32($number) => $integer,
            AttributeValue::I64($number) => $integer,
            AttributeValue::F32($float) => $other,
            AttributeValue::F64($float) => $other,
            _ => None,
        }
    };
}

macro_rules! numbers_from_value {
    ($($integer:ty),*; $($float:ty),*) => {
        $(impl FromValue<'_> for $integer {
            fn from_value(value: &AttributeValue) -> Option<Self> {
                with_number!(value, n => (*n).try_into().ok(), _n => None)
            }

            fn from_value_with_digits(value: &AttributeValue, digits: u8) -> Option<Self> {
                if digits == 0 { Self::from_value(value) } else { None }
            }
        })*
        $(impl FromValue<'_> for $float {
            fn from_value(value: &AttributeValue) -> Option<Self> {
                with_number!(value, n => Some(*n as $float), n => Some(*n as $float))
            }

            fn from_value_with_digits(value: &AttributeValue, digits: u8) -> Option<Self> {
                match Decimal::from_value_with_digits(value, digits) {
                    Some(number) if digits > 0 => Some(number.to_f64() as $float),
                    _ => Self::from_value(value),
                }
            }
        })*
    };
}

numbers_from_value!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize; f32, f64);

/// Not from floats, which are not exact
impl FromValue<'_> for Decimal {
    fn from_value(value: &AttributeValue) -> Option<Self> {
        Self::from_value_with_digits(value, 0)
    }

    fn from_value_with_digits(value: &AttributeValue, digits: u8) -> Option<Self> {
        with_number!(value, n => Some(Decimal::new(*n, digits)), _n => None)
    }
}

macro_rules! copies_from_value {
    ($($type:ty => $variant:ident),*) => {
        $(impl FromValue<'_> for $type {
            fn from_value(value: &AttributeValue) -> Option<Self> {
                match value {
                    AttributeValue::$variant(value) => Some(value.clone()),
                    _ => None,
                }
            }
        })*
    };
}

copies_from_value!(bool => Bool, uuid::Uuid => Uuid, String => String, Time => Time, Reference => Reference,
    Image => Image, Array => Array, Text => Text);

macro_rules! borrowed_from_value {
    ($($type:ty => $variant:ident),*) => {
        $(impl<'a> FromValue<'a> for &'a $type {
            fn from_value(value: &'a AttributeValue) -> Option<Self> {
                match value {
                    AttributeValue::$variant(value) => Some(value),
                    _ => None,
                }
            }
        })*
    };
}

borrowed_from_value!(str => String, [u8] => Binary, Time => Time, Reference => Reference, Image => Image,
    Array => Array, Text => Text);

impl<'a> FromValue<'a> for &'a AttributeValue {
    fn from_value(value: &'a AttributeValue) -> Option<Self> {
        Some(value)
    }
}

type I24 = [u8; 3];
type U24 = [u8; 3];

pub trait U24Ext {
    fn to_u32(&self) -> u32;
}

impl U24Ext for U24 {
    fn to_u32(&self) -> u32 {
        ((self[0] as u32) << 16) | ((self[1] as u32) << 8) | (self[2] as u32)
    }
}

pub trait I24Ext {
    fn to_i32(&self) -> i32;
}

impl I24Ext for I24 {
    fn to_i32(&self) -> i32 {
        let raw = ((self[0] as u32) << 16) | ((self[1] as u32) << 8) | (self[2] as u32);
        if self[0] & 0x80 != 0 {
            (raw as i32) | (!0xFFFFFF)
        } else {
            raw as i32
        }
    }
}

impl AttributeValue {
    /// An unsigned integer with 24 bits, or `None` if it doesn't fit
    pub fn uint24(value: u32) -> Option<AttributeValue> {
        let [first, rest @ ..] = value.to_be_bytes();
        (first == 0).then_some(AttributeValue::U24(rest))
    }

    /// An integer with 24 bits, or `None` if it doesn't fit
    pub fn int24(value: i32) -> Option<AttributeValue> {
        let bytes = value.to_be_bytes();
        let value_again = (value << 8) >> 8;
        (value == value_again).then_some(AttributeValue::I24([bytes[1], bytes[2], bytes[3]]))
    }

    /// Whether this has the same type and the same bytes as another value. NaN is the same as itself.
    pub fn is_same(&self, other: &AttributeValue) -> bool {
        crate::reverse::is_same_value(Some(self), Some(other))
    }

    /// Whether a unit says something about this (SP21): it is a number or an array
    pub fn can_have_unit(&self) -> bool {
        match self {
            AttributeValue::U8(_)
            | AttributeValue::U16(_)
            | AttributeValue::U24(_)
            | AttributeValue::U32(_)
            | AttributeValue::U64(_)
            | AttributeValue::I8(_)
            | AttributeValue::I16(_)
            | AttributeValue::I24(_)
            | AttributeValue::I32(_)
            | AttributeValue::I64(_)
            | AttributeValue::F32(_)
            | AttributeValue::F64(_)
            | AttributeValue::Array(_) => true,
            AttributeValue::String(_)
            | AttributeValue::Bool(_)
            | AttributeValue::Uuid(_)
            | AttributeValue::Binary(_)
            | AttributeValue::Image(_)
            | AttributeValue::Time(_)
            | AttributeValue::Reference(_)
            | AttributeValue::Text(_) => false,
        }
    }

    /// Whether some of its digits can be behind the point (SP24): it is a whole number, or an array of them
    pub fn can_have_digits(&self) -> bool {
        match self {
            AttributeValue::F32(_) | AttributeValue::F64(_) => false,
            AttributeValue::Array(array) => !matches!(
                array.element(),
                ElementType::Bool | ElementType::F16 | ElementType::F32 | ElementType::F64
            ),
            _ => self.can_have_unit(),
        }
    }

    pub(crate) fn too_long_for_display(&self) -> bool {
        match self {
            AttributeValue::String(s) => s.len() > 100,
            AttributeValue::Text(t) => t.len() > 100,
            _ => false,
        }
    }
}

impl std::fmt::Display for AttributeValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AttributeValue::String(s) => write!(f, "{}", s),
            AttributeValue::Bool(b) => write!(f, "{}", b),
            AttributeValue::Uuid(u) => write!(f, "{}", u),
            AttributeValue::U8(u) => write!(f, "{}", u),
            AttributeValue::U16(u) => write!(f, "{}", u),
            AttributeValue::U24(u) => write!(f, "{}", u.to_u32()),
            AttributeValue::U32(u) => write!(f, "{}", u),
            AttributeValue::U64(u) => write!(f, "{}", u),
            AttributeValue::I8(u) => write!(f, "{}", u),
            AttributeValue::I16(u) => write!(f, "{}", u),
            AttributeValue::I24(u) => write!(f, "{}", u.to_i32()),
            AttributeValue::I32(u) => write!(f, "{}", u),
            AttributeValue::I64(u) => write!(f, "{}", u),
            AttributeValue::F32(u) => write!(f, "{}", u),
            AttributeValue::F64(u) => write!(f, "{}", u),
            AttributeValue::Binary(b) => write!(f, "{} bytes", b.len()),
            AttributeValue::Image(i) => write!(f, "{}, {} bytes", i.format_name(), i.data.len()),
            AttributeValue::Array(a) => write!(f, "{a}"),
            AttributeValue::Time(t) => write!(f, "{t}"),
            AttributeValue::Reference(r) => write!(f, "{r}"),
            AttributeValue::Text(t) => write!(f, "{t}"),
        }
    }
}

pub fn attribute_type(value: &AttributeValue) -> &str {
    match value {
        AttributeValue::String(_) => "String",
        AttributeValue::Bool(_) => "Bool",
        AttributeValue::Uuid(_) => "Uuid",
        AttributeValue::U8(_) => "U8",
        AttributeValue::U16(_) => "U16",
        AttributeValue::U24(_) => "U24",
        AttributeValue::U32(_) => "U32",
        AttributeValue::U64(_) => "U64",
        AttributeValue::I8(_) => "I8",
        AttributeValue::I16(_) => "I16",
        AttributeValue::I24(_) => "I24",
        AttributeValue::I32(_) => "I32",
        AttributeValue::I64(_) => "I64",
        AttributeValue::F32(_) => "F32",
        AttributeValue::F64(_) => "F64",
        AttributeValue::Binary(_) => "Binary",
        AttributeValue::Image(_) => "Image",
        AttributeValue::Array(_) => "Array",
        AttributeValue::Time(_) => "Time",
        AttributeValue::Reference(_) => "Reference",
        AttributeValue::Text(_) => "Text",
    }
}

#[derive(Debug, Clone, Default)]
pub struct AttributeStore {
    attributes: Vec<AttributeEntry>,
    /// `None` as long as there are none, since most nodes have none
    units: Option<Box<Units>>,
}

/// The units of attributes (SP21), by the id of the attribute
#[derive(Debug, Clone, Default)]
struct Units(Vec<(usize, Unit)>);

#[derive(Debug, Clone)]
pub struct AttributeEntry {
    pub key: usize,
    pub value: AttributeValue,
}

impl AttributeStore {
    /// The unit stays as it was
    pub fn set(&mut self, key: usize, value: AttributeValue) {
        for a in &mut self.attributes {
            if a.key == key {
                a.value = value;
                return;
            }
        }

        self.attributes.push(AttributeEntry { key, value });
    }

    pub fn remove(&mut self, key: usize) {
        self.attributes.retain(|a| a.key != key);
        self.set_unit(key, &Unit::default());
    }

    /// An empty one is none
    pub(crate) fn set_unit(&mut self, key: usize, unit: &Unit) {
        if unit.is_none() && self.units.is_none() {
            return;
        }
        let units = &mut self.units.get_or_insert_default().0;
        units.retain(|(k, _)| *k != key);
        if !unit.is_none() {
            units.push((key, unit.clone()));
        } else if units.is_empty() {
            self.units = None;
        }
    }

    pub fn unit(&self, key: usize) -> Option<&Unit> {
        let units = &self.units.as_ref()?.0;
        units.iter().find(|(k, _)| *k == key).map(|(_, unit)| unit)
    }

    pub fn get(&self, key: usize) -> Option<&AttributeValue> {
        self.attributes
            .iter()
            .find(|x| x.key == key)
            .map(|x| &x.value)
    }

    pub fn get_mut(&mut self, key: usize) -> Option<&mut AttributeValue> {
        self.attributes
            .iter_mut()
            .find(|x| x.key == key)
            .map(|x| &mut x.value)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, AttributeEntry> {
        self.attributes.iter()
    }

    pub fn len(&self) -> usize {
        self.attributes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.attributes.is_empty()
    }
}
