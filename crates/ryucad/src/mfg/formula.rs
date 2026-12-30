//! A profile's formula as a limit ryumfg can bound: sums of measured
//! variables with factors, lengths, `min` and `max`. Anything in which a
//! larger variable could lower the limit is refused, naming the part of
//! the formula at fault.

use crate::error::{Code, Error, Result};
use crate::expr::{Expr, Part, View};
use crate::units::Dim;
use ryukei::interval::Interval;
use ryumfg::{Limit, Var};

/// What part of a formula comes to.
enum Low {
    /// A plain number.
    Number(Interval),
    Limit(Limit),
}

/// A literal's value: within three roundings (the decimal's, its unit's
/// and their product's) of what was written.
fn about(x: f64) -> Interval {
    let mut i = Interval::point(x);
    for _ in 0..3 {
        i = i * Interval::point(1.0);
    }
    i
}

/// `text` as a limit in metres.
pub fn limit(text: &str) -> Result<Limit> {
    let e = Expr::parse(text)?;
    match lower(e.root(), e.text())? {
        Low::Limit(l) => Ok(l),
        Low::Number(_) => Err(fault(e.root(), e.text(), "a limit is a length")),
    }
}

fn fault(at: Part, whole: &str, why: &str) -> Error {
    let at = at.text();
    Error::new(Code::InvalidQuantity, format!("{whole}: {why} (at {at})"))
        .with("value", whole)
        .with("at", at)
}

/// `l` times `k`, at least zero.
fn times(l: Limit, k: Interval) -> Limit {
    let all = |ls: Vec<Limit>| ls.into_iter().map(|l| times(l, k)).collect();
    match l {
        Limit::Length(x) => Limit::Length(x * k),
        Limit::Times(v, f) => Limit::Times(v, f * k),
        Limit::Sum(ls) => Limit::Sum(all(ls)),
        Limit::Min(ls) => Limit::Min(all(ls)),
        Limit::Max(ls) => Limit::Max(all(ls)),
        Limit::Table(_) => unreachable!("a formula makes no table"),
    }
}

