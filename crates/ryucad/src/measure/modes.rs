//! `measure`'s modes (design 1087): the least and greatest distances,
//! centre to centre, arcs, projected, along an edge and clearance.

use super::pick::{Resolved, Side};
use super::{Kind, point, value};
use crate::error::{Code, Error, Result};
use ryukei::measure::{self as kernel, Value as Measured};
use ryukei::measure::{EdgeShape, Properties};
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

/// Until Task 17.
fn projected(_: &[Resolved], _: &Opts) -> Result<Value> {
    Err(Error::new(
        Code::InvalidParam,
        "projected arrives in Task 17",
    ))
}
/// Until Task 18.
fn along(_: &[Resolved], _: &Opts) -> Result<Value> {
    Err(Error::new(Code::InvalidParam, "along arrives in Task 18"))
}
/// Until Task 19.
fn clearance(_: &[Resolved], _: &Opts) -> Result<Value> {
    Err(Error::new(
        Code::InvalidParam,
        "clearance arrives in Task 19",
    ))
}
