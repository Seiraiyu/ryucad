//! `measure`'s modes (design 1087): the least and greatest distances,
//! centre to centre, arcs, projected, along an edge and clearance.

use super::pick::Side;
use crate::error::{Code, Error, Result};
use ryukei::measure::{self as kernel, Value as Measured};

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
