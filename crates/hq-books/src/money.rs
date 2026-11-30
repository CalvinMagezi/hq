//! Money is an integer count of minor units (cents). It becomes a decimal string only at the note
//! boundary, and back again with checked arithmetic, so no float ever touches an amount here.

use crate::error::Error;

// Why 10^13: the Suite adds the written decimals as f64 and shows 15 significant digits, so this leaves headroom for float error.
/// Largest single amount, in minor units.
pub const MAX_MINOR: i64 = 10_000_000_000_000;
/// Largest sum of absolute amounts in one ledger, in minor units. See [`MAX_MINOR`].
pub const MAX_TOTAL: u64 = 10_000_000_000_000;

/// Column types the Suite already knows. A currency named like one would change what `types=` means.
const RESERVED_TYPES: &[&str] = &["text", "int", "num", "bool", "date", "pct"];

/// A currency code the Suite can format and how many digits follow the point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Currency {
    code: String,
    digits: u8,
}

impl Currency {
    /// `code` is three lowercase ASCII letters; `digits` is 0 to 4.
    pub fn new(code: &str, digits: u8) -> Result<Self, Error> {
        let ok = code.len() == 3 && code.bytes().all(|b| b.is_ascii_lowercase());
        if !ok || digits > 4 || RESERVED_TYPES.contains(&code) {
            return Err(Error::BadInput("currency"));
        }
        Ok(Self {
            code: code.to_string(),
            digits,
        })
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn digits(&self) -> u8 {
        self.digits
    }
}

impl Default for Currency {
    fn default() -> Self {
        Self {
            code: "usd".into(),
            digits: 2,
        }
    }
}

fn scale(digits: u8) -> i64 {
    10i64.pow(u32::from(digits))
}

/// `1250` with 2 digits is `12.50`; `-5` is `-0.05`. Exact, no rounding.
pub fn format_minor(minor: i64, digits: u8) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    if digits == 0 {
        return format!("{sign}{abs}");
    }
    let s = scale(digits).unsigned_abs();
    format!(
        "{sign}{}.{:0width$}",
        abs / s,
        abs % s,
        width = usize::from(digits)
    )
}

/// The reverse of [`format_minor`]. Rejects a stray character, an exponent, too many decimals, and
/// anything that does not fit.
pub fn parse_minor(text: &str, digits: u8) -> Result<i64, Error> {
    let bad = Error::BadInput("amount");
    let (neg, body) = match text.trim().strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.trim()),
    };
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    let digits_only = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits_only(whole) || !digits_only(frac) || frac.len() > digits.into() {
        return Err(bad);
    }
    let whole: i64 = whole.parse().map_err(|_| Error::Overflow)?;
    let frac_val: i64 = if frac.is_empty() {
        0
    } else {
        let padded = format!("{frac:0<width$}", width = usize::from(digits));
        padded.parse().map_err(|_| Error::Overflow)?
    };
    let minor = whole
        .checked_mul(scale(digits))
        .and_then(|w| w.checked_add(frac_val))
        .ok_or(Error::Overflow)?;
    Ok(if neg { -minor } else { minor })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses_exactly() {
        assert_eq!(format_minor(1250, 2), "12.50");
        assert_eq!(format_minor(-5, 2), "-0.05");
        assert_eq!(format_minor(7, 0), "7");
        for v in [0, 1, -1, 99, 100, -12_345_678, MAX_MINOR] {
            assert_eq!(parse_minor(&format_minor(v, 2), 2).unwrap(), v);
        }
        assert_eq!(parse_minor("12.5", 2).unwrap(), 1250);
    }

    #[test]
    fn refuses_what_it_would_have_to_guess() {
        for bad in [
            "", "-", ".5", "1.234", "1e3", "1,000", "abc", "--1", "1.2.3",
        ] {
            assert!(parse_minor(bad, 2).is_err(), "{bad}");
        }
        assert!(matches!(
            parse_minor("99999999999999999999", 2),
            Err(Error::Overflow)
        ));
        assert!(matches!(
            parse_minor("9223372036854775807", 2),
            Err(Error::Overflow)
        ));
    }

    #[test]
    fn currency_is_checked() {
        assert!(Currency::new("usd", 2).is_ok());
        for (c, d) in [("US", 2), ("USD", 2), ("us1", 2), ("usd", 5)] {
            assert!(Currency::new(c, d).is_err());
        }
    }

    #[test]
    fn a_currency_cannot_be_named_like_a_suite_column_type() {
        for code in RESERVED_TYPES {
            assert!(Currency::new(code, 2).is_err(), "{code}");
        }
        for code in ["int", "num", "pct"] {
            assert!(matches!(
                Currency::new(code, 0),
                Err(Error::BadInput("currency"))
            ));
        }
        assert!(Currency::new("ugx", 0).is_ok());
    }
}
