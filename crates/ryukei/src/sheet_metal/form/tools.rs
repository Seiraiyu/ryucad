//! A form's tools in its frame (`x` along it, `z` out of the sketched
//! side, the sheet `t` behind that side): its piece, the sheet's section
//! along the form's die line revolved (a dimple) or extruded across its
//! width (a bridge); and its cut, the footprint through the sheet and
//! `t` past both sides. The piece's rim lies on the cut's walls, face to
//! face, as a flange's bend meets its trim.

use super::super::flange::plan::SHORTEST;
use super::super::{FormShape, FormSpec, OpenSide};
use super::chain;
use super::section::{bent, cheek};
use crate::boolean::{BooleanOp, Tool, boolean};
use crate::geom::{Axis, Frame, Point2, Point3, Rigid, Vector3};
use crate::name::Derive;
use crate::name::{Name, OpKey, Role, SheetMetalRole, ToolKey};
use crate::sweep::{AlongOptions, Path, PathSegment, along};
use crate::sweep::{Loop, LoopKey, Profile, Segment, ValidProfile, revolve};
use crate::topo::Body;
use crate::{Error, FormSize, SheetMetalError};
use core::f64::consts::{PI, TAU};

fn bad(what: FormSize, s: &FormSpec) -> Error {
    SheetMetalError::BadFormSize { what, form: s.key }.into()
}

/// The profile of `segments` in `frame`.
fn profile(frame: Frame, segments: Vec<Segment>) -> Result<ValidProfile, Error> {
    ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
}

/// The key of a piece's own part `k` under the piece's: 1 and 2 its
/// cheeks, 3 the union making it one body.
fn part(piece: OpKey, k: u128) -> OpKey {
    OpKey(
        Name::derive(
            piece,
            Role::SheetMetal(SheetMetalRole::Form),
            &[Name::from_u128(k)],
        )
        .to_u128(),
    )
}

/// `body` and its cheeks as one piece: united under the piece's part 3,
/// each cheek its part's tool.
fn joined(piece: OpKey, body: &Body, cheeks: &[(u128, Body)]) -> Result<Body, Error> {
    let tools: Vec<Tool<'_>> = cheeks
        .iter()
        .map(|(k, b)| Tool {
            key: ToolKey(part(piece, *k).0),
            body: b,
            place: Rigid::IDENTITY,
        })
        .collect();
    Ok(boolean(part(piece, 3), BooleanOp::Unite, body, &tools)?.0)
}

