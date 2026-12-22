//! Password generator and strength estimate, ported from `src/utils.js` of
//! Kivarion 1.8. Randomness comes from the operating system (`getrandom`,
//! which is `getentropy` on macOS); indices are drawn by rejection sampling,
//! so no character is favoured.
use crate::{Error, Result};
use zeroize::Zeroizing;

pub const SYMBOLS: &str = "!@#$%^&*()_+-=[]{}|;:,.<>?";
pub const MIN_LENGTH: u32 = 4;
pub const MAX_LENGTH: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasswordOptions {
    pub length: u32,
    pub upper: bool,
    pub lower: bool,
    pub digits: bool,
    pub symbols: bool,
    /// Leaves out characters that are easy to confuse: I, O, l, 0 and 1.
    pub exclude_similar: bool,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: 20,
            upper: true,
            lower: true,
            digits: true,
            symbols: true,
            exclude_similar: true,
        }
    }
}

impl PasswordOptions {
    fn classes(&self) -> Vec<&'static str> {
        let similar = self.exclude_similar;
        let mut classes = Vec::new();
        if self.upper {
            classes.push(if similar {
                "ABCDEFGHJKLMNPQRSTUVWXYZ"
            } else {
                "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
            });
        }
        if self.lower {
            classes.push(if similar {
                "abcdefghijkmnopqrstuvwxyz"
            } else {
                "abcdefghijklmnopqrstuvwxyz"
            });
        }
        if self.digits {
            classes.push(if similar { "23456789" } else { "0123456789" });
        }
        if self.symbols {
            classes.push(SYMBOLS);
        }
        classes
    }

    /// Bits of a password these options produce: length × log2(alphabet).
    pub fn entropy(&self) -> f64 {
        let size: usize = self.classes().iter().map(|c| c.len()).sum();
        if self.length == 0 || size == 0 {
            return 0.0;
        }
        f64::from(self.length) * (size as f64).log2()
    }
}

fn random_below(bound: usize) -> Result<usize> {
    let bound = u32::try_from(bound).map_err(|_| Error::Invalid)?;
    if bound == 0 {
        return Err(Error::Invalid);
    }
    let limit = u32::MAX - u32::MAX % bound;
    loop {
        let value = getrandom::u32().map_err(|_| Error::Access)?;
        if value < limit {
            return Ok((value % bound) as usize);
        }
    }
}

/// A new password with at least one character of every selected class.
pub fn generate(options: &PasswordOptions) -> Result<Zeroizing<String>> {
    let classes = options.classes();
    let length = options.length as usize;
    if classes.is_empty() || !(MIN_LENGTH..=MAX_LENGTH).contains(&options.length) {
        return Err(Error::Invalid);
    }
    let alphabet: Vec<u8> = classes.concat().into_bytes();
    let mut chars = Zeroizing::new(Vec::with_capacity(length));
    for class in &classes {
        chars.push(class.as_bytes()[random_below(class.len())?]);
    }
    while chars.len() < length {
        chars.push(alphabet[random_below(alphabet.len())?]);
    }
    for i in (1..chars.len()).rev() {
        let j = random_below(i + 1)?;
        chars.swap(i, j);
    }
    // Every byte comes from the ASCII alphabets above.
    Ok(Zeroizing::new(chars.iter().map(|&b| b as char).collect()))
}

/// A conservative estimate for any password: length × log2 of the classes
/// it draws from, counting each distinct non-ASCII character once.
pub fn entropy(password: &str) -> f64 {
    let chars: Vec<char> = password.chars().collect();
    if chars.is_empty() {
        return 0.0;
    }
    let mut size = 0usize;
    if chars.iter().any(char::is_ascii_lowercase) {
        size += 26;
    }
    if chars.iter().any(char::is_ascii_uppercase) {
        size += 26;
    }
    if chars.iter().any(char::is_ascii_digit) {
        size += 10;
    }
    if chars.iter().any(|c| c.is_ascii_punctuation() || *c == ' ') {
        size += 33;
    }
    let mut other: Vec<char> = chars
        .iter()
        .copied()
        .filter(|c| !(' '..='~').contains(c))
        .collect();
    other.sort_unstable();
    other.dedup();
    size += other.len();
    if size == 0 {
        return 0.0;
    }
    chars.len() as f64 * (size as f64).log2()
}

/// The label shown with an estimate; the thresholds of Kivarion 1.8.
pub fn strength(bits: f64) -> &'static str {
    match bits {
        b if b >= 100.0 => "Excellent",
        b if b >= 80.0 => "Strong",
        b if b >= 60.0 => "Good",
        b if b >= 40.0 => "Fair",
        _ => "Weak",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_selected_class_appears_and_nothing_else() {
        for _ in 0..200 {
            let options = PasswordOptions {
                length: 4,
                ..Default::default()
            };
            let password = generate(&options).unwrap();
            assert_eq!(password.len(), 4);
            assert!(password.chars().any(|c| c.is_ascii_uppercase()));
            assert!(password.chars().any(|c| c.is_ascii_lowercase()));
            assert!(password.chars().any(|c| c.is_ascii_digit()));
            assert!(password.chars().any(|c| SYMBOLS.contains(c)));
            assert!(!password.chars().any(|c| "IOl01".contains(c)));
        }
        let digits = PasswordOptions {
            length: 64,
            upper: false,
            lower: false,
            symbols: false,
            exclude_similar: false,
            ..Default::default()
        };
        assert!(
            generate(&digits)
                .unwrap()
                .chars()
                .all(|c| c.is_ascii_digit())
        );
    }

    #[test]
    fn impossible_options_are_refused() {
        let none = PasswordOptions {
            upper: false,
            lower: false,
            digits: false,
            symbols: false,
            ..Default::default()
        };
        assert_eq!(generate(&none).err(), Some(Error::Invalid));
        for length in [0, 3, 129] {
            let options = PasswordOptions {
                length,
                ..Default::default()
            };
            assert_eq!(generate(&options).err(), Some(Error::Invalid));
        }
    }

    #[test]
    fn output_is_spread_over_the_alphabet() {
        // 20 000 characters over 10 digits: each should appear about 2 000
        // times. A bias such as `random % n` on a small range would show.
        let options = PasswordOptions {
            length: 100,
            upper: false,
            lower: false,
            symbols: false,
            exclude_similar: false,
            ..Default::default()
        };
        let mut counts = [0u32; 10];
        for _ in 0..200 {
            for c in generate(&options).unwrap().chars() {
                counts[c.to_digit(10).unwrap() as usize] += 1;
            }
        }
        assert!(
            counts.iter().all(|&n| (1600..2400).contains(&n)),
            "{counts:?}"
        );
        let a = generate(&PasswordOptions::default()).unwrap();
        let b = generate(&PasswordOptions::default()).unwrap();
        assert_ne!(*a, *b);
    }

    #[test]
    fn estimates_match_kivarion_1_8() {
        assert_eq!(entropy(""), 0.0);
        assert!((entropy("aaaa") - 4.0 * 26f64.log2()).abs() < 1e-9);
        assert!((entropy("aA1!") - 4.0 * 95f64.log2()).abs() < 1e-9);
        assert!((entropy("ёё") - 2.0 * 1f64.log2()).abs() < 1e-9);
        let options = PasswordOptions::default();
        // 24 + 25 + 8 + 26 = 83 characters, 20 of them.
        assert!((options.entropy() - 20.0 * 83f64.log2()).abs() < 1e-9);
        assert_eq!(strength(options.entropy()), "Excellent");
        assert_eq!(strength(39.9), "Weak");
        assert_eq!(strength(60.0), "Good");
    }
}
