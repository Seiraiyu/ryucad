//! `where` (ryueda 18.D, question 2190): `ATTR OP VALUE`, joined by
//! `and` and `or` (`and` binds tighter), over a subject's attributes.
//! `OP` is `<`, `<=`, `=`, `!=`, `>=` or `>`. A quantity is read in the
//! attribute's dimension by `si::channel::quantity` (`3.6 V`, `100nF`); a
//! count is a bare integer (`pins >= 8`).

use ryu_doc::units::Dim;

/// What a subject knows of one attribute.
#[derive(Clone, Debug, PartialEq)]
pub enum Attr {
    Quantity(f64, Dim),
    Count(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Lt,
    Le,
    Eq,
    Ne,
    Ge,
    Gt,
}

/// One comparison.
#[derive(Clone, Debug, PartialEq)]
pub struct Cmp {
    pub attr: String,
    pub op: Op,
    pub value: String,
}

/// Alternatives (`or`), each a conjunction (`and`).
#[derive(Clone, Debug, PartialEq)]
pub struct Where(pub Vec<Vec<Cmp>>);

/// `text` split on the whole word `word`, each piece with its byte
/// offset in `text`.
fn split_word<'a>(text: &'a str, at: usize, word: &str) -> Vec<(usize, &'a str)> {
    let mut out = Vec::new();
    let mut start = 0;
    let b = text.as_bytes();
    let mut i = 0;
    while i + word.len() <= text.len() {
        let before = i == 0 || b[i - 1].is_ascii_whitespace();
        let after = i + word.len() == text.len() || b[i + word.len()].is_ascii_whitespace();
        if before && after && text[i..].starts_with(word) {
            out.push((at + start, &text[start..i]));
            start = i + word.len();
            i = start;
            continue;
        }
        i += 1;
    }
    out.push((at + start, &text[start..]));
    out
}

const OPS: [(&str, Op); 6] = [
    ("<=", Op::Le),
    (">=", Op::Ge),
    ("!=", Op::Ne),
    ("<", Op::Lt),
    (">", Op::Gt),
    ("=", Op::Eq),
];

fn cmp(piece: &str, at: usize) -> Result<Cmp, String> {
    let lead = piece.len() - piece.trim_start().len();
    let t = piece.trim();
    let at = at + lead;
    let name_len = t
        .bytes()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
        .count();
    let name = &t[..name_len];
    if name.is_empty() || !name.as_bytes()[0].is_ascii_lowercase() && name.as_bytes()[0] != b'_' {
        return Err(format!("expected an attribute at {at}"));
    }
    let rest = &t[name_len..];
    let pad = rest.len() - rest.trim_start().len();
    let rest = rest.trim_start();
    let op_at = at + name_len + pad;
    let Some((sym, op)) = OPS.iter().find(|(s, _)| rest.starts_with(s)) else {
        return Err(format!(
            "expected an operator (<, <=, =, !=, >=, >) at {op_at}"
        ));
    };
    let value = rest[sym.len()..].trim();
    if value.is_empty() || value.starts_with(['<', '>', '=', '!']) {
        return Err(format!("expected a value at {}", op_at + sym.len()));
    }
    Ok(Cmp {
        attr: name.to_owned(),
        op: *op,
        value: value.to_owned(),
    })
}

impl Where {
    /// The comparisons `text` writes, or why it doesn't (with a byte
    /// offset).
    pub fn parse(text: &str) -> Result<Where, String> {
        if text.trim().is_empty() {
            return Err("where can't be empty".into());
        }
        let mut any = Vec::new();
        for (at, alt) in split_word(text, 0, "or") {
            let mut all = Vec::new();
            for (at, c) in split_word(alt, at, "and") {
                all.push(cmp(c, at)?);
            }
            any.push(all);
        }
        Ok(Where(any))
    }

