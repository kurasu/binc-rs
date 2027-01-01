//! Values that somebody types, such as `minutes=40`, or `size:f32=1.5` with a type

use crate::units::digits_of;
use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc::time::Time;
use binc::unit::Decimal;
use std::fmt::Display;
use std::str::FromStr;

/// The types that can be typed. A decimal is an exact number with digits behind the point, such as an amount of money. It is
/// stored as a whole number, and as many digits count as were typed. An image and a binary are the path of a file, and a reference is a node.
pub const TYPES: &str = "string, bool, uuid, time, reference, u8, u16, u24, u32, u64, i8, i16, i24, i32, i64, f32, f64, \
                         decimal, image, binary";

/// What a text means
#[derive(Debug, Clone)]
pub enum Typed {
    /// A value, and how many of its digits are behind the point
    Value(AttributeValue, u8),
    /// The path of an image, which has to be read
    Image(String),
    /// The path of a file with any contents
    Binary(String),
    /// A node, which has to be found, see `references`
    Reference(String),
}

/// What the values of an attribute are
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    /// One of `TYPES`
    pub type_name: &'static str,
    /// How many digits are behind the point
    pub digits: u8,
}

/// What an attribute is in this node, or else in another one, since the same attribute is mostly the same everywhere.
/// `None` as well if its values can't be typed.
pub fn known(nodes: &NodeStore, id: NodeId, name: &str) -> Option<Known> {
    let key = nodes.attribute_names.get_index(name)?;
    let mut all = nodes.get(id).into_iter().chain(nodes.nodes());
    let node = all.find(|node| node.get_attribute(key).is_some())?;
    Some(Known {
        type_name: type_of(node.get_attribute(key)?)?,
        digits: digits_of(node, key),
    })
}

/// An attribute with a value. Without a type, it gets the one that is `known`, or else the one that it looks like. If some
/// digits are behind the point, they are as well in what is typed: with two of them, 20 is 20.00.
pub fn parse_attribute(
    text: &str,
    known: impl Fn(&str) -> Option<Known>,
) -> Result<(String, Typed), String> {
    let example = "Write a name and a value, such as minutes=40";
    let (name, value) = text.split_once('=').ok_or(example)?;
    let (name, value) = (name.trim(), value.trim());
    // The part after the colon can also be a part of the name
    let with_type = name.rsplit_once(':');
    let with_type = with_type.filter(|(_, type_name)| is_type(type_name.trim()));
    let (name, typed) = match with_type {
        Some((name, type_name)) => {
            let name = name.trim();
            let digits = known(name).map_or(0, |known| known.digits);
            (name, parse_number(type_name.trim(), value, digits)?)
        }
        None => match known(name) {
            Some(Known { type_name, digits }) => {
                let other = match value.parse::<Decimal>() {
                    Ok(_) if digits > 0 => "decimal",
                    _ => "string",
                };
                let hint = |e| format!("{e}. To use another type, write {name}:{other}={value}");
                (name, parse_number(type_name, value, digits).map_err(hint)?)
            }
            None => (name, Typed::Value(guess(value), 0)),
        },
    };
    match name {
        "" => Err(example.to_string()),
        name => Ok((name.to_string(), typed)),
    }
}

/// A new value for an attribute, of the same type as the old one, and with as many digits behind the point
pub fn parse_like(text: &str, old: &AttributeValue, digits: u8) -> Result<AttributeValue, String> {
    match (old, type_of(old)) {
        // Every character counts
        (AttributeValue::String(_), _) => Ok(text.into()),
        (_, Some(type_name)) => match parse_number(type_name, text.trim(), digits)? {
            Typed::Value(value, _) => Ok(value),
            Typed::Image(_) | Typed::Binary(_) | Typed::Reference(_) => {
                Err("This can't be typed".to_string())
            }
        },
        // The formats would be lost
        (AttributeValue::Text(_), None) => Err("A text with formats can't be typed".to_string()),
        (_, None) => Err("An array can't be typed".to_string()),
    }
}

fn is_type(name: &str) -> bool {
    TYPES.split(", ").any(|known| known == name)
}

/// The type for values like this one, or `None` if they can't be typed
pub fn type_of(value: &AttributeValue) -> Option<&'static str> {
    Some(match value {
        AttributeValue::String(_) => "string",
        AttributeValue::Bool(_) => "bool",
        AttributeValue::Uuid(_) => "uuid",
        AttributeValue::Time(_) => "time",
        AttributeValue::Reference(_) => "reference",
        AttributeValue::U8(_) => "u8",
        AttributeValue::U16(_) => "u16",
        AttributeValue::U24(_) => "u24",
        AttributeValue::U32(_) => "u32",
        AttributeValue::U64(_) => "u64",
        AttributeValue::I8(_) => "i8",
        AttributeValue::I16(_) => "i16",
        AttributeValue::I24(_) => "i24",
        AttributeValue::I32(_) => "i32",
        AttributeValue::I64(_) => "i64",
        AttributeValue::F32(_) => "f32",
        AttributeValue::F64(_) => "f64",
        AttributeValue::Image(_) => "image",
        AttributeValue::Binary(_) => "binary",
        AttributeValue::Array(_) | AttributeValue::Text(_) => return None,
    })
}

