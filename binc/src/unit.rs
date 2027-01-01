//! What numbers are measured in (SP21), and exact numbers with digits behind the point (SP24).

use crate::attributes::AttributeValue;
use std::cmp::Ordering;
use std::fmt::{Display, Formatter};
use std::str::FromStr;
use std::sync::Arc;

/// What the number or the array in an attribute is measured in, and how many of its digits are behind the point
///
/// ```
/// use binc::unit::Unit;
///
/// let weight = Unit::from("kg");
/// let price = Unit::new("EUR", 2); // 1999 is 19.99 EUR
/// # assert!(weight.digits == 0 && price.to_string() == "EUR");
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Unit {
    /// A code of [UCUM](https://ucum.org/ucum) such as `kg`, `Cel` or `m/s`, or of ISO 4217 for money. Empty for a number
    /// without a unit.
    pub code: Arc<str>,
    /// For whole numbers, and arrays of them. It means nothing for others.
    pub digits: u8,
}

impl Unit {
    pub fn new(code: impl Into<Arc<str>>, digits: u8) -> Unit {
        Unit {
            code: code.into(),
            digits,
        }
    }

    /// Whether this says nothing, so that an attribute with it has no unit
    pub fn is_none(&self) -> bool {
        self.code.is_empty() && self.digits == 0
    }
}

impl From<&str> for Unit {
    fn from(code: &str) -> Unit {
        Unit::new(code, 0)
    }
}

impl From<String> for Unit {
    fn from(code: String) -> Unit {
        Unit::new(code, 0)
    }
}

impl From<&Unit> for Unit {
    fn from(unit: &Unit) -> Unit {
        unit.clone()
    }
}

/// Only the code
impl Display for Unit {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.pad(&self.code)
    }
}

/// An exact number with digits behind the point, such as an amount of money. Read one with
/// [`NodeRef::get`](crate::node_ref::NodeRef::get), and set it with
/// [`Transaction::set_decimal`](crate::transaction::Transaction::set_decimal).
///
/// 12.5 and 12.50 are equal, but keep their digits.
///
/// ```
/// use binc::unit::Decimal;
///
/// let price: Decimal = "12.50".parse()?;
/// assert_eq!((price.number(), price.digits()), (1250, 2));
/// assert_eq!(price.to_string(), "12.50");
/// # Ok::<(), binc::unit::NotADecimal>(())
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct Decimal {
    number: i128,
    digits: u8,
}

impl Decimal {
    /// `number` is without its point
    pub fn new(number: impl Into<i128>, digits: u8) -> Decimal {
        Decimal {
            number: number.into(),
            digits,
        }
    }

    /// Without its point, such as 1250 for 12.50
    pub fn number(self) -> i128 {
        self.number
    }

    /// How many digits are behind the point
    pub fn digits(self) -> u8 {
        self.digits
    }

    /// The whole number that is stored, next to a unit with the digits. `None` if it needs more than 64 bits.
    pub fn to_value(self) -> Option<AttributeValue> {
        let signed = self.number.try_into().ok().map(AttributeValue::I64);
        signed.or_else(|| self.number.try_into().ok().map(AttributeValue::U64))
    }

    /// The same number with other digits. `None` if it would have to be rounded, or is too large.
    pub fn with_digits(self, digits: u8) -> Option<Decimal> {
        let power = |n: u8| 10i128.checked_pow(n.into());
        let number = if self.number == 0 {
            0
        } else if digits >= self.digits {
            self.number.checked_mul(power(digits - self.digits)?)?
        } else {
            let divisor = power(self.digits - digits)?;
            (self.number % divisor == 0).then(|| self.number / divisor)?
        };
        Some(Decimal { number, digits })
    }

    /// The nearest float
    pub fn to_f64(self) -> f64 {
        // Both are exact then, and the division is rounded once
        if self.number.unsigned_abs() < 1 << 53 && self.digits <= 22 {
            return self.number as f64 / 10f64.powi(self.digits.into());
        }
        self.to_string().parse().unwrap_or(f64::NAN)
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Decimal) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Decimal {}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Decimal) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Decimal) -> Ordering {
        // Too large with the digits of the other one means that it is further away from zero than any other number
        let sign = |n: i128| n.cmp(&0);
        match self.digits <= other.digits {
            true => match self.with_digits(other.digits) {
                Some(this) => this.number.cmp(&other.number),
                None => sign(self.number),
            },
            false => match other.with_digits(self.digits) {
                Some(other) => self.number.cmp(&other.number),
                None => sign(other.number).reverse(),
            },
        }
    }
}

