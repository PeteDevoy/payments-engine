//! Money types that always carry exactly four decimal places.
//!
//! `rust_decimal` rounds a result instead of failing when it runs out of digits, so every
//! operation here checks that all four decimal places survived and refuses the result otherwise.

use std::fmt;
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Serialize, Serializer};
use thiserror::Error;

/// Number of decimal places kept for every amount and balance.
const N_DECIMAL_PLACES: u32 = 4;

/// A deposit or withdrawal amount: greater than zero, with at most four decimal places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Amount(Decimal);

/// An account balance. Unlike an [`Amount`], it can be zero or negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Balance(Decimal);

/// Why some text is not a valid [`Amount`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AmountError {
    #[error("amount `{0}` is not a plain decimal number")]
    Malformed(String),
    #[error("amount `{0}` has more than four decimal places")]
    TooPrecise(String),
    #[error("amount `{0}` is not greater than zero")]
    NotPositive(String),
    #[error("amount `{0}` is too large")]
    TooLarge(String),
}

impl FromStr for Amount {
    type Err = AmountError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        check_format(text)?;
        // Too many digits for `Decimal` is the only failure the format check leaves.
        let value = Decimal::from_str_exact(trim_trailing_zeros(text))
            .map_err(|_| AmountError::TooLarge(text.to_owned()))?;
        if value <= Decimal::ZERO {
            return Err(AmountError::NotPositive(text.to_owned()));
        }
        fix_scale(value)
            .map(Self)
            .ok_or_else(|| AmountError::TooLarge(text.to_owned()))
    }
}

impl Balance {
    pub const ZERO: Self = Self(Decimal::from_parts(0, 0, 0, false, N_DECIMAL_PLACES));

    /// `None` if the sum is beyond what four decimal places can hold.
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0
            .checked_add(other.0)
            .and_then(filter_by_scale)
            .map(Self)
    }

    /// `None` if the difference is beyond what four decimal places can hold.
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.0
            .checked_sub(other.0)
            .and_then(filter_by_scale)
            .map(Self)
    }
}

impl Default for Balance {
    fn default() -> Self {
        Self::ZERO
    }
}

impl From<Amount> for Balance {
    fn from(amount: Amount) -> Self {
        Self(amount.0)
    }
}

impl fmt::Display for Balance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Serialize for Balance {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Accepts digits with at most one decimal point and an optional leading minus sign. Refuses
/// forms such as `1_000`, `+1` or `1e3` that `rust_decimal` or other parsers might accept.
fn check_format(text: &str) -> Result<(), AmountError> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let is_digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || !is_digits(whole) || !is_digits(fraction) {
        return Err(AmountError::Malformed(text.to_owned()));
    }
    // Trailing zeros change nothing: `1.50000` has one decimal place, not five.
    if fraction.trim_end_matches('0').len() > N_DECIMAL_PLACES as usize {
        return Err(AmountError::TooPrecise(text.to_owned()));
    }
    Ok(())
}

/// `text` without the zeros ending its fraction, which could exceed the 28 decimal places
/// `Decimal` holds.
fn trim_trailing_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0')
    } else {
        text
    }
}

/// `value` rescaled to `DECIMAL_PLACES`, or `None` if it is too large to keep them.
fn fix_scale(mut value: Decimal) -> Option<Decimal> {
    value.rescale(N_DECIMAL_PLACES);
    filter_by_scale(value)
}