/// How far a louvre's cut and cheeks reach ahead of its centre, across:
/// its incline's tip and the tip's thickness, and the kerf.
pub(crate) fn louvre_end(width: f64, height: f64, kerf: f64, t: f64) -> f64 {
    let (sn, _) = crate::math::sin_cos(crate::math::atan2(height, width));
    0.5 * width + t * sn + kerf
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
    // A path or loop run by increasing parameter throughout, a whole
    // circle exactly one turn.
    let normal;
    let s = if s.chain.iter().any(|g| g.t0 > g.t1 || chain::whole(g)) {
        normal = FormSpec {
            chain: chain::forward(&s.chain).ok_or_else(|| bad(FormSize::Length, s))?,
            ..s.clone()
        };
        &normal
    } else {
        s
    };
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
        FormShape::Louvre { .. } => louvre(piece, cut, s, t, (o, x, y, z), sign),
        FormShape::Bead { .. } | FormShape::Offset { .. } | FormShape::FlangedCutout { .. }
            if s.chain.is_empty() =>
        {
            Err(bad(FormSize::Length, s))
        }
        FormShape::Bead { .. } => bead(piece, cut, s, t, sign),
        FormShape::Offset { .. } => offset(piece, cut, s, t, sign),
        FormShape::FlangedCutout { .. } => cutout(piece, cut, s, t, sign),
        FormShape::ExtrudedHole { diameter, height } => {
            if !(diameter.is_finite() && diameter > 0.0) {
                return Err(bad(FormSize::Diameter, s));
            }
            if !(height.is_finite() && height > t) {
                return Err(bad(FormSize::Height, s));
            }
            // In (ρ, z): from the rim in along the plate, bent through a
            // quarter turn, up (or down) the collar; the material on the
            // left of that walk, so inside the collar's drawn line up and
            // outside it down, the hole's radius either way.
            let collar = 0.5 * diameter + if s.up { t } else { 0.0 };
            let root = collar + if s.up { s.radius } else { s.radius + t };
            let rim = root + t;
            let pts = [
                Point2::new(rim, 0.0),
                Point2::new(collar, 0.0),
                Point2::new(collar, sign * height),
            ];
            let profile = section(s, o, x, &pts, t, true, FormSize::Height)?;
            let (piece, _) = revolve(piece, &profile, Axis::new(o, z)?, 0.0, TAU)?;
            let place = Rigid::from_frame(&Frame::new(o - z * (2.0 * t), z, x)?);
            let (cut, _) = crate::primitive::cylinder(cut, rim, 3.0 * t, &place)?;
            Ok((piece, cut, rim))
        }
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
        open,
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
    // Open on the right: the same bridge turned half a turn about `z`.
    let (x, y) = match open {
        Some(OpenSide::Right) => (x * -1.0, y * -1.0),
        _ => (x, y),
    };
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
    let profile_ = section(s, start, x, &pts, t, false, FormSize::Length)?;
    let (strip, _) = crate::sweep::extrude(piece, &profile_, y, 0.0, width)?;
    let Some(_) = open else {
        let corner = o - x * half - y * (0.5 * width + kerf) - z * (2.0 * t);
        let place = Rigid::from_frame(&Frame::new(corner, z, x)?);
        let (cut, _) =
            crate::primitive::block(cut, 2.0 * half, width + 2.0 * kerf, 3.0 * t, &place)?;
        return Ok((strip, cut, half));
    };
    // The closed side's cheek, `t` thick behind the strip's `-y` side, in
    // the strip's section's plane (`section`'s frame).
    let sec = bent(&pts, t, s.radius, false).ok_or_else(|| bad(FormSize::Length, s))?;
    let walls = cheek(&sec, sign > 0.0, t, half).ok_or_else(|| bad(FormSize::Length, s))?;
    let frame = Frame::new(start, x.cross(z), x)?;
    let (wall, _) = crate::sweep::extrude(part(piece, 1), &profile(frame, walls)?, y, -t, 0.0)?;
    let body = joined(piece, &strip, &[(1, wall)])?;
    let corner = o - x * half - y * (0.5 * width + t) - z * (2.0 * t);
    let place = Rigid::from_frame(&Frame::new(corner, z, x)?);
    let (cut, _) = crate::primitive::block(cut, 2.0 * half, width + t + kerf, 3.0 * t, &place)?;
    Ok((body, cut, half))
}

fn louvre(
    piece: OpKey,
    cut: OpKey,
    s: &FormSpec,
    t: f64,
    (o, x, y, z): (Point3, Vector3, Vector3, Vector3),
    sign: f64,
) -> Result<(Body, Body, f64), Error> {
    let FormShape::Louvre {
        length,
        width,
        height,
        kerf,
        open,
    } = s.shape
    else {
        unreachable!("a louvre");
    };
    if !(kerf.is_finite() && kerf >= SHORTEST) {
        return Err(bad(FormSize::Kerf, s));
    }
    if !(length.is_finite() && length >= SHORTEST) {
        return Err(bad(FormSize::Length, s));
    }
    if !(width.is_finite() && width > t) {
        return Err(bad(FormSize::Width, s));
    }
    // Its tip's underside clears the sheet.
    if !(height.is_finite() && height > t) {
        return Err(bad(FormSize::Height, s));
    }
    // Open on the right: the same louvre turned half a turn about `z`.
    let (x, y) = match open {
        OpenSide::Left => (x, y),
        OpenSide::Right => (x * -1.0, y * -1.0),
    };
    let lead = (s.radius + t) + t;
    // Across, from the root's lead to the tip at the open side; the
    // sheet on the right of that walk (behind the sketched side).
    let pts = [
        Point2::new(-0.5 * width - lead, 0.0),
        Point2::new(-0.5 * width, 0.0),
        Point2::new(0.5 * width, sign * height),
    ];
    let sec = bent(&pts, t, s.radius, false).ok_or_else(|| bad(FormSize::Width, s))?;
    let end = louvre_end(width, height, kerf, t);
    let frame = Frame::new(o - x * (0.5 * length + t), y.cross(z), y)?;
    let walls = cheek(&sec, sign > 0.0, t, end).ok_or_else(|| bad(FormSize::Width, s))?;
    let (hood, _) = crate::sweep::extrude(piece, &profile(frame, sec)?, x, t, t + length)?;
    let walls = profile(frame, walls)?;
    let (near, _) = crate::sweep::extrude(part(piece, 1), &walls, x, 0.0, t)?;
    let (far, _) = crate::sweep::extrude(part(piece, 2), &walls, x, t + length, 2.0 * t + length)?;
    let body = joined(piece, &hood, &[(1, near), (2, far)])?;
    let corner = o - x * (0.5 * length + t) - y * (0.5 * width + lead) - z * (2.0 * t);
    let place = Rigid::from_frame(&Frame::new(corner, z, x)?);
    let (cut, _) = crate::primitive::block(
        cut,
        length + 2.0 * t,
        end + 0.5 * width + lead,
        3.0 * t,
        &place,
    )?;
    Ok((body, cut, 0.5 * length + t))
}

