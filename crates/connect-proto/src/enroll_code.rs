//! The code a home node shows to join an account.
//!
//! A node that enrolls by code is given 16 symbols, `XXXX-XXXX-XXXX-XXXX`
//! (80 random bits). The first 8 of them are the *short code*: the control
//! server accepts it only from the network the node started enrolling from.
//! The full code is accepted from anywhere. Older servers hand out 8 symbols
//! only; such a code reads as a short code.

/// Symbols in a short code (`XXXX-XXXX`).
pub const SHORT_SYMBOLS: usize = 8;
/// Symbols in a full code (`XXXX-XXXX-XXXX-XXXX`).
pub const FULL_SYMBOLS: usize = 16;

/// A code as someone typed it, in its canonical form: upper case, in groups
/// of four joined by dashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnrollCode {
    /// The first 8 symbols, `XXXX-XXXX`.
    Short(String),
    /// All 16 symbols, `XXXX-XXXX-XXXX-XXXX`.
    Full(String),
}

impl EnrollCode {
    /// Reads a typed code. Case, spaces and dashes do not matter; anything
    /// with neither 8 nor 16 letters and digits is `None`.
    pub fn parse(input: &str) -> Option<Self> {
        let symbols: Vec<char> = input
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        match symbols.len() {
            SHORT_SYMBOLS => Some(Self::Short(grouped(&symbols))),
            FULL_SYMBOLS => Some(Self::Full(grouped(&symbols))),
            _ => None,
        }
    }

    /// The canonical form.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Short(code) | Self::Full(code) => code,
        }
    }

    /// The short code: the code itself, or the first 8 symbols of a full one.
    pub fn short(&self) -> &str {
        match self {
            Self::Short(code) => code,
            // Two groups of four and the dash between them, all ASCII.
            Self::Full(code) => code.get(..SHORT_SYMBOLS + 1).unwrap_or(code),
        }
    }

    pub fn is_full(&self) -> bool {
        matches!(self, Self::Full(_))
    }
}

/// `ABCDEFGH` as `ABCD-EFGH`.
fn grouped(symbols: &[char]) -> String {
    let mut code = String::with_capacity(symbols.len() + symbols.len() / 4);
    for (index, symbol) in symbols.iter().enumerate() {
        if index > 0 && index % 4 == 0 {
            code.push('-');
        }
        code.push(*symbol);
    }
    code
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn typed_codes() {
        assert_eq!(
            EnrollCode::parse(" abcd efgh "),
            Some(EnrollCode::Short("ABCD-EFGH".into()))
        );
        assert_eq!(
            EnrollCode::parse("AbCd-EfGh"),
            Some(EnrollCode::Short("ABCD-EFGH".into()))
        );
        let full = EnrollCode::parse("abcd-efgh-jkmn-pqrs").unwrap();
        assert_eq!(full.as_str(), "ABCD-EFGH-JKMN-PQRS");
        assert_eq!(full.short(), "ABCD-EFGH");
        assert!(full.is_full());
        assert_eq!(
            EnrollCode::parse("ABCDEFGHJKMNPQRS"),
            Some(EnrollCode::Full("ABCD-EFGH-JKMN-PQRS".into()))
        );
        assert_eq!(
            EnrollCode::parse("ABCD--EFGH  JKMN-PQRS-"),
            Some(EnrollCode::Full("ABCD-EFGH-JKMN-PQRS".into()))
        );
        for wrong in ["", "ABC", "ABCD-EFG", "ABCD-EFGH-J", "ABCD-EFGH-JKMN-PQRST"] {
            assert_eq!(EnrollCode::parse(wrong), None, "{wrong}");
        }
    }
}