/// `value` if it still has `DECIMAL_PLACES`, which `rust_decimal` drops when it overflows.
fn filter_by_scale(value: Decimal) -> Option<Decimal> {
    (value.scale() == N_DECIMAL_PLACES).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The largest value with four decimal places: 2^96 - 1 ten-thousandths.
    const MAX: &str = "7922816251426433759354395.0335";

    fn amount(text: &str) -> Amount {
        text.parse().unwrap()
    }

    fn balance(text: &str) -> Balance {
        Balance(fix_scale(Decimal::from_str_exact(text).unwrap()).unwrap())
    }

    #[test]
    fn parses_up_to_four_decimal_places() {
        for (text, expected) in [
            ("1", "1.0000"),
            ("1.0", "1.0000"),
            ("1.2345", "1.2345"),
            ("0.0001", "0.0001"),
            ("1.", "1.0000"),
            ("007", "7.0000"),
            (MAX, MAX),
        ] {
            assert_eq!(Balance::from(amount(text)).to_string(), expected, "{text}");
        }
    }

    #[test]
    fn refuses_text_that_is_not_a_plain_decimal() {
        for text in [
            "", "-", ".", ".5", "abc", "1e3", "+1", "1_000", "1,5", " 1", "1.2.3", "--1", "0x10",
        ] {
            assert_eq!(
                text.parse::<Amount>(),
                Err(AmountError::Malformed(text.into())),
                "{text}"
            );
        }
    }

    #[test]
    fn accepts_trailing_zeros_beyond_four_decimal_places() {
        let many_zeros = format!("2.{}", "0".repeat(40));
        let max_with_zeros = format!("{MAX}000");
        for (text, expected) in [
            ("1.50000", "1.5000"),
            ("1.234500", "1.2345"),
            ("100.000000", "100.0000"),
            (&many_zeros, "2.0000"),
            (&max_with_zeros, MAX),
        ] {
            assert_eq!(Balance::from(amount(text)).to_string(), expected, "{text}");
        }
    }

    #[test]
    fn refuses_more_than_four_decimal_places() {
        for text in ["1.23456", "0.00001", "1.000010"] {
            assert_eq!(
                text.parse::<Amount>(),
                Err(AmountError::TooPrecise(text.into()))
            );
        }
    }

    #[test]
    fn refuses_zero_and_negative_amounts() {
        for text in ["0", "0.0000", "0.00000", "-0", "-1", "-0.0001", "-1.50000"] {
            assert_eq!(
                text.parse::<Amount>(),
                Err(AmountError::NotPositive(text.into()))
            );
        }
    }

    #[test]
    fn refuses_amounts_just_beyond_the_largest() {
        for text in [
            "7922816251426433759354395.0336",
            "7922816251426433759354396",
            "79228162514264337593543950336",
            "100000000000000000000000000000000",
        ] {
            assert_eq!(
                text.parse::<Amount>(),
                Err(AmountError::TooLarge(text.into()))
            );
        }
    }

    #[test]
    fn keeps_every_digit_of_amounts_too_long_for_a_float() {
        let text = "12345678901234.5678";
        assert_eq!(Balance::from(amount(text)).to_string(), text);
    }

    #[test]
    fn adds_and_subtracts_exactly() {
        let sum = balance("0.1").checked_add(balance("0.2")).unwrap();
        assert_eq!(sum.to_string(), "0.3000");
        let difference = balance("1").checked_sub(balance("1.0001")).unwrap();
        assert_eq!(difference.to_string(), "-0.0001");
    }

    #[test]
    fn refuses_sums_beyond_the_largest_balance() {
        let max = balance(MAX);
        assert_eq!(max.checked_add(balance("0")), Some(max));
        assert_eq!(max.checked_add(balance("0.0001")), None);
        assert_eq!(max.checked_add(max), None);
    }

    #[test]
    fn refuses_differences_beyond_the_smallest_balance() {
        let min = Balance::ZERO.checked_sub(balance(MAX)).unwrap();
        assert_eq!(min.to_string(), format!("-{MAX}"));
        assert_eq!(min.checked_sub(balance("0.0001")), None);
    }

    /// Guards against a `rust_decimal` change printing `-0.0000`.
    #[test]
    fn prints_zero_without_a_sign() {
        let zeros = [
            Balance::default(),
            balance("-8").checked_add(balance("8")).unwrap(),
            balance("8").checked_sub(balance("8")).unwrap(),
            Balance::ZERO.checked_sub(Balance::ZERO).unwrap(),
        ];
        for zero in zeros {
            assert_eq!(zero.to_string(), "0.0000");
        }
    }
}
