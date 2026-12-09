//! `measure`'s modes (design 1087): the least and greatest distances,
//! centre to centre, arcs, projected, along an edge and clearance.

use super::pick::{Resolved, Side};
use super::{Kind, point, value};
use crate::error::{Code, Error, Result};
use ryukei::measure::{self as kernel, Value as Measured};
use ryukei::measure::{EdgeShape, Entity, Properties};
use serde_json::{Value, json};

/// The least distance between two picks' sides: the least over every pair,
/// its bound down to the least lower end, as `measure::distance` (ryucad's)
/// gives it. `preview` keeps to closed forms.
pub fn least(a: &[Side], b: &[Side], preview: bool) -> Result<kernel::Distance> {
    pair(
        a,
        b,
        preview,
        |x, y, o| kernel::distance(x.arg(), y.arg(), o),
        false,
    )
}

/// The least (`far` false) or greatest over every pair of sides, the bound
/// widened to the other pairs' far ends.
fn pair(
    a: &[Side],
    b: &[Side],
    preview: bool,
    f: impl Fn(
        &Side,
        &Side,
        &kernel::DistanceOptions,
    ) -> std::result::Result<kernel::Distance, ryukei::Error>,
    far: bool,
) -> Result<kernel::Distance> {
    let o = kernel::DistanceOptions {
        closed_only: preview,
        ..Default::default()
    };
    let mut best: Option<kernel::Distance> = None;
    let mut edge = if far {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    for x in a {
        for y in b {
            let d = f(x, y, &o).map_err(|e| failed_or_preview(e, preview))?;
            let (v, bnd) = (d.distance.value(), d.distance.bound());
            if far {
                edge = edge.max(v + bnd);
            } else {
                edge = edge.min(v - bnd);
            }
            if best.is_none_or(|b| {
                if far {
                    v > b.distance.value()
                } else {
                    v < b.distance.value()
                }
            }) {
                best = Some(d);
            }
        }
    }
    let mut d = best.ok_or_else(|| Error::new(Code::InvalidParam, "nothing to measure"))?;
    if a.len() * b.len() > 1 && d.distance.bound() > 0.0 {
        let v = d.distance.value();
        let bound = if far { edge - v } else { v - edge.max(0.0) };
        d.distance = Measured::Bounded { value: v, bound };
    }
    Ok(d)
}

/// A kernel refusal as `measure_failed`; under `preview`, an `Unsupported`
/// (it would mesh) says `reason: preview`.
pub fn failed_or_preview(e: ryukei::Error, preview: bool) -> Error {
    let unsupported = matches!(
        e,
        ryukei::Error::InvalidMeasure(ryukei::MeasureError::Unsupported)
    );
    let err = super::failed(e, &[]);
    if preview && unsupported {
        err.with("reason", "preview")
    } else {
        err
    }
}

/// `measure`'s mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Min,
    Max,
    Centre,
    MinArc,
    MaxArc,
    Projected,
    Along,
    Clearance,
}

impl Mode {
    pub fn parse(s: Option<&str>) -> Result<Mode> {
        Ok(match s.unwrap_or("auto") {
            "auto" => Mode::Auto,
            "min" => Mode::Min,
            "max" => Mode::Max,
            "centre" | "center" => Mode::Centre,
            "min_arc" => Mode::MinArc,
            "max_arc" => Mode::MaxArc,
            "projected" => Mode::Projected,
            "along" => Mode::Along,
            "clearance" => Mode::Clearance,
            other => {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "unknown mode {other:?}: auto, min, max, centre, min_arc, max_arc, projected, along or clearance"
                    ),
                ));
            }
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Min => "min",
            Mode::Max => "max",
            Mode::Centre => "centre",
            Mode::MinArc => "min_arc",
            Mode::MaxArc => "max_arc",
            Mode::Projected => "projected",
            Mode::Along => "along",
            Mode::Clearance => "clearance",
        }
    }
}

/// The greatest distance between two picks' sides (`measure::farthest`).
pub fn greatest(a: &[Side], b: &[Side], preview: bool) -> Result<kernel::Distance> {
    pair(
        a,
        b,
        preview,
        |x, y, o| kernel::farthest(x.arg(), y.arg(), o),
        true,
    )
}