fn lower(p: Part, whole: &str) -> Result<Low> {
    let bad = |why: &str| Err(fault(p, whole, why));
    let go = |x: Part| lower(x, whole);
    const MIX: &str = "a number and a length don't add or compare";
    Ok(match p.view()? {
        View::Literal(v) if v.dim == Dim::NUMBER => Low::Number(about(v.x)),
        View::Literal(v) if v.dim == Dim::LENGTH => Low::Limit(Limit::Length(about(v.x))),
        View::Literal(_) => return bad("a limit is made of lengths and numbers"),
        View::Name(n) => match Var::ALL.into_iter().find(|v| v.name() == n) {
            Some(v) => Low::Limit(Limit::Times(v, Interval::point(1.0))),
            None => return bad("a formula reads depth, diameter, thickness or radius"),
        },
        View::Neg(x) => match go(x)? {
            Low::Number(x) => Low::Number(-x),
            Low::Limit(Limit::Length(x)) => Low::Limit(Limit::Length(-x)),
            Low::Limit(_) => return bad("a measured value can't be subtracted"),
        },
        View::Add(a, b) => match (go(a)?, go(b)?) {
            (Low::Number(a), Low::Number(b)) => Low::Number(a + b),
            (Low::Limit(a), Low::Limit(b)) => Low::Limit(Limit::Sum(vec![a, b])),
            _ => return bad(MIX),
        },
        View::Sub(a, b) => match (go(a)?, go(b)?) {
            (Low::Number(a), Low::Number(b)) => Low::Number(a - b),
            (Low::Limit(a), Low::Limit(Limit::Length(b))) => {
                Low::Limit(Limit::Sum(vec![a, Limit::Length(-b)]))
            }
            (Low::Limit(_), Low::Limit(_)) => return bad("a measured value can't be subtracted"),
            _ => return bad(MIX),
        },
        View::Mul(a, b) => match (go(a)?, go(b)?) {
            (Low::Number(a), Low::Number(b)) => Low::Number(a * b),
            (Low::Number(k), Low::Limit(l)) | (Low::Limit(l), Low::Number(k)) => {
                if k.lo() <= 0.0 {
                    return bad("a factor must be above zero");
                }
                Low::Limit(times(l, k))
            }
            _ => return bad("two lengths can't be multiplied"),
        },
        View::Div(a, b) => match (go(a)?, go(b)?) {
            (a, Low::Number(k)) if k.lo() > 0.0 => {
                let k = Interval::point(1.0).checked_div(k).expect("above zero");
                match a {
                    Low::Number(a) => Low::Number(a * k),
                    Low::Limit(l) => Low::Limit(times(l, k)),
                }
            }
            _ => return bad("a formula divides only by a number above zero"),
        },
        View::Call(f @ ("min" | "max"), args) => {
            let (mut numbers, mut limits) = (Vec::new(), Vec::new());
            for a in args {
                match go(a)? {
                    Low::Number(x) => numbers.push(x),
                    Low::Limit(l) => limits.push(l),
                }
            }
            let pick = if f == "min" {
                Interval::min
            } else {
                Interval::max
            };
            match (numbers.into_iter().reduce(pick), limits.is_empty()) {
                (Some(x), true) => Low::Number(x),
                (None, false) if f == "min" => Low::Limit(Limit::Min(limits)),
                (None, false) => Low::Limit(Limit::Max(limits)),
                _ => return bad(MIX),
            }
        }
        View::Call(..) | View::Pow(..) => {
            return bad("a formula takes sums, factors, min and max only");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::Val;
    use ryumfg::Vars;

    /// The limit at one value for every variable, and what `Expr` says.
    fn both(text: &str, x: f64) -> (Interval, f64) {
        let v = Var::ALL
            .into_iter()
            .fold(Vars::default(), |vs, v| vs.with(v, Interval::point(x)));
        let e = Expr::parse(text).unwrap();
        let at = e.eval(&|_| Ok(Val::new(x, Dim::LENGTH))).unwrap();
        assert_eq!(at.dim, Dim::LENGTH);
        (limit(text).unwrap().at(&v).unwrap(), at.x)
    }

    #[test]
    fn formulas_hold_what_the_expression_gives() {
        for text in [
            "2 mm",
            "0.0629 in",
            "depth / 10 + 0.5 mm",
            "max(0.5 * thickness, 1 mm)",
            "min(3 * diameter, (radius + 1 mm) * 2)",
            "2 * (depth - 1 mm) / (1 + 3)",
            "max(depth, thickness * max(0.5, 0.25)) - 0.1 mm",
            "-(1 mm) + depth",
        ] {
            for x in [1e-4, 0.003, 0.0251, 1.7] {
                let (got, want) = both(text, x);
                assert!(got.contains(want), "{text} at {x}: {got:?} {want}");
                assert!(got.hi() - got.lo() < 1e-13, "{text} at {x}: {got:?}");
            }
        }
    }

    /// Formulas built from bytes: every one lowers, and holds its value.
    #[test]
    fn seeded_formulas_hold_their_value() {
        fn build(next: &mut dyn FnMut() -> u32, depth: u32) -> String {
            let k = 1 + next() % 40;
            match if depth == 0 { next() % 2 } else { next() % 7 } {
                0 => format!("{}.{k} mm", next() % 9),
                1 => Var::ALL[next() as usize % 4].name().to_owned(),
                2 => format!("{} + {}", build(next, depth - 1), build(next, depth - 1)),
                3 => format!("0.{k} * ({})", build(next, depth - 1)),
                4 => format!("({}) / {k}", build(next, depth - 1)),
                5 => format!(
                    "max({}, {})",
                    build(next, depth - 1),
                    build(next, depth - 1)
                ),
                _ => format!(
                    "min({}, {}) - 0.{k} mm",
                    build(next, depth - 1),
                    build(next, depth - 1)
                ),
            }
        }
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 16
        };
        for _ in 0..500 {
            let text = build(&mut next, 4);
            let (got, want) = both(&text, 0.012);
            assert!(got.contains(want), "{text}: {got:?} {want}");
        }
    }

    #[test]
    fn what_cannot_be_bounded_is_refused_where_it_is() {
        for (text, at) in [
            ("depth * radius", "depth * radius"),
            ("10 mm - depth", "10 mm - depth"),
            ("1 mm + -depth", "-depth"),
            ("depth^2", "depth^2"),
            ("sqrt(depth * depth)", "sqrt(depth * depth)"),
            ("-2 * depth", "-2 * depth"),
            ("1 mm / depth", "1 mm / depth"),
            ("depth / 0", "depth / 0"),
            ("width + 1 mm", "width"),
            ("depth + 1", "depth + 1"),
            ("max(depth, 2)", "max(depth, 2)"),
            ("0.5", "0.5"),
            ("45 deg", "45 deg"),
        ] {
            let e = limit(text).unwrap_err();
            assert_eq!(e.code, Code::InvalidQuantity, "{text}: {e:?}");
            assert_eq!(e.details["at"], at, "{text}: {e:?}");
        }
    }
}