impl Display for Decimal {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let digits = usize::from(self.digits);
        let all = format!("{:0>1$}", self.number.unsigned_abs(), digits + 1);
        let (whole, part) = all.split_at(all.len() - digits);
        let point = if digits > 0 { "." } else { "" };
        f.pad_integral(self.number >= 0, "", &format!("{whole}{point}{part}"))
    }
}

/// A text is not a [`Decimal`]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotADecimal;

impl Display for NotADecimal {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "this is not a number such as 12.50")
    }
}

impl std::error::Error for NotADecimal {}

impl FromStr for Decimal {
    type Err = NotADecimal;

    /// Digits with a point, and a sign if needed. Nothing else, because `1e5` or `1,000` could be a mistake.
    fn from_str(text: &str) -> Result<Decimal, NotADecimal> {
        let (is_negative, unsigned) = match text.as_bytes() {
            [b'-', ..] => (true, &text[1..]),
            [b'+', ..] => (false, &text[1..]),
            _ => (false, text),
        };
        let (whole, part) = match unsigned.split_once('.') {
            Some((_, "")) => return Err(NotADecimal),
            Some(parts) => parts,
            None => (unsigned, ""),
        };
        let all = [whole, part].concat();
        if whole.is_empty() || !all.bytes().all(|b| b.is_ascii_digit()) {
            return Err(NotADecimal);
        }
        let number: i128 = all.parse().map_err(|_| NotADecimal)?;
        Ok(Decimal {
            number: if is_negative { -number } else { number },
            digits: part.len().try_into().map_err(|_| NotADecimal)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn texts() {
        for text in [
            "0",
            "19.99",
            "-0.05",
            "-12.50",
            "0.00",
            "1000000000000000000.01",
        ] {
            assert_eq!(decimal(text).to_string(), text);
        }
        assert_eq!(decimal("+007.10").to_string(), "7.10");
        assert_eq!(Decimal::new(5, 3).to_string(), "0.005");
        assert_eq!(Decimal::new(i128::MIN, 255).to_string().len(), 258);
        assert_eq!(
            format!("{:>8}|{:<8}", decimal("1.5"), decimal("-1.5")),
            "     1.5|-1.5    "
        );
        for text in [
            "", "-", ".", "1.", ".5", "1e5", "1,5", "1.5.1", "--1", " 1", "nan", "-+1",
        ] {
            assert!(text.parse::<Decimal>().is_err(), "{text}");
        }
    }

    #[test]
    fn order() {
        let sorted = [
            "-1000", "-2.5", "-0.001", "0", "0.001", "2.49", "2.5", "1000",
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(decimal(a).cmp(&decimal(b)), i.cmp(&j), "{a} {b}");
            }
        }
        assert_eq!(decimal("12.5"), decimal("12.50"));
        // With digits that no number of 128 bits can have
        assert!(Decimal::new(1, 0) > Decimal::new(i128::MAX, 255));
        assert!(Decimal::new(-1, 0) < Decimal::new(i128::MIN, 255));
        assert_eq!(Decimal::new(0, 0), Decimal::new(0, 255));
    }

    #[test]
    fn other_digits() {
        assert_eq!(decimal("12.5").with_digits(2).unwrap().number(), 1250);
        assert_eq!(decimal("12.50").with_digits(1).unwrap().number(), 125);
        assert!(decimal("12.55").with_digits(1).is_none());
        assert!(Decimal::new(i128::MAX, 0).with_digits(1).is_none());
    }

    #[test]
    fn floats() {
        for text in [
            "0.1",
            "19.99",
            "-12.5",
            "92233720368547758.07",
            "0.30000000000000000000000004",
        ] {
            assert_eq!(
                decimal(text).to_f64(),
                text.parse::<f64>().unwrap(),
                "{text}"
            );
        }
        assert_eq!(Decimal::new(5, 255).to_f64(), 5e-255);
    }
}