/// What is stored for a number of which so many digits are behind the point, such as 2000 for 20 with two of them
pub fn without_point(text: &str, digits: u8) -> Result<String, String> {
    if digits == 0 {
        return Ok(text.to_string());
    }
    let number = text.trim().parse::<Decimal>();
    let number = number.map_err(|_| format!("“{text}” is not a number such as 12.50"))?;
    let s = if digits == 1 { "" } else { "s" };
    let stored = number.with_digits(digits);
    let stored = stored
        .ok_or_else(|| format!("“{text}” has more than {digits} digit{s} behind the point"))?;
    Ok(stored.number().to_string())
}

/// Like `parse_as`, for a whole number of which so many digits are behind the point. Other types don't have them.
pub fn parse_number(type_name: &str, text: &str, digits: u8) -> Result<Typed, String> {
    let is_whole = type_name.starts_with(['u', 'i']) && !matches!(type_name, "uuid" | "image");
    if digits == 0 || !(is_whole || type_name == "decimal") {
        return parse_as(type_name, text);
    }
    if type_name == "decimal" {
        let number = text.parse::<Decimal>();
        let number = number.map_err(|_| format!("“{text}” is not a number such as 12.50"))?;
        // 20 can be 20.00, but nothing is cut off
        let digits = digits.max(number.digits());
        let number = number
            .with_digits(digits)
            .ok_or("The number is too large")?;
        return parse_as(type_name, &number.to_string());
    }
    let stored = without_point(text, digits)?;
    match parse_as(type_name, &stored) {
        Ok(Typed::Value(value, _)) => Ok(Typed::Value(value, digits)),
        _ => Err(format!(
            "“{text}” is outside of what {type_name} can have with {digits} of its digits behind the point"
        )),
    }
}

/// A text as a value of one of `TYPES`
pub fn parse_as(type_name: &str, text: &str) -> Result<Typed, String> {
    fn number<T: FromStr + Into<AttributeValue>>(text: &str, what: &str) -> Result<Typed, String>
    where
        T::Err: Display,
    {
        let value = text.parse::<T>();
        let value = value.map_err(|_| format!("“{text}” is not {what}"))?;
        Ok(Typed::Value(value.into(), 0))
    }
    let whole = |value| Typed::Value(value, 0);
    match type_name {
        "string" => Ok(Typed::Value(unquoted(text).unwrap_or(text).into(), 0)),
        "bool" => number::<bool>(text, "true or false"),
        "uuid" => number::<uuid::Uuid>(text, "a UUID"),
        // Never by its look alone, because many texts look like a time
        "time" => match text.parse::<Time>() {
            Ok(time) => Ok(Typed::Value(time.into(), 0)),
            Err(e) => Err(format!("“{text}” is {e}")),
        },
        "u8" => number::<u8>(text, "a whole number from 0 to 255"),
        "u16" => number::<u16>(text, "a whole number from 0 to 65535"),
        "u24" => {
            let value = text.parse().ok().and_then(AttributeValue::uint24);
            let error = || format!("“{text}” is not a whole number from 0 to 16777215");
            value.map(whole).ok_or_else(error)
        }
        "u32" => number::<u32>(text, "a whole number from 0 to 4294967295"),
        "u64" => number::<u64>(text, "a whole number that is not negative, with 64 bits"),
        "i8" => number::<i8>(text, "a whole number from -128 to 127"),
        "i16" => number::<i16>(text, "a whole number from -32768 to 32767"),
        "i24" => {
            let value = text.parse().ok().and_then(AttributeValue::int24);
            let error = || format!("“{text}” is not a whole number from -8388608 to 8388607");
            value.map(whole).ok_or_else(error)
        }
        "i32" => number::<i32>(text, "a whole number with 32 bits"),
        "i64" => number::<i64>(text, "a whole number with 64 bits"),
        "f32" => number::<f32>(text, "a number"),
        "f64" => number::<f64>(text, "a number"),
        "decimal" => {
            let number: Decimal = text
                .parse()
                .map_err(|_| format!("“{text}” is not a number such as 12.50"))?;
            let value = number
                .to_value()
                .ok_or_else(|| format!("“{text}” is too large"))?;
            Ok(Typed::Value(value, number.digits()))
        }
        "image" => Ok(Typed::Image(text.to_string())),
        "binary" => Ok(Typed::Binary(text.to_string())),
        "reference" => Ok(Typed::Reference(text.to_string())),
        _ => Err(format!("The types are {TYPES}")),
    }
}

fn unquoted(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    Some(inner)
}

