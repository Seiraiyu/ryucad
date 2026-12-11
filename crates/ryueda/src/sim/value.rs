//! A component's value as a built-in model reads it: a `ryu-doc`
//! electrical literal, else a value as people write it (`100k`, `4k7`,
//! `2R2`, `1meg`), case-sensitive: `m` milli, `M` mega. SPICE's own
//! case-insensitive `M` is never read on a component.

use ryu_doc::units::Dim;
use ryueda_parts::dec::Dec;

const PREFIXES: [(&str, i32); 13] = [
    ("meg", 6),
    ("Meg", 6),
    ("MEG", 6),
    ("p", -12),
    ("n", -9),
    ("u", -6),
    ("\u{b5}", -6),
    ("\u{3bc}", -6),
    ("m", -3),
    ("k", 3),
    ("K", 3),
    ("M", 6),
    ("G", 9),
];

fn prefix(s: &str) -> Option<(i32, usize)> {
    PREFIXES
        .iter()
        .find(|(p, _)| s.starts_with(p))
        .map(|(p, e)| (*e, p.len()))
}

/// Whether `rest` is nothing or the unit of `dim`.
fn unit_ok(rest: &str, dim: Dim) -> bool {
    let units: &[&str] = if dim == Dim::RESISTANCE {
        &["", "R", "r", "Ohm", "ohm", "OHM", "\u{3a9}", "\u{2126}"]
    } else if dim == Dim::CAPACITANCE {
        &["", "F", "f"]
    } else if dim == Dim::INDUCTANCE {
        &["", "H", "h"]
    } else if dim == Dim::VOLTAGE {
        &["", "V", "v"]
    } else if dim == Dim::CURRENT {
        &["", "A", "a"]
    } else {
        &[""]
    };
    units.contains(&rest.trim())
}

/// The exact value of `text` in `dim`'s SI unit, or `None`.
pub fn read(text: &str, dim: Dim) -> Option<Dec> {
    if let Some(d) = ryueda_parts::param::quantity(text, dim) {
        return Some(d);
    }
    let t = text.trim();
    let end = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, rest) = t.split_at(end);
    if num.matches('.').count() > 1 || num == "." {
        return None;
    }
    if num.is_empty() {
        // `R47`: a leading R is ohms' point.
        let r = rest.strip_prefix(['R', 'r'])?;
        if dim != Dim::RESISTANCE || r.is_empty() || !r.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return Dec::parse(&format!("0.{r}"));
    }
    let r_point = dim == Dim::RESISTANCE
        && rest.starts_with(['R', 'r'])
        && rest[1..].bytes().next().is_some_and(|b| b.is_ascii_digit());
    let (exp, used) = match prefix(rest) {
        Some(p) => p,
        None if r_point => (0, 1),
        None => (0, 0),
    };
    let after = &rest[used..];
    let frac_end = after
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after.len());
    let (frac, tail) = after.split_at(frac_end);
    // The letter is the point only between digits, in a number without one.
    if !frac.is_empty() && (used == 0 || num.contains('.')) {
        return None;
    }
    if !unit_ok(tail, dim) {
        return None;
    }
    let digits = if frac.is_empty() {
        num.to_owned()
    } else {
        format!("{num}.{frac}")
    };
    Dec::parse(&digits)?.shift(exp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_doc::units::Dim;

    /// A decimal as (mantissa, exponent) with its trailing zeros taken
    /// into the exponent, so equal values compare equal.
    fn si(text: &str, dim: Dim) -> Option<(i128, i32)> {
        read(text, dim).map(|d| {
            let (mut m, mut e) = (d.mantissa(), d.exp());
            while m != 0 && m % 10 == 0 {
                m /= 10;
                e += 1;
            }
            (m, e)
        })
    }

    #[test]
    fn values_as_people_write_them() {
        let r = Dim::RESISTANCE;
        for (text, want) in [
            ("4.7 kOhm", (47, 2)),
            ("100k", (1, 5)),
            ("4k7", (47, 2)),
            ("4K7", (47, 2)),
            ("2R2", (22, -1)),
            ("R47", (47, -2)),
            ("10R", (1, 1)),
            ("1M", (1, 6)),
            ("1meg", (1, 6)),
            ("1m", (1, -3)),
            ("10", (1, 1)),
            ("10 Ohm", (1, 1)),
            ("1.5k\u{3a9}", (15, 2)),
        ] {
            assert_eq!(si(text, r), Some(want), "{text}");
        }
        assert!(si("100nF", Dim::CAPACITANCE).is_some());
        assert!(si("4n7", Dim::CAPACITANCE).is_some());
        assert!(si("2.2u", Dim::INDUCTANCE).is_some());
        assert!(si("3.3", Dim::VOLTAGE).is_some());
        for bad in ["R", "", "4k7k", "1.2k3", "10 F", "abc", "k", "4.7.1", "."] {
            assert!(si(bad, r).is_none(), "{bad} reads");
        }
    }
}
