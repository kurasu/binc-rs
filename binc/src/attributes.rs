#[derive(Debug, Clone)]
pub enum AttributeValue {
    String(String),
    Bool(bool),
    Uuid(uuid::Uuid),
    U8(u8),
    U16(u16),
    /// Only read, from old files (SP9)
    U24(U24),
    U32(u32),
    U64(u64),
    I8(i8),
    I16(i16),
    /// Only read, from old files (SP9)
    I24(I24),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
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
    u64 => U64, i8 => I8, i16 => I16, i32 => I32, i64 => I64, f32 => F32, f64 => F64);

impl From<&str> for AttributeValue {
    fn from(value: &str) -> Self {
        AttributeValue::String(value.to_string())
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
    pub(crate) fn too_long_for_display(&self) -> bool {
        match self {
            AttributeValue::String(s) => s.len() > 100,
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
    }
}

#[derive(Debug, Clone, Default)]
pub struct AttributeStore {
    attributes: Vec<AttributeEntry>,
}

#[derive(Debug, Clone)]
pub struct AttributeEntry {
    pub key: usize,
    pub value: AttributeValue,
}

impl AttributeStore {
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
