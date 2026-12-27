//! Rules for bank cards. A card is known by its template marker alone, never
//! by the names of its fields.
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Field {
    pub key: &'static str,
    pub secret: bool,
    pub placeholder: &'static str,
}

const fn field(key: &'static str, secret: bool, placeholder: &'static str) -> Field {
    Field {
        key,
        secret,
        placeholder,
    }
}

pub const NUMBER: &str = "Card Number";
pub const EXPIRY: &str = "Expiry Date";
pub const FIELDS: [Field; 6] = [
    field("Cardholder", false, ""),
    field(NUMBER, true, "1234 5678 9012 3456"),
    field(EXPIRY, false, "MM/YY"),
    field("CVV/CVC", true, ""),
    field("PIN", true, ""),
    field("Bank", false, ""),
];
const MAX_DIGITS: usize = 19;
const MIN_DIGITS: usize = 12;

/// Digits, spaces and dashes only: anything else is kept as typed.
fn plain(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-'))
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Groups of four for reading; leading zeros stay.
pub fn format_number(value: &str) -> String {
    if !plain(value) {
        return value.to_owned();
    }
    let mut out = String::new();
    for (i, digit) in digits(value).chars().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push(' ');
        }
        out.push(digit);
    }
    out
}

/// While typing: at most 19 digits, grouped.
pub fn number_input(value: &str) -> String {
    if !plain(value) {
        return value.to_owned();
    }
    let mut digits = digits(value);
    digits.truncate(MAX_DIGITS);
    format_number(&digits)
}

/// What a payment form expects: the digits alone.
pub fn number_for_copy(value: String) -> String {
    if plain(&value) { digits(&value) } else { value }
}

fn passes_luhn(digits: &str) -> bool {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let digit = u32::from(b - b'0');
            match (i % 2, digit * 2) {
                (0, _) => digit,
                (_, twice) if twice > 9 => twice - 9,
                (_, twice) => twice,
            }
        })
        .sum();
    !digits.is_empty() && sum.is_multiple_of(10)
}

fn number(text: &str) -> Option<u32> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// Month and two digit year of a strict `MM/YY`.
fn expiry(value: &str) -> Option<(u32, u32)> {
    let (month, year) = value.split_once('/')?;
    if month.len() != 2 || year.len() != 2 {
        return None;
    }
    let month = number(month)?;
    (1..=12).contains(&month).then_some((month, number(year)?))
}

/// `8/29`, `08-2029` and `0829` become `08/29`; `None` when it is no date.
pub fn normalize_expiry(value: &str) -> Option<String> {
    let text = value.trim();
    let (month, year) = match text.split_once(['/', '.', '-']) {
        Some((month, year)) => (month.trim_end(), year.trim_start()),
        None if text.is_ascii() && matches!(text.len(), 4 | 6) => text.split_at(2),
        None => return None,
    };
    let year = match year.len() {
        2 => year,
        4 => year.strip_prefix("20")?,
        _ => return None,
    };
    let (m, y) = (number(month)?, number(year)?);
    (month.len() <= 2 && (1..=12).contains(&m)).then(|| format!("{m:02}/{y:02}"))
}

/// Year and month now, by the civil calendar in UTC.
pub fn this_month() -> (i64, u32) {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    month_of((seconds / 86_400) as i64)
}

/// From days since 1970, by eras of 400 years that begin in March.
fn month_of(days: i64) -> (i64, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let shifted = (5 * doy + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    (yoe + era * 400 + i64::from(month <= 2), month as u32)
}

/// Blocks saving: an expiry date that is not MM/YY.
pub fn error(key: &str, value: &str) -> Option<&'static str> {
    (key == EXPIRY && !value.is_empty() && expiry(value).is_none())
        .then_some("Use the MM/YY format, e.g. 08/29.")
}

/// Shown, but saving is still allowed.
pub fn warning(key: &str, value: &str, now: (i64, u32)) -> Option<&'static str> {
    if key == NUMBER && !value.is_empty() && plain(value) {
        let digits = digits(value);
        if digits.len() < MIN_DIGITS {
            return Some("This card number looks too short. You can still save it.");
        }
        if !passes_luhn(&digits) {
            return Some(
                "This card number fails the Luhn check. Look for a typo. You can still save it.",
            );
        }
    }
    if key == EXPIRY {
        let normal = normalize_expiry(value)?;
        let (month, year) = expiry(&normal)?;
        if (2000 + i64::from(year), month) < now {
            return Some("This card has expired.");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_leading_zeros() {
        assert_eq!(format_number("0004111111111111"), "0004 1111 1111 1111");
        assert_eq!(format_number("0012-34567890"), "0012 3456 7890");
        assert_eq!(format_number("12ab"), "12ab");
        assert_eq!(
            number_input("00041111111111112222"),
            "0004 1111 1111 1111 222"
        );
        assert_eq!(
            number_for_copy("0004 1111-1111 1111".into()),
            "0004111111111111"
        );
        assert_eq!(number_for_copy("ask me".into()), "ask me");
        assert!(passes_luhn("4111111111111111") && !passes_luhn("4111111111111112"));
    }

    #[test]
    fn expiry_dates() {
        for (typed, normal) in [
            ("8/29", Some("08/29")),
            ("08-2031", Some("08/31")),
            ("0829", Some("08/29")),
            ("082029", Some("08/29")),
            (" 8 . 05 ", Some("08/05")),
            ("13/29", None),
            ("08/1999", None),
            ("008/29", None),
            ("+8/29", None),
            ("ы8/29", None),
            ("ыы", None),
            ("", None),
        ] {
            assert_eq!(normalize_expiry(typed).as_deref(), normal, "{typed:?}");
        }
        assert!(error(EXPIRY, "8/29").is_some());
        assert!(error(EXPIRY, "").is_none() && error(EXPIRY, "08/29").is_none());
        assert_eq!(month_of(0), (1970, 1));
        assert_eq!(month_of(19_782), (2024, 2), "29 February 2024");
        assert_eq!(month_of(19_783), (2024, 3));
        assert_eq!(month_of(20_818), (2026, 12), "31 December 2026");
    }

    #[test]
    fn warnings_do_not_block() {
        let now = (2027, 6);
        assert_eq!(
            warning(EXPIRY, "05/27", now),
            Some("This card has expired.")
        );
        assert!(warning(EXPIRY, "06/27", now).is_none());
        assert!(warning(NUMBER, "1234", now).unwrap().contains("too short"));
        assert!(
            warning(NUMBER, "4111 1111 1111 1112", now)
                .unwrap()
                .contains("Luhn")
        );
        assert!(warning(NUMBER, "4111 1111 1111 1111", now).is_none());
        assert!(error(NUMBER, "1234").is_none());
    }
}