    /// Every attribute it names known to `dims` and every value read in
    /// that dimension (`None` for a count); else why not.
    pub fn check(&self, dims: &dyn Fn(&str) -> Option<Option<Dim>>) -> Result<(), String> {
        for c in self.0.iter().flatten() {
            let Some(dim) = dims(&c.attr) else {
                return Err(format!("{} isn't an attribute a rule can compare", c.attr));
            };
            let ok = match dim {
                Some(d) => crate::si::channel::quantity(&c.value, d).is_some(),
                None => c.value.parse::<i64>().is_ok(),
            };
            if !ok {
                return Err(format!("{} doesn't read as {}'s value", c.value, c.attr));
            }
        }
        Ok(())
    }

    /// `Some(true)` when some alternative holds wholly, `Some(false)`
    /// when none can, `None` where an unknown attribute decides it.
    pub fn eval(&self, attr: &dyn Fn(&str) -> Option<Attr>) -> Option<bool> {
        let mut unknown = false;
        for all in &self.0 {
            let mut ok = Some(true);
            for c in all {
                ok = match (ok, c.holds(attr)) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                };
            }
            match ok {
                Some(true) => return Some(true),
                None => unknown = true,
                Some(false) => {}
            }
        }
        if unknown { None } else { Some(false) }
    }
}

impl Cmp {
    /// Whether it holds of the attribute `attr` gives, `None` when the
    /// subject hasn't it or the value doesn't read in its dimension.
    pub fn holds(&self, attr: &dyn Fn(&str) -> Option<Attr>) -> Option<bool> {
        let (x, v) = match attr(&self.attr)? {
            Attr::Quantity(x, d) => (x, crate::si::channel::quantity(&self.value, d)?),
            Attr::Count(n) => (n as f64, self.value.parse::<i64>().ok()? as f64),
        };
        let eps = 1e-9 * x.abs().max(v.abs());
        Some(match self.op {
            Op::Lt => x < v - eps,
            Op::Le => x <= v + eps,
            Op::Eq => (x - v).abs() <= eps,
            Op::Ne => (x - v).abs() > eps,
            Op::Ge => x >= v - eps,
            Op::Gt => x > v + eps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(name: &str) -> Option<Attr> {
        match name {
            "voltage" => Some(Attr::Quantity(3.3, Dim::VOLTAGE)),
            "pins" => Some(Attr::Count(16)),
            _ => None,
        }
    }

    #[test]
    fn comparisons_read_units_and_join() {
        let w = Where::parse("voltage > 3.6 V or pins >= 8").unwrap();
        assert_eq!(w.eval(&attrs), Some(true));
        let w = Where::parse("voltage <= 3.3V and pins < 8").unwrap();
        assert_eq!(w.eval(&attrs), Some(false));
        assert_eq!(
            Where::parse("voltage = 3.3 V").unwrap().eval(&attrs),
            Some(true)
        );
        // An attribute the subject hasn't got is unknown, not false.
        assert_eq!(Where::parse("current > 1 A").unwrap().eval(&attrs), None);
        assert_eq!(
            Where::parse("current > 1 A or pins > 2")
                .unwrap()
                .eval(&attrs),
            Some(true)
        );
    }

    #[test]
    fn a_bad_where_says_where() {
        let e = Where::parse("voltage >> 3 V").unwrap_err();
        assert!(e.contains("value at 9"), "{e}");
        let e = Where::parse("voltage ~ 3 V").unwrap_err();
        assert!(e.contains("at 8"), "{e}");
        let dims = |n: &str| match n {
            "voltage" => Some(Some(Dim::VOLTAGE)),
            "pins" => Some(None),
            _ => None,
        };
        let w = Where::parse("voltage > 3 furlongs").unwrap();
        assert!(w.check(&dims).is_err());
        assert!(Where::parse("pins > 2.5").unwrap().check(&dims).is_err());
        assert!(Where::parse("colour = red").unwrap().check(&dims).is_err());
        assert!(
            Where::parse("voltage > 3.6 V")
                .unwrap()
                .check(&dims)
                .is_ok()
        );
    }
}