/// The spec's chain as a path on its side, and its ends: each point and
/// unit tangent.
fn path_of(s: &FormSpec) -> Result<(Path, [(Point3, Vector3); 2]), Error> {
    let f = s.frame;
    let segments = s
        .chain
        .iter()
        .map(|g| {
            Ok(PathSegment {
                key: g.key,
                curve: crate::sweep::place::curve(&f, &g.curve)?,
                range: [g.t0, g.t1],
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let world = |p: Point2| f.to_world(p.x, p.y, 0.0);
    let dir = |v: crate::geom::Vector2| f.x().get() * v.x + f.y().get() * v.y;
    let (first, last) = (&s.chain[0], &s.chain[s.chain.len() - 1]);
    let t0 = chain::tangent(first, first.t0).ok_or(Error::Degenerate)?;
    let t1 = chain::tangent(last, last.t1).ok_or(Error::Degenerate)?;
    Ok((
        Path { segments },
        [
            (world(chain::ends(first).0), dir(t0)),
            (world(chain::ends(last).1), dir(t1)),
        ],
    ))
}

/// The profile of `segments` in the plane through `o` spanned by `u`
/// (its first coordinate) and `z` (its second).
fn across(
    o: Point3,
    u: Vector3,
    z: Vector3,
    segments: Vec<Segment>,
) -> Result<ValidProfile, Error> {
    profile(Frame::new(o, u.cross(z), u)?, segments)
}

/// `full` swept along `path`, closed at each end by `half` (from the
/// centre line out) turned half a turn about `z` there: the sweep keyed
/// `key`, the caps `part(key, 1)` and `part(key, 2)`, made one body by
/// `part(key, 3)`.
fn capped(
    key: OpKey,
    path: &Path,
    [(p0, t0), (p1, t1)]: [(Point3, Vector3); 2],
    z: Vector3,
    full: Vec<Segment>,
    half: Vec<Segment>,
) -> Result<Body, Error> {
    let u0 = z.cross(t0);
    let (body, _) = along(
        key,
        &across(p0, u0, z, full)?,
        path,
        &AlongOptions::default(),
    )?;
    let (start, _) = revolve(
        part(key, 1),
        &across(p0, u0, z, half.clone())?,
        Axis::new(p0, z)?,
        0.0,
        PI,
    )?;
    let u1 = z.cross(t1);
    let (end, _) = revolve(
        part(key, 2),
        &across(p1, u1, z, half)?,
        Axis::new(p1, z * -1.0)?,
        0.0,
        PI,
    )?;
    joined(key, &body, &[(1, start), (2, end)])
}

/// The rectangle `[a0, a1] × [b0, b1]` as a loop.
fn rect(a0: f64, a1: f64, b0: f64, b1: f64) -> Vec<Segment> {
    let p = [
        Point2::new(a0, b0),
        Point2::new(a1, b0),
        Point2::new(a1, b1),
        Point2::new(a0, b1),
    ];
    (0..4)
        .map(|k| super::section::line(10 + k as u128, p[k], p[(k + 1) % 4]).expect("a side"))
        .collect()
}

fn bead(
    piece: OpKey,
    cut: OpKey,
    s: &FormSpec,
    t: f64,
    sign: f64,
) -> Result<(Body, Body, f64), Error> {
    let FormShape::Bead {
        width,
        depth,
        profile: kind,
    } = s.shape
    else {
        unreachable!("a bead");
    };
    if !(width.is_finite() && width > t) {
        return Err(bad(FormSize::Width, s));
    }
    if !(depth.is_finite() && depth > 0.0) {
        return Err(bad(FormSize::Depth, s));
    }
    let up = sign > 0.0;
    let (full, half_sec, half) = match kind {
        super::super::BeadProfile::Round => {
            let (f, h) = chain::round_drawn(width, depth, t, s.radius, up, false)
                .ok_or_else(|| bad(FormSize::Depth, s))?;
            let (hd, _) = chain::round_drawn(width, depth, t, s.radius, up, true)
                .ok_or_else(|| bad(FormSize::Depth, s))?;
            let full = chain::section_of(&f, t, false).ok_or_else(|| bad(FormSize::Depth, s))?;
            let hs = chain::section_of(&hd, t, false).ok_or_else(|| bad(FormSize::Depth, s))?;
            (full, hs, h)
        }
        super::super::BeadProfile::Flat => {
            if !(depth > t && 0.5 * width > depth) {
                return Err(bad(FormSize::Depth, s));
            }
            let lead = (s.radius + t) + t;
            let h = 0.5 * width + lead;
            let pts = |from_axis: bool| {
                let mut v = Vec::new();
                if !from_axis {
                    v.push(Point2::new(-h, 0.0));
                    v.push(Point2::new(-0.5 * width, 0.0));
                    v.push(Point2::new(-0.5 * width + depth, sign * depth));
                } else {
                    v.push(Point2::new(0.0, sign * depth));
                }
                v.push(Point2::new(0.5 * width - depth, sign * depth));
                v.push(Point2::new(0.5 * width, 0.0));
                v.push(Point2::new(h, 0.0));
                v
            };
            let full =
                bent(&pts(false), t, s.radius, false).ok_or_else(|| bad(FormSize::Width, s))?;
            let hs = bent(&pts(true), t, s.radius, false).ok_or_else(|| bad(FormSize::Width, s))?;
            (full, hs, h)
        }
    };
    // Turned about the end's axis, a bend nearer the axis than its radius
    // would be a spindle: no exact pcurves at the half turn's section.
    let spindle = half_sec.iter().any(|g| match &g.curve {
        // A centre on the axis turns to a sphere, which is sound.
        crate::geom::Curve2::Circle2(c) => {
            let x = c.frame().origin().x.abs();
            x > SHORTEST && x <= c.radius() + SHORTEST
        }
        _ => false,
    });
    if spindle {
        return Err(bad(FormSize::Width, s));
    }
    let (path, ends) = path_of(s)?;
    let z = s.frame.z().get();
    let body = capped(piece, &path, ends, z, full, half_sec)?;
    let cut_body = capped(
        cut,
        &path,
        ends,
        z,
        rect(-half, half, -2.0 * t, t),
        rect(0.0, half, -2.0 * t, t),
    )?;
    Ok((body, cut_body, half))
}

/// The region inside `lp` (a counterclockwise loop in the spec's frame),
/// from `z0` to `z0 + h` along its normal, keyed `key`.
fn slab(key: OpKey, s: &FormSpec, lp: Vec<Segment>, z0: f64, h: f64) -> Result<Body, Error> {
    let f = s.frame;
    let z = f.z().get();
    let base = Frame::new(f.origin() + z * z0, z, f.x().get())?;
    Ok(crate::sweep::extrude(key, &profile(base, lp)?, z, 0.0, h)?.0)
}

/// The loop's start and its unit tangent, in the world.
fn start_of(s: &FormSpec, lp: &[Segment]) -> Result<(Point3, Vector3), Error> {
    let f = s.frame;
    let g = &lp[0];
    let p = chain::ends(g).0;
    let v = chain::tangent(g, g.t0).ok_or(Error::Degenerate)?;
    Ok((
        f.to_world(p.x, p.y, 0.0),
        f.x().get() * v.x + f.y().get() * v.y,
    ))
}

/// The loop as a closed path on the side.
fn loop_path(s: &FormSpec, lp: &[Segment]) -> Result<Path, Error> {
    let segments = lp
        .iter()
        .map(|g| {
            Ok(PathSegment {
                key: g.key,
                curve: crate::sweep::place::curve(&s.frame, &g.curve)?,
                range: [g.t0, g.t1],
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(Path { segments })
}

fn offset(
    piece: OpKey,
    cut: OpKey,
    s: &FormSpec,
    t: f64,
    sign: f64,
) -> Result<(Body, Body, f64), Error> {
    let FormShape::Offset { height, run } = s.shape else {
        unreachable!("an offset");
    };
    if !(height.is_finite() && height > t) {
        return Err(bad(FormSize::Height, s));
    }
    if !(run.is_finite() && run > 0.0) {
        return Err(bad(FormSize::Ramp, s));
    }
    let lp = chain::counterclockwise(&s.chain, 10).ok_or_else(|| bad(FormSize::Width, s))?;
    let lead = (s.radius + t) + t;
    // Across the loop, walking inward (left of a counterclockwise loop):
    // the sheet's lead, the ramp up (or down) to the raised plate's lead;
    // the sheet behind, on the walk's right.
    let pts = [
        Point2::new(-(run + lead), 0.0),
        Point2::new(-run, 0.0),
        Point2::new(0.0, sign * height),
        Point2::new(lead, sign * height),
    ];
    let sec = bent(&pts, t, s.radius, false).ok_or_else(|| bad(FormSize::Ramp, s))?;
    let z = s.frame.z().get();
    let (p0, t0) = start_of(s, &lp)?;
    let (ring, _) = along(
        piece,
        &across(p0, z.cross(t0), z, sec)?,
        &loop_path(s, &lp)?,
        &AlongOptions::default(),
    )?;
    let inner = chain::offset(&lp, lead, 30).ok_or_else(|| bad(FormSize::Width, s))?;
    let plate = slab(part(piece, 1), s, inner, sign * height - t, t)?;
    let body = joined(piece, &ring, &[(1, plate)])?;
    let outer = chain::offset(&lp, -(run + lead), 40).ok_or_else(|| bad(FormSize::Width, s))?;
    let cut_body = slab(cut, s, outer, -2.0 * t, 3.0 * t)?;
    Ok((body, cut_body, run + lead))
}

fn cutout(
    piece: OpKey,
    cut: OpKey,
    s: &FormSpec,
    t: f64,
    sign: f64,
) -> Result<(Body, Body, f64), Error> {
    let FormShape::FlangedCutout { height } = s.shape else {
        unreachable!("a flanged cut-out");
    };
    if !(height.is_finite() && height > t) {
        return Err(bad(FormSize::Height, s));
    }
    let lp = chain::counterclockwise(&s.chain, 10).ok_or_else(|| bad(FormSize::Width, s))?;
    let up = sign > 0.0;
    // As an extruded hole's: the collar outside the hole's edge up, at it
    // down; the bend's root; a thickness past it. Walking inward, the
    // sheet on the right.
    let collar = if up { t } else { 0.0 };
    let root = collar + if up { s.radius } else { s.radius + t };
    let rim = root + t;
    let pts = [
        Point2::new(-rim, 0.0),
        Point2::new(-collar, 0.0),
        Point2::new(-collar, sign * height),
    ];
    let sec = bent(&pts, t, s.radius, false).ok_or_else(|| bad(FormSize::Height, s))?;
    let z = s.frame.z().get();
    let (p0, t0) = start_of(s, &lp)?;
    let (body, _) = along(
        piece,
        &across(p0, z.cross(t0), z, sec)?,
        &loop_path(s, &lp)?,
        &AlongOptions::default(),
    )?;
    let outer = chain::offset(&lp, -rim, 40).ok_or_else(|| bad(FormSize::Width, s))?;
    let cut_body = slab(cut, s, outer, -2.0 * t, 3.0 * t)?;
    Ok((body, cut_body, rim))
}