/// What every mode but auto gives for `picks`. `Opts` carries what
/// projected and along need (Tasks 17 and 18).
pub fn measure(picks: &[Resolved], mode: Mode, o: &Opts) -> Result<Value> {
    let two = |what: &str| -> Result<(&Resolved, &Resolved)> {
        match picks {
            [a, b] => Ok((a, b)),
            _ => Err(Error::new(
                Code::InvalidParam,
                format!("{what} measures two picks"),
            )),
        }
    };
    let dist = |d: kernel::Distance| {
        json!({"distance": value(d.distance, Kind::Length, o.unit),
        "points": [point(d.points[0], o.unit), point(d.points[1], o.unit)]})
    };
    match mode {
        Mode::Auto => unreachable!("auto is rules'"),
        Mode::Min => {
            let (a, b) = two("min")?;
            Ok(dist(least(&a.sides, &b.sides, o.preview)?))
        }
        Mode::Max => {
            let (a, b) = two("max")?;
            Ok(dist(greatest(&a.sides, &b.sides, o.preview)?))
        }
        Mode::MinArc | Mode::MaxArc => {
            let (a, b) = two(mode.name())?;
            for r in [a, b] {
                if !is_arc(r) {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("{} isn't a circular edge", r.pick.to_json()),
                    ));
                }
            }
            let d = if mode == Mode::MinArc {
                least(&a.sides, &b.sides, o.preview)?
            } else {
                greatest(&a.sides, &b.sides, o.preview)?
            };
            Ok(dist(d))
        }
        Mode::Centre => {
            let (a, b) = two("centre")?;
            let (Some(ca), Some(cb)) = (centre(a), centre(b)) else {
                return Err(Error::new(
                    Code::InvalidParam,
                    "centre measures two picks with centres: arcs, circles, spheres, bores, or points",
                ));
            };
            let near = [ca.anchor(), cb.anchor()];
            Ok(super::centres(ca, cb, near, o.unit))
        }
        Mode::Projected => projected(picks, o),
        Mode::Along => along(picks, o),
        Mode::Clearance => clearance(picks, o),
    }
}

fn is_arc(r: &Resolved) -> bool {
    matches!(r.sides.as_slice(), [s] if matches!(kernel::properties(s.holder.body(), s.entity),
        Ok(Properties::Edge { shape: EdgeShape::Arc { .. }, .. })))
}

/// A pick's centre: `measure::centre_of` for an arc, sphere or bore, or the
/// pick's own point.
fn centre(r: &Resolved) -> Option<super::Flat> {
    if let Some(p) = r.point {
        return Some(super::Flat::Point(p));
    }
    match r.sides.as_slice() {
        [s] => super::centre_of_side(s),
        _ => None,
    }
}

/// What projected, along and clearance read besides the picks.
pub struct Opts {
    pub unit: crate::units::Unit,
    pub preview: bool,
    /// Projected's direction, placed and unit.
    pub onto: Option<ryukei::geom::Vector3>,
    pub in_plane: bool,
}

/// A pick's extent along `d`: its point's, or the least and greatest over
/// its sides (`measure::extent`), bounds kept.
fn extent_of(
    r: &Resolved,
    d: ryukei::geom::Vector3,
    preview: bool,
) -> Result<(Measured, Measured)> {
    if let Some(p) = r.point {
        let v = p.to_vector().dot(d);
        return Ok((Measured::Exact(v), Measured::Exact(v)));
    }
    let u = d
        .normalize()
        .ok_or_else(|| Error::new(Code::InvalidParam, "a direction, not zero"))?;
    let o = kernel::ExtentOptions {
        closed_only: preview,
        ..Default::default()
    };
    let mut lo: Option<Measured> = None;
    let mut hi: Option<Measured> = None;
    for s in &r.sides {
        let e = kernel::extent(s.arg(), u, &o).map_err(|e| failed_or_preview(e, preview))?;
        if lo.is_none_or(|l| e.min.value() < l.value()) {
            lo = Some(e.min);
        }
        if hi.is_none_or(|h| e.max.value() > h.value()) {
            hi = Some(e.max);
        }
    }
    Ok((lo.expect("a side"), hi.expect("a side")))
}

/// The least separation of two picks along `onto` (from each one's
/// extent), or with `in_plane` two points' distance in the plane square to
/// it.
fn projected(picks: &[Resolved], o: &Opts) -> Result<Value> {
    let [a, b] = picks else {
        return Err(Error::new(
            Code::InvalidParam,
            "projected measures two picks",
        ));
    };
    let d = o.onto.ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            "projected needs onto: x, y, z, screen, a reference or {direction}",
        )
    })?;
    if o.in_plane {
        let (Some(p), Some(q)) = (a.point, b.point) else {
            return Err(Error::new(
                Code::InvalidParam,
                "in_plane measures two points: pick vertices or snap points",
            ));
        };
        let w = q - p;
        let flat = w - d * w.dot(d);
        return Ok(
            json!({"distance": value(Measured::Exact(flat.length()), Kind::Length, o.unit),
                         "points": [point(p, o.unit), point(q, o.unit)]}),
        );
    }
    let ((alo, ahi), (blo, bhi)) = (extent_of(a, d, o.preview)?, extent_of(b, d, o.preview)?);
    // Apart along d by the gap between the nearer ends, 0 where they overlap.
    let (gap, bound) = [
        (blo.value() - ahi.value(), blo.bound() + ahi.bound()),
        (alo.value() - bhi.value(), alo.bound() + bhi.bound()),
    ]
    .into_iter()
    .fold(
        (0.0f64, 0.0f64),
        |acc, (g, b)| if g > acc.0 { (g, b) } else { acc },
    );
    let m = if bound == 0.0 {
        Measured::Exact(gap)
    } else {
        Measured::Bounded { value: gap, bound }
    };
    let ext = |lo: Measured, hi: Measured| {
        json!([
            value(lo, Kind::Length, o.unit),
            value(hi, Kind::Length, o.unit)
        ])
    };
    Ok(
        json!({"distance": value(m, Kind::Length, o.unit), "along": [d.x, d.y, d.z],
              "extents": [ext(alo, ahi), ext(blo, bhi)]}),
    )
}