/// Numbers are only what looks exactly like one. A telephone number, or a code such as 007, stays a text.
fn guess(text: &str) -> AttributeValue {
    if let Ok(value) = text.parse::<bool>() {
        return value.into();
    }
    if let Ok(value) = text.parse::<i64>()
        && value.to_string() == text
    {
        return value.into();
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    let is_decimal = digits.split_once('.').is_some_and(|(whole, part)| {
        let is_number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        is_number(whole) && is_number(part) && (whole == "0" || !whole.starts_with('0'))
    });
    match text.parse::<f64>() {
        Ok(value) if is_decimal => value.into(),
        _ => unquoted(text).unwrap_or(text).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::plain_text;
    use binc::attributes::attribute_type;

    #[test]
    fn attributes() {
        let known = |name: &str| match name {
            "minutes" => Some(("u8", 0)),
            // A time of one kind can be replaced by one of another
            "start" => Some(("time", 0)),
            "price" => Some(("u16", 2)),
            _ => None,
        };
        let known = |name: &str| known(name).map(|(type_name, digits)| Known { type_name, digits });
        for (text, name, kind, value) in [
            ("minutes=40", "minutes", "U8", "40"),
            ("minutes:string=40", "minutes", "String", "40"),
            (" count = 40 ", "count", "I64", "40"),
            ("a=-1.50", "a", "F64", "-1.5"),
            ("a=true", "a", "Bool", "true"),
            ("a=007", "a", "String", "007"),
            ("a=+49 30", "a", "String", "+49 30"),
            ("a=00.5", "a", "String", "00.5"),
            ("a=1e5", "a", "String", "1e5"),
            ("a=nan", "a", "String", "nan"),
            ("a=\"40\"", "a", "String", "40"),
            ("a=\"", "a", "String", "\""),
            ("a=b=c", "a", "String", "b=c"),
            ("a=", "a", "String", ""),
            ("http://a:b=c", "http://a:b", "String", "c"),
            ("a:b:f32=1e3", "a:b", "F32", "1000"),
            ("a:i24=-5", "a", "I24", "-5"),
            ("a:u24=16777215", "a", "U24", "16777215"),
            ("price=20", "price", "U16", "20.00"),
            ("price=19.9", "price", "U16", "19.90"),
            ("price=19.990", "price", "U16", "19.99"),
            ("price:i24=-5", "price", "I24", "-5.00"),
            ("price:f64=19.999", "price", "F64", "19.999"),
            ("price:decimal=20", "price", "I64", "20.00"),
            ("price:decimal=19.999", "price", "I64", "19.999"),
            ("price:string=x", "price", "String", "x"),
            ("a:decimal=19.90", "a", "I64", "19.90"),
            (
                "a:decimal=184467440737095516.15",
                "a",
                "U64",
                "184467440737095516.15",
            ),
            ("due:time=2027-03-20", "due", "Time", "2027-03-20"),
            ("due=2027-03-20", "due", "String", "2027-03-20"),
            (
                "start=2027-01-11 18:00[Europe/Berlin]",
                "start",
                "Time",
                "2027-01-11T18:00:00[Europe/Berlin]",
            ),
            (
                "a=99999999999999999999",
                "a",
                "String",
                "99999999999999999999",
            ),
        ] {
            let Ok((actual, Typed::Value(typed, digits))) = parse_attribute(text, known) else {
                panic!("{text}");
            };
            let actual = (
                actual.as_str(),
                attribute_type(&typed),
                plain_text(&typed, digits),
            );
            assert_eq!(actual, (name, kind, value.to_string()), "{text}");
        }
        for text in [
            "",
            "a",
            "=1",
            ":u8=1",
            "minutes=300",
            "a:u8=-1",
            "a:i24=8388608",
            "a:u24=16777216",
            "a:u24=-1",
            "a:bool=1",
            "a:time=soon",
            "start=1",
            "price=x",
            "price=19.999",
            "price=655.36",
            "price:u8=3",
            "a:decimal=1e5",
            "a:decimal=184467440737095516.16",
        ] {
            assert!(parse_attribute(text, known).is_err(), "{text}");
        }
        let error = parse_attribute("price=19.999", known).unwrap_err();
        assert!(error.contains("more than 2 digits") && error.contains("price:decimal=19.999"));
        let image = parse_attribute("a:image=~/b c.png", known);
        assert!(matches!(image, Ok((_, Typed::Image(path))) if path == "~/b c.png"));
    }

    #[test]
    fn the_type_stays() {
        let text = |text, old: AttributeValue| parse_like(text, &old, 0).map(|v| v.to_string());
        assert_eq!(text(" 12 ", 1u8.into()), Ok("12".to_string()));
        assert_eq!(text(" a\n", "b".into()), Ok(" a\n".to_string()));
        assert_eq!(text("\"40\"", "b".into()), Ok("\"40\"".to_string()));
        assert!(text("256", 1u8.into()).is_err());
        assert!(text("a", vec![1u8].into()).is_err());
        for type_name in TYPES
            .split(", ")
            .filter(|t| !matches!(*t, "image" | "binary" | "reference" | "decimal"))
        {
            let sample = [
                "true",
                "7",
                "67e55044-10b1-426f-9247-bb680e5fe0c8",
                "P1D",
                "x",
            ];
            let mut values = sample
                .iter()
                .filter_map(|text| parse_as(type_name, text).ok());
            let Some(Typed::Value(value, _)) = values.next() else {
                panic!("{type_name}");
            };
            assert_eq!(type_of(&value), Some(type_name));
        }
    }
}
