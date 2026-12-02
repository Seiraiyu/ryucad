//! Saved measurements (design 1087, ryucad 35.E): `measures/<id>.json`,
//! `measure`'s spec kept with a name and a range, worked out on request
//! against the model as it is (or at a revision), and announced as
//! `measure.changed` when their results change while someone watches.

#[allow(unused_imports)]
use crate::doc::measure::{self as file, Range, Saved};
#[allow(unused_imports)]
use crate::error::{Code, Error, Result};
use crate::session::Session;
use crate::units::{Field, Quantity, Unit};
#[allow(unused_imports)]
use serde_json::{Value, json};

/// A range read: each limit in SI units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// Whether `quantity` is an angle (its range reads angles).
pub fn angular(quantity: &str) -> bool {
    matches!(quantity, "angle" | "supplement") || quantity.ends_with("/angle")
}

/// The answer's value at `quantity` (a pointer without its slash), in SI
/// units with its bound: `m`, `rad`, `m2` or `m3`.
pub fn si_of(answer: &Value, quantity: &str) -> Option<(f64, f64)> {
    let v = answer.pointer(&format!("/{quantity}"))?;
    for (k, b) in [
        ("m", "bound_m"),
        ("rad", "bound_rad"),
        ("m2", "bound_m2"),
        ("m3", "bound_m3"),
    ] {
        if let Some(x) = v[k].as_f64() {
            return Some((x, v[b].as_f64().unwrap_or(0.0)));
        }
    }
    None
}

/// `pass` when the whole interval `value ± bound` lies in the limits,
/// `fail` when it lies wholly outside one, else `uncertain` (reported as
/// `failed`, `reason: uncertain`: question 1616).
pub fn judge((value, bound): (f64, f64), l: &Limits) -> &'static str {
    let (lo, hi) = (value - bound, value + bound);
    if l.min.is_some_and(|m| hi < m) || l.max.is_some_and(|m| lo > m) {
        return "fail";
    }
    if l.min.is_none_or(|m| lo >= m) && l.max.is_none_or(|m| hi <= m) {
        return "pass";
    }
    "uncertain"
}

/// A range's limits, read with the project's parameters in `unit` (or as
/// angles for an angular quantity).
pub fn limits(s: &Session, range: &Range, quantity: &str, unit: Unit) -> Result<Limits> {
    let env = &s.project().env;
    let lookup = |n: &str| env.get(n);
    let field = if angular(quantity) {
        Field::Angle
    } else {
        Field::Length(unit)
    };
    let read = |v: &Option<Value>, at: &str| -> Result<Option<f64>> {
        v.as_ref()
            .map(|v| {
                Quantity::from_json_as(v, field, &lookup)
                    .map(|q| {
                        if angular(quantity) {
                            q.radians()
                        } else {
                            q.meters()
                        }
                    })
                    .map_err(|e| e.with("pointer", format!("/range/{at}")))
            })
            .transpose()
    };
    Ok(Limits {
        min: read(&range.min, "min")?,
        max: read(&range.max, "max")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_value_passes_only_when_its_whole_bound_is_in_range() {
        let lim = |lo: Option<f64>, hi: Option<f64>| Limits { min: lo, max: hi };
        assert_eq!(judge((0.002, 0.0), &lim(Some(0.001), Some(0.003))), "pass");
        assert_eq!(judge((0.004, 0.0), &lim(Some(0.001), Some(0.003))), "fail");
        assert_eq!(judge((0.0005, 0.0), &lim(Some(0.001), None)), "fail");
        // The bound straddles a limit: neither pass nor fail.
        assert_eq!(judge((0.003, 1e-6), &lim(None, Some(0.003))), "uncertain");
        assert_eq!(judge((0.0029, 1e-6), &lim(None, Some(0.003))), "pass");
    }

    #[test]
    fn the_quantity_is_read_from_the_answer_by_pointer() {
        let a = json!({"distance": {"value": "2 mm", "m": 0.002, "exact": true},
                       "angle": {"value": "90 deg", "rad": 1.5707963267948966, "exact": true},
                       "components": {"dx": {"value": "1 mm", "m": 0.001, "bound_m": 1e-9}}});
        assert_eq!(si_of(&a, "distance"), Some((0.002, 0.0)));
        assert_eq!(si_of(&a, "components/dx"), Some((0.001, 1e-9)));
        assert_eq!(si_of(&a, "angle").map(|v| v.0), Some(1.5707963267948966));
        assert_eq!(si_of(&a, "diameter"), None);
        assert!(angular("angle") && angular("supplement") && !angular("components/dx"));
    }
}