/// The length along one edge between two points taken on it (snap points
/// or points on it): `measure::curve_length` over the parameters between
/// them.
fn along(picks: &[Resolved], o: &Opts) -> Result<Value> {
    let refuse = || {
        Error::new(
            Code::InvalidParam,
            "along measures between two points on one edge: pick them as REF@start, REF@mid, REF@q1 or REF@x,y,z",
        )
    };
    let [a, b] = picks else { return Err(refuse()) };
    let (Some((ea, Some(ta))), Some((eb, Some(tb)))) = (&a.on, &b.on) else {
        return Err(refuse());
    };
    if a.pick.reference() != b.pick.reference() || ea.entity != eb.entity {
        return Err(refuse());
    }
    let Entity::Edge(e) = ea.entity else {
        return Err(refuse());
    };
    let body = ea.holder.body();
    let c = body
        .edge(e)
        .and_then(|x| body.curve(x.curve))
        .ok_or_else(refuse)?;
    let (lo, hi) = if ta <= tb { (*ta, *tb) } else { (*tb, *ta) };
    let len = if hi > lo {
        kernel::curve_length(c, [lo, hi], kernel::DEFAULT_TOLERANCE).ok_or_else(|| {
            Error::new(Code::MeasureFailed, "its length can't be certified")
                .with("reason", "uncertain")
        })?
    } else {
        Measured::Exact(0.0)
    };
    Ok(json!({"length": value(len, Kind::Length, o.unit),
              "points": [point(a.point.expect("a snap point"), o.unit), point(b.point.expect("a snap point"), o.unit)]}))
}

/// Whether two solids `d` apart may touch: the lower end of the
/// distance reaches 0. An uncertain contact (bounded, not certified 0)
/// goes to the volume check, so clearance never under-reports.
pub(super) fn may_touch(d: Measured) -> bool {
    d.value() - d.bound() <= 0.0
}

/// NX's minimum clearance between two solids or occurrences: the least
/// distance, and where it is 0, whether their volumes meet
/// (`interference::solid_verdict` on the pair that met).
fn clearance(picks: &[Resolved], o: &Opts) -> Result<Value> {
    let refuse = || {
        Error::new(
            Code::InvalidParam,
            "clearance measures two solids or occurrences",
        )
    };
    let [a, b] = picks else { return Err(refuse()) };
    for r in [a, b] {
        if r.point.is_some() || r.sides.iter().any(|s| s.entity != Entity::Body) {
            return Err(refuse());
        }
    }
    let d = least(&a.sides, &b.sides, o.preview)?;
    let mut v = json!({"distance": value(d.distance, Kind::Length, o.unit),
                       "points": [point(d.points[0], o.unit), point(d.points[1], o.unit)],
                       "interferes": false});
    if may_touch(d.distance) {
        for x in &a.sides {
            for y in &b.sides {
                let rel = x.pose.inverse().then_after(&y.pose);
                match crate::interference::solid_verdict(x.holder.body(), y.holder.body(), rel) {
                    crate::interference::Verdict::Interferes { .. }
                    | crate::interference::Verdict::Approximate { .. } => {
                        v["interferes"] = json!(true);
                    }
                    crate::interference::Verdict::CannotCheck { .. } => {
                        return Err(Error::new(
                            Code::MeasureFailed,
                            "whether they interfere can't be decided",
                        )
                        .with("reason", "uncertain"));
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_uncertain_contact_is_checked_for_interference() {
        assert!(may_touch(Measured::Exact(0.0)));
        // Within its bound of 0: not certified apart.
        assert!(may_touch(Measured::Bounded {
            value: 1e-6,
            bound: 2e-6
        }));
        assert!(!may_touch(Measured::Bounded {
            value: 1e-3,
            bound: 1e-6
        }));
        assert!(!may_touch(Measured::Exact(1e-3)));
    }
}
