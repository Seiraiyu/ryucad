//! SPICE numbers (ryueda 12.B): a decimal with an optional exponent and
//! a scale suffix, as SPICE3's `INPevaluate` reads them. The mantissa is
//! read by Rust's `str::parse::<f64>` (correctly rounded) and then
//! multiplied by the scale, one rounding more, so the same text gives
//! the same bits everywhere.

/// The scale the suffix at the start of `rest` names (1 without one):
/// `meg` and `mil` before `m`, which is SPICE's milli, never mega. Case doesn't
/// matter; `µ` (Latin-1 0xB5, read as U+00B5) is micro.
fn suffix(rest: &str) -> f64 {
    let lower: String = rest
        .chars()
        .take(3)
        .collect::<String>()
        .to_ascii_lowercase();
    if lower.starts_with("meg") {
        return 1e6;
    }
    if lower.starts_with("mil") {
        return 25.4e-6;
    }
    match lower.chars().next() {
        Some('t') => 1e12,
        Some('g') => 1e9,
        Some('k') => 1e3,
        Some('m') => 1e-3,
        Some('u') | Some('\u{b5}') => 1e-6,
        Some('n') => 1e-9,
        Some('p') => 1e-12,
        Some('f') => 1e-15,
        _ => 1.0,
    }
}

/// A letter SPICE ignores after a number: ASCII letters and `µ`.
fn is_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '\u{b5}'
}

/// The number at the start of `s` and the length in bytes it takes,
/// trailing letters included (`10pF`, `1kohm`, `5V`): an optional sign,
/// digits with an optional decimal point (at least one digit), an
/// optional exponent, an optional scale suffix, then any letters.
/// `None` when `s` doesn't start with a number.
pub fn prefix(s: &str) -> Option<(f64, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    // An exponent only when digits follow it: `1e` is 1 with a letter.
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    let mantissa: f64 = s[..i].parse().ok()?;
    let rest = &s[i..];
    let scale = suffix(rest);
    let mut end = i;
    for c in rest.chars() {
        if !is_letter(c) {
            break;
        }
        end += c.len_utf8();
    }
    Some((mantissa * scale, end))
}

/// `s` as a SPICE number, all of it: `None` without a digit, or when
/// anything but letters follows the number.
pub fn number(s: &str) -> Option<f64> {
    match prefix(s) {
        Some((v, n)) if n == s.len() => Some(v),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_suffix_scales() {
        let cases = [
            ("1t", 1e12),
            ("1G", 1e9),
            ("1meg", 1e6),
            ("1MEG", 1e6),
            ("1k", 1e3),
            ("1m", 1e-3),
            ("1M", 1e-3),
            ("1mil", 25.4e-6),
            ("1u", 1e-6),
            ("1\u{b5}", 1e-6),
            ("1n", 1e-9),
            ("1p", 1e-12),
            ("1f", 1e-15),
            ("1", 1.0),
        ];
        for (s, v) in cases {
            assert_eq!(number(s), Some(v), "{s}");
        }
    }

    #[test]
    fn the_mantissa_is_parsed_then_scaled() {
        assert_eq!(number("2.2u"), Some(2.2 * 1e-6));
        assert_eq!(number(".5"), Some(0.5));
        assert_eq!(number("5."), Some(5.0));
        assert_eq!(number("1e-3k"), Some(1e-3 * 1e3));
        assert_eq!(number("-3V"), Some(-3.0));
        assert_eq!(number("+4.7E+3"), Some(4.7e3));
        assert_eq!(number("10pF"), Some(10.0 * 1e-12));
        assert_eq!(number("1kohm"), Some(1e3));
        assert_eq!(number("1e"), Some(1.0));
    }

    #[test]
    fn garbage_is_not_a_number() {
        for s in [
            "", "k", "-", ".", "e3", "abc", "1.2.3", "1k)", "1_000", "--1",
        ] {
            assert_eq!(number(s), None, "{s:?}");
        }
    }

    #[test]
    fn a_prefix_says_how_much_it_took() {
        assert_eq!(prefix("2k*x"), Some((2e3, 2)));
        assert_eq!(prefix("1.5meg)"), Some((1.5e6, 6)));
        assert_eq!(prefix("x"), None);
    }
}
