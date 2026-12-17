//! A stable name: the 128-bit value ryukei derives for a face, edge or
//! vertex, and that ryucad's files store in references. This crate holds
//! only the value, so readers of files need no kernel (ryucad 48). How a
//! name is derived is ryukei's (`ryukei::name::Derive`), and
//! `ryukei::name::Name` is this type.

use core::fmt;

/// A stable 128-bit name. Compared only by value.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(u128);

impl Name {
    pub fn to_u128(self) -> u128 {
        self.0
    }

    /// A caller's 128-bit key (or an ordinal) as a name, to serve as a
    /// parent. Sweeps name their entities from the caller's segment and
    /// loop keys this way, so a caller can derive the same names to tell
    /// which key an entity came from.
    pub fn from_u128(x: u128) -> Self {
        Self(x)
    }

    /// A name from its text: exactly the 32 lowercase hex digits that
    /// `Display` writes, and nothing else.
    pub fn parse_hex(s: &str) -> Option<Name> {
        let hex = s.len() == 32 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        hex.then(|| u128::from_str_radix(s, 16).ok().map(Name))
            .flatten()
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Name({:032x})", self.0)
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: u128 = 0x230a95de0113977e565e67b9356eeaf5;

    #[test]
    fn text_is_32_lowercase_hex_digits() {
        let n = Name::from_u128(X);
        assert_eq!(n.to_u128(), X);
        assert_eq!(n.to_string(), "230a95de0113977e565e67b9356eeaf5");
        assert_eq!(format!("{n:?}"), "Name(230a95de0113977e565e67b9356eeaf5)");
        assert_eq!(
            Name::from_u128(1).to_string(),
            "00000000000000000000000000000001"
        );
        assert_eq!(Name::parse_hex(&n.to_string()), Some(n));
    }

    #[test]
    fn only_the_written_form_parses() {
        for bad in [
            "",
            "0",
            "230A95DE0113977E565E67B9356EEAF5",
            "+30a95de0113977e565e67b9356eeaf5",
            " 30a95de0113977e565e67b9356eeaf5",
            "g30a95de0113977e565e67b9356eeaf5",
            "230a95de0113977e565e67b9356eeaf50",
        ] {
            assert_eq!(Name::parse_hex(bad), None, "{bad:?}");
        }
    }
}
