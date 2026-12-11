//! A form's tools in its frame (`x` along it, `z` out of the sketched
//! side, the sheet `t` behind that side): its piece, the sheet's section
//! along the form's die line revolved (a dimple) or extruded across its
//! width (a bridge); and its cut, the footprint through the sheet and
//! `t` past both sides. The piece's rim lies on the cut's walls, face to
//! face, as a flange's bend meets its trim.

use super::super::flange::plan::SHORTEST;
use super::super::{FormShape, FormSpec};
use super::section::bent;
use crate::geom::{Axis, Frame, Point2, Point3, Rigid, Vector3};
use crate::name::OpKey;
use crate::sweep::{Loop, LoopKey, Profile, ValidProfile, revolve};
use crate::topo::Body;
use crate::{Error, FormSize, SheetMetalError};
use core::f64::consts::{PI, TAU};

fn bad(what: FormSize, s: &FormSpec) -> Error {
    SheetMetalError::BadFormSize { what, form: s.key }.into()
}

/// The profile of `pts`' section in the plane through `origin` spanned by
/// `u` and the form's `z`.
#[allow(clippy::too_many_arguments)]
fn section(
    s: &FormSpec,
    origin: Point3,
    u: Vector3,
    pts: &[Point2],
    t: f64,
    on_left: bool,
    what: FormSize,
) -> Result<ValidProfile, Error> {
    let segments = bent(pts, t, s.radius, on_left).ok_or_else(|| bad(what, s))?;
    let v = s.frame.z().get();
    let frame = Frame::new(origin, u.cross(v), u)?;
    ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
}

/// The piece, the cut, and the footprint's reach from the frame's
/// origin (a dimple's rim radius, a bridge's half length).
pub(crate) fn tools(
    piece: OpKey,
    cut: OpKey,
    s: &FormSpec,
    t: f64,
) -> Result<(Body, Body, f64), Error> {
    if !(s.radius.is_finite() && s.radius >= SHORTEST) {
        return Err(bad(FormSize::Radius, s));
    }
    let sign = if s.up { 1.0 } else { -1.0 };
    let f = s.frame;
    let (o, x, y, z) = (f.origin(), f.x().get(), f.y().get(), f.z().get());
    match s.shape {
        FormShape::Dimple {
            diameter,
            depth,
            angle,
            hole,
        } => {
            let mouth = 0.5 * diameter;
            if !(depth.is_finite() && depth > t) {
                return Err(bad(FormSize::Depth, s));
            }
            if !(angle.is_finite() && angle > 0.0 && angle < PI) {
                return Err(bad(FormSize::Angle, s));
            }
            if !(diameter.is_finite() && diameter > 0.0) {
                return Err(bad(FormSize::Diameter, s));
            }
            // The wall leaves the flat by `(π - angle) / 2`: how far it
            // comes in while it drops `depth`.
            let turn = 0.5 * (PI - angle);
            let run = depth / crate::math::tan(turn);
            let floor = mouth - run;
            let inner = hole.map_or(0.0, |h| 0.5 * h);
            if hole.is_some_and(|h| !(h.is_finite() && h > 0.0)) {
                return Err(bad(FormSize::Hole, s));
            }
            // Room for the floor past its bend: the section refuses a
            // floor its bend eats, as the size that ate it.
            let what = if hole.is_some() {
                FormSize::Hole
            } else {
                FormSize::Diameter
            };
            if floor <= inner {
                return Err(bad(what, s));
            }
            // The rim: past the mouth's bend (at the larger of its two
            // radii, whichever side it turns to) by a thickness.
            let trim = (s.radius + t) * crate::math::tan(0.5 * turn);
            let rim = mouth + trim + t;
            // In (ρ, z): from the rim in to the axis (or the hole), the
            // material on the left of that walk, behind the sketched side.
            let pts = [
                Point2::new(rim, 0.0),
                Point2::new(mouth, 0.0),
                Point2::new(floor, sign * depth),
                Point2::new(inner, sign * depth),
            ];
            let profile = section(s, o, x, &pts, t, true, what)?;
            let (piece, _) = revolve(piece, &profile, Axis::new(o, z)?, 0.0, TAU)?;
            let place = Rigid::from_frame(&Frame::new(o - z * (2.0 * t), z, x)?);
            let (cut, _) = crate::primitive::cylinder(cut, rim, 3.0 * t, &place)?;
            Ok((piece, cut, rim))
        }
        FormShape::LancedBridge { .. } => bridge(piece, cut, s, t, (o, x, y, z), sign),
        FormShape::Louvre { .. } => Err(bad(FormSize::Length, s)),
        FormShape::ExtrudedHole { .. } => Err(bad(FormSize::Diameter, s)),
    }
}

fn bridge(
    piece: OpKey,
    cut: OpKey,
    s: &FormSpec,
    t: f64,
    (o, x, y, z): (Point3, Vector3, Vector3, Vector3),
    sign: f64,
) -> Result<(Body, Body, f64), Error> {
    let FormShape::LancedBridge {
        length,
        width,
        height,
        run,
        kerf,
        ..
    } = s.shape
    else {
        unreachable!("a bridge");
    };
    if !(kerf.is_finite() && kerf >= SHORTEST) {
        return Err(bad(FormSize::Kerf, s));
    }
    if !(width.is_finite() && width > t) {
        return Err(bad(FormSize::Width, s));
    }
    if !(height.is_finite() && height > t) {
        return Err(bad(FormSize::Height, s));
    }
    if !(run.is_finite() && run > 0.0) {
        return Err(bad(FormSize::Ramp, s));
    }
    if !(length.is_finite() && length > 2.0 * run) {
        return Err(bad(FormSize::Length, s));
    }
    // A flat lead past each root: past the root's bend and a thickness.
    let lead = (s.radius + t) + t;
    let half = 0.5 * length + lead;
    let pts = [
        Point2::new(-half, 0.0),
        Point2::new(-0.5 * length, 0.0),
        Point2::new(-0.5 * length + run, sign * height),
        Point2::new(0.5 * length - run, sign * height),
        Point2::new(0.5 * length, 0.0),
        Point2::new(half, 0.0),
    ];
    // Walking +x, the sheet (behind the sketched side) is on the right.
    let start = o - y * (0.5 * width);
    let profile = section(s, start, x, &pts, t, false, FormSize::Length)?;
    let (piece, _) = crate::sweep::extrude(piece, &profile, y, 0.0, width)?;
    let corner = o - x * half - y * (0.5 * width + kerf) - z * (2.0 * t);
    let place = Rigid::from_frame(&Frame::new(corner, z, x)?);
    let (cut, _) = crate::primitive::block(cut, 2.0 * half, width + 2.0 * kerf, 3.0 * t, &place)?;
    Ok((piece, cut, half))
}
