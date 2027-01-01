//! A form's tools in its frame (`x` along it, `z` out of the sketched
//! side, the sheet `t` behind that side): its piece, the sheet's section
//! along the form's die line revolved (a dimple) or extruded across its
//! width (a bridge); and its cut, the footprint through the sheet and
//! `t` past both sides. The piece's rim lies on the cut's walls, face to
//! face, as a flange's bend meets its trim.

use super::super::flange::plan::SHORTEST;
use super::super::{BeadEnd, FormShape, FormSpec, OpenSide};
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

/// The faces of `body` lying in the plane through `p` square to `t`: a
/// sweep's end face there, or a round cap's two half faces (ryukei 37).
/// Floats pick them: a glue is a hint the boolean certifies.
pub(crate) fn end_faces(body: &Body, p: Point3, t: Vector3) -> Vec<crate::topo::FaceId> {
    let along = t * (1.0 / t.length());
    let mut out: Vec<crate::topo::FaceId> = body
        .faces()
        .filter(|&f| {
            let Some(crate::geom::Surface::Plane(pl)) = body.surface(body.faces[f].surface) else {
                return false;
            };
            let fr = pl.frame();
            let n = fr.z().get();
            n.cross(along).length() <= crate::tol::ANGULAR_RESOLUTION
                && n.dot(fr.origin() - p).abs() <= crate::tol::LINEAR_RESOLUTION
        })
        .collect();
    out.sort_unstable();
    out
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

/// Where a form runs out through a wall (ryucad 45.A).
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenEnd {
    /// A point the wall must hold.
    pub(crate) at: Point3,
    /// The wall's outward normal there.
    pub(crate) out: Vector3,
    /// Whether the path meets the wall square (within the angular
    /// resolution): a bead's end is by construction; an offset's open
    /// stretch's neighbours must leave it so.
    pub(crate) square: bool,
}

/// Each open bead
/// end's point and outward direction (`-` the path's start tangent, `+`
/// its end tangent), and each open stretch of an offset's loop, its
/// middle and outward normal (right of the loop run counterclockwise),
/// in the world. `Err` (the form's length) where the chain can't be read.
pub(crate) fn open_ends(s: &FormSpec) -> Result<Vec<OpenEnd>, Error> {
    let s = &FormSpec {
        chain: chain::forward(&s.chain).ok_or_else(|| bad(FormSize::Length, s))?,
        ..s.clone()
    };
    let f = s.frame;
    let dir = |v: crate::geom::Vector2| f.x().get() * v.x + f.y().get() * v.y;
    match s.shape {
        FormShape::Bead { ends, .. } if !s.chain.is_empty() => {
            let (_, [(p0, t0), (p1, t1)]) = path_of(s)?;
            let mut out = Vec::new();
            let end = |at, out| OpenEnd {
                at,
                out,
                square: true,
            };
            if ends[0] == super::super::BeadEnd::Open {
                out.push(end(p0, t0 * -1.0));
            }
            if ends[1] == super::super::BeadEnd::Open {
                out.push(end(p1, t1));
            }
            Ok(out)
        }
        FormShape::Offset { .. } if !s.open.is_empty() => {
            let lp =
                chain::counterclockwise(&s.chain, 10).ok_or_else(|| bad(FormSize::Width, s))?;
            let k = open_in_loop(s, &lp)?;
            k.into_iter()
                .map(|i| {
                    let g = &lp[i];
                    let (a, b) = chain::ends(g);
                    let m = a + (b - a) * 0.5;
                    let u = chain::tangent(g, g.t0).ok_or(Error::Degenerate)?;
                    let right = crate::geom::Vector2::new(u.y, -u.x);
                    let n = lp.len();
                    let (before, after) = (&lp[(i + n - 1) % n], &lp[(i + 1) % n]);
                    let across = |v: Option<crate::geom::Vector2>| {
                        v.is_some_and(|v| {
                            (v.x * u.x + v.y * u.y).abs() <= crate::tol::ANGULAR_RESOLUTION
                        })
                    };
                    Ok(OpenEnd {
                        at: f.to_world(m.x, m.y, 0.0),
                        out: dir(right),
                        square: across(chain::tangent(before, before.t1))
                            && across(chain::tangent(after, after.t0)),
                    })
                })
                .collect()
        }
        _ => Ok(Vec::new()),
    }
}

/// The spec's open stretches as indices into `lp` (its loop run
/// counterclockwise by `chain::counterclockwise`, which reverses the
/// order of a clockwise one), sorted; each a line whose neighbours are
/// not open. `Err` (the form's width) otherwise.
pub(crate) fn open_in_loop(s: &FormSpec, lp: &[Segment]) -> Result<Vec<usize>, Error> {
    let n = s.chain.len();
    let same = lp.len() == n
        && lp
            .iter()
            .zip(&s.chain)
            .all(|(a, b)| chain::ends(a).0 == chain::ends(b).0);
    let mut out: Vec<usize> = s
        .open
        .iter()
        .map(|&i| {
            if i >= n {
                // Refused below as out of range.
                n
            } else if same {
                i
            } else {
                n - 1 - i
            }
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    for &i in &out {
        let line = i < n && matches!(lp[i].curve, crate::geom::Curve2::Line2(_));
        let lonely = !out.contains(&((i + 1) % n)) && !out.contains(&((i + n - 1) % n));
        if !(line && lonely) || out.len() == n {
            return Err(bad(FormSize::Width, s));
        }
    }
    Ok(out)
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

/// How `capped` closes one end of a sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Close {
    /// Not at all: the sweep's own planar end face.
    Open,
    /// By `half` turned half a turn about `z` (42.D).
    Round,
    /// Square in plan, `reach` past the end: `full` extruded on and cut
    /// to the side walls `|y| >= x`, `half` turned a quarter turn and
    /// extruded across, cut to the end wall `|y| <= x` (ryucad 45.B). A
    /// `boxed` end (a cut's) is `full` extruded on alone.
    Square { reach: f64, boxed: bool },
}

/// A square end at `p`, `out` the path's outward tangent there: its two
/// side walls (`half` extruded on, left and right) cut to `|y| >= x`, and
/// its end wall (`half` turned a quarter turn, extruded across) cut to
/// `|y| <= x`; keyed `part(key, base + k)`: 1 and 2 the side walls, 3 the
/// end wall, 4 the wedge `|y| <= x`, 5 to 7 the cuts. A `boxed` end (a
/// cut's) is `full` extruded on alone, `base + 1`.
#[allow(clippy::too_many_arguments)]
fn square_end(
    key: OpKey,
    base: u128,
    p: Point3,
    out: Vector3,
    z: Vector3,
    full: &[Segment],
    half: &[Segment],
    reach: f64,
    boxed: bool,
) -> Result<Vec<(u128, Body)>, Error> {
    let u = z.cross(out);
    if boxed {
        let (sides, _) = crate::sweep::extrude(
            part(key, base + 1),
            &across(p, u, z, full.to_vec())?,
            out,
            0.0,
            reach,
        )?;
        return Ok(vec![(base + 1, sides)]);
    }
    // The wedge `|y| <= x` ahead of the end, past the walls every way.
    let big = 2.0 * reach;
    let tri = [
        Point2::new(0.0, 0.0),
        Point2::new(big, -big),
        Point2::new(big, big),
    ];
    let lp = (0..3)
        .map(|k| super::section::line(10 + k as u128, tri[k], tri[(k + 1) % 3]).expect("a side"))
        .collect();
    let (wedge, _) = crate::sweep::extrude(
        part(key, base + 4),
        &profile(Frame::new(p - z * big, z, out)?, lp)?,
        z,
        0.0,
        2.0 * big,
    )?;
    let tool = [Tool {
        key: ToolKey(1),
        body: &wedge,
        place: Rigid::IDENTITY,
    }];
    let mut out_pieces = Vec::new();
    // The half section runs from the axis out along its first coordinate:
    // `u` for the left wall, `-u` for the right.
    for (k, side) in [(1u128, u), (2, u * -1.0)] {
        let (wall, _) = crate::sweep::extrude(
            part(key, base + 10 + k),
            &across(p, side, z, half.to_vec())?,
            out,
            0.0,
            reach,
        )?;
        let wall = boolean(part(key, base + 4 + k), BooleanOp::Subtract, &wall, &tool)?.0;
        out_pieces.push((base + k, wall));
    }
    let (wall, _) = crate::sweep::extrude(
        part(key, base + 13),
        &across(p, out, z, half.to_vec())?,
        u,
        -reach,
        reach,
    )?;
    let wall = boolean(part(key, base + 7), BooleanOp::Intersect, &wall, &tool)?.0;
    out_pieces.push((base + 3, wall));
    Ok(out_pieces)
}

/// `full` swept along `path`, closed at each end as `close` says: the
/// sweep keyed `key`, a round end's cap `part(key, 1)` (start) or
/// `part(key, 2)` (end), a square end's pieces under `part(key, 10..)`
/// (start) or `part(key, 20..)` (end), made one body by `part(key, 3)`.
/// An end left open ends in the sweep's own planar end face, square to
/// the path (ryucad 45.A); with neither end closed the sweep is the
/// body, unjoined.
#[allow(clippy::too_many_arguments)]
fn capped(
    key: OpKey,
    path: &Path,
    [(p0, t0), (p1, t1)]: [(Point3, Vector3); 2],
    z: Vector3,
    full: Vec<Segment>,
    half: Vec<Segment>,
    close: [Close; 2],
) -> Result<Body, Error> {
    let u0 = z.cross(t0);
    let (body, _) = along(
        key,
        &across(p0, u0, z, full.clone())?,
        path,
        &AlongOptions::default(),
    )?;
    closed_ends(key, body, [(p0, t0), (p1, t1)], z, full, half, close)
}

/// `body` (a sweep along a path ending at `p0` and `p1`, tangents `t0`
/// and `t1`) closed at each end as `close` says, keyed as [`capped`]
/// keys it.
fn closed_ends(
    key: OpKey,
    body: Body,
    [(p0, t0), (p1, t1)]: [(Point3, Vector3); 2],
    z: Vector3,
    full: Vec<Segment>,
    half: Vec<Segment>,
    close: [Close; 2],
) -> Result<Body, Error> {
    let u0 = z.cross(t0);
    let mut caps = Vec::new();
    match close[0] {
        Close::Open => {}
        Close::Round => {
            let (start, _) = revolve(
                part(key, 1),
                &across(p0, u0, z, half.clone())?,
                Axis::new(p0, z)?,
                0.0,
                PI,
            )?;
            caps.push((1, start));
        }
        Close::Square { reach, boxed } => caps.extend(square_end(
            key,
            10,
            p0,
            t0 * -1.0,
            z,
            &full,
            &half,
            reach,
            boxed,
        )?),
    }
    match close[1] {
        Close::Open => {}
        Close::Round => {
            let u1 = z.cross(t1);
            let (end, _) = revolve(
                part(key, 2),
                &across(p1, u1, z, half)?,
                Axis::new(p1, z * -1.0)?,
                0.0,
                PI,
            )?;
            caps.push((2, end));
        }
        Close::Square { reach, boxed } => {
            caps.extend(square_end(key, 20, p1, t1, z, &full, &half, reach, boxed)?)
        }
    }
    if caps.is_empty() {
        return Ok(body);
    }
    // Each round cap glued to the sweep's end face it stands on: the
    // faces either side of their shared section meet along it as known
    // seams, not traced (ryukei 37, #1541: a bend's cylinder against its
    // torus traced for about 3 s). A glue whose faces aren't found is
    // left out, and its cap is united as any other.
    let mut glue = Vec::new();
    for (i, (k, cap)) in caps.iter().enumerate() {
        let (p, t) = match *k {
            1 if close[0] == Close::Round => (p0, t0),
            2 if close[1] == Close::Round => (p1, t1),
            _ => continue,
        };
        let (target_faces, tool_faces) = (end_faces(&body, p, t), end_faces(cap, p, t));
        if !target_faces.is_empty() && !tool_faces.is_empty() {
            glue.push(crate::intersect::Glue {
                tool: i + 1,
                target_faces,
                tool_faces,
            });
        }
    }
    if glue.is_empty() || join_only() {
        return joined(key, &body, &caps);
    }
    glued_join(key, &body, &caps, &glue)
}

// The old join, for tests comparing glued caps with it (ryukei 37).
#[cfg(test)]
thread_local!(pub(crate) static JOIN_ONLY: core::cell::Cell<bool> = const { core::cell::Cell::new(false) });

#[cfg(test)]
fn join_only() -> bool {
    JOIN_ONLY.with(core::cell::Cell::get)
}

#[cfg(not(test))]
fn join_only() -> bool {
    false
}

/// [`joined`] with `glue` ([`crate::boolean::unite_glued`]): one body
/// under the piece's part 3, each cheek its part's tool.
fn glued_join(
    piece: OpKey,
    body: &Body,
    cheeks: &[(u128, Body)],
    glue: &[crate::intersect::Glue],
) -> Result<Body, Error> {
    let tools: Vec<Tool<'_>> = cheeks
        .iter()
        .map(|(k, b)| Tool {
            key: ToolKey(part(piece, *k).0),
            body: b,
            place: Rigid::IDENTITY,
        })
        .collect();
    Ok(crate::boolean::unite_glued(part(piece, 3), body, &tools, glue)?.0)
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

/// A flat bead's drawn line (its mould line on the sketched side) across
/// it, from `-h` (or from its axis) to `h`: leads, 45 deg walls, floor.
fn flat_drawn(width: f64, depth: f64, h: f64, sign: f64, from_axis: bool) -> Vec<Point2> {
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
}

/// How far a bead's sweep stops short of a ramp end (ryucad 45.B), the
/// ramp's piece carrying the floor's bend from there: the bend's whole
/// tangent behind the kink, and a sheet's thickness.
pub(crate) fn ramp_back(s: &FormSpec, t: f64, run: f64) -> f64 {
    let FormShape::Bead { depth, .. } = s.shape else {
        return 0.0;
    };
    (s.radius + t) * crate::math::tan(0.5 * crate::math::atan2(depth, run)) + t
}

/// The straight lead-out at each end of a bead's path that ends in an arc
/// (#1715, question 2034), start and end of its forward chain: a sheet's
/// thickness before a square end, and a ramp's [`ramp_back`] besides.
/// None at a round or open end, after a line, or for another form.
pub(crate) fn lead_outs(s: &FormSpec, t: f64) -> [Option<f64>; 2] {
    let FormShape::Bead { ends, .. } = s.shape else {
        return [None, None];
    };
    let Some(c) = chain::forward(&s.chain) else {
        return [None, None];
    };
    let (Some(first), Some(last)) = (c.first(), c.last()) else {
        return [None, None];
    };
    let arc = |g: &Segment| !matches!(g.curve, crate::geom::Curve2::Line2(_));
    let run_on = |e: BeadEnd| match e {
        BeadEnd::Square => Some(t),
        BeadEnd::Ramp { run } => Some(t + ramp_back(s, t, run)),
        _ => None,
    };
    [
        run_on(ends[0]).filter(|_| arc(first)),
        run_on(ends[1]).filter(|_| arc(last)),
    ]
}

/// A bead's spec with its [`lead_outs`] drawn on (#1715): its forward
/// chain run straight on along the arc's tangent, so the end's pieces
/// meet the sweep on a straight run's cylinders and planes, never tangent
/// to its tori. Lines keyed 93 (before the start) and 94 (after the end).
/// Any other spec as it is.
pub(crate) fn bead_lead_out(s: &FormSpec, t: f64) -> FormSpec {
    let [before, after] = lead_outs(s, t);
    if before.is_none() && after.is_none() {
        return s.clone();
    }
    let Some(mut c) = chain::forward(&s.chain) else {
        return s.clone();
    };
    if let Some(e) = after {
        let g = &c[c.len() - 1];
        let b = chain::ends(g).1;
        if let Some(l) =
            chain::tangent(g, g.t1).and_then(|tb| super::section::line(94, b, b + tb * e))
        {
            c.push(l);
        }
    }
    if let Some(e) = before {
        let g = &c[0];
        let a = chain::ends(g).0;
        if let Some(l) =
            chain::tangent(g, g.t0).and_then(|ta| super::section::line(93, a - ta * e, a))
        {
            c.insert(0, l);
        }
    }
    FormSpec {
        chain: c,
        ..s.clone()
    }
}

/// The region under a chain running right to left (ryucad 45.B): the
/// chain, down from its left end to `bottom`, along to below its right
/// end, and up: counterclockwise.
fn under_chain(chain: Vec<Segment>, bottom: f64) -> Option<Vec<Segment>> {
    let (r, _) = chain::ends(chain.first()?);
    let (_, l) = chain::ends(chain.last()?);
    let mut ring = chain;
    ring.push(super::section::line(601, l, Point2::new(l.x, bottom))?);
    ring.push(super::section::line(
        602,
        Point2::new(l.x, bottom),
        Point2::new(r.x, bottom),
    )?);
    ring.push(super::section::line(603, Point2::new(r.x, bottom), r)?);
    Some(ring)
}

/// The drawn (top) and offset (bottom) sides of `pts`' bent section, the
/// material below, each right to left (ryucad 45.B): the drawn side from
/// the section of `pts` reversed with the material on its left, so both
/// sides' bends are those of `bent(pts, t, r, false)`.
fn bent_sides(pts: &[Point2], t: f64, r: f64) -> Option<(Vec<Segment>, Vec<Segment>)> {
    let rev: Vec<Point2> = pts.iter().rev().copied().collect();
    let top: Vec<Segment> = super::section::bent(&rev, t, r, true)?
        .into_iter()
        .take_while(|g| g.key.0 != 1)
        .collect();
    let bottom: Vec<Segment> = super::section::bent(pts, t, r, false)?
        .into_iter()
        .skip_while(|g| g.key.0 != 1)
        .skip(1)
        .take_while(|g| g.key.0 != 2)
        .collect();
    Some((top, bottom))
}

/// A ramp end at `p`, `out` the path's outward tangent there (ryucad
/// 45.B), its bends drawn rather than blended: the bead's bent section
/// across `T` and the ramp's bent line along `R` (the floor, its bend at
/// the kink, the ramp, its bend into the sheet, the sheet), each the
/// region under its drawn side less the region under its offset side,
/// met (a bead standing up) or joined (down), cut to `x ∈ [-back,
/// reach]`, `|y| <= h`. Keyed `part(key, base + 1..=9)`.
#[allow(clippy::too_many_arguments)]
fn ramp_piece(
    key: OpKey,
    base: u128,
    p: Point3,
    out: Vector3,
    z: Vector3,
    drawn: &[Point2],
    run: f64,
    back: f64,
    reach: f64,
    t: f64,
    r: f64,
    up: bool,
) -> Result<Body, Error> {
    let u = z.cross(out);
    let n = drawn.len();
    let h = drawn[n - 1].x;
    let sd = drawn[n / 2].y;
    let big = 4.0 * (reach + back + h + sd.abs());
    let k = |j: u128| part(key, base + j);
    let xk = ramp_kink(sd.abs(), run, t, up);
    let across_at = |y: f64| {
        let mut v = drawn.to_vec();
        v[0].x = -y;
        v[n - 1].x = y;
        v
    };
    let along_at = |x0: f64, x1: f64| {
        vec![
            Point2::new(x0, sd),
            Point2::new(xk, sd),
            Point2::new(xk + run, 0.0),
            Point2::new(x1, 0.0),
        ]
    };
    let prism = |j, frame: Frame, ring: Vec<Segment>, dir: Vector3, a: f64, b: f64| {
        Ok::<Body, Error>(crate::sweep::extrude(k(j), &profile(frame, ring)?, dir, a, b)?.0)
    };
    let sides = |pts: &[Point2]| bent_sides(pts, t, r).ok_or(Error::Degenerate);
    let (ta, ba) = sides(&across_at(2.0 * h))?;
    let (tr, br) = sides(&along_at(-2.0 * (back + reach), 3.0 * reach))?;
    let below = |c: Vec<Segment>, bottom: f64| under_chain(c, bottom).ok_or(Error::Degenerate);
    let fa = Frame::new(p, out, u)?;
    let fr = Frame::new(p, u * -1.0, out)?;
    let (l, w) = (back + reach, 3.0 * h);
    let a1 = prism(1, fa, below(ta, -big)?, out, -2.0 * l, 2.0 * l)?;
    let a2 = prism(2, fr, below(tr, -big)?, u, -w, w)?;
    let b1 = prism(4, fa, below(ba, -2.0 * big)?, out, -3.0 * l, 3.0 * l)?;
    let b2 = prism(5, fr, below(br, -2.0 * big)?, u, -2.0 * w, 2.0 * w)?;
    let op = if up {
        BooleanOp::Intersect
    } else {
        BooleanOp::Unite
    };
    let tool = |b| {
        [Tool {
            key: ToolKey(1),
            body: b,
            place: Rigid::IDENTITY,
        }]
    };
    let a = boolean(k(3), op, &a1, &tool(&a2))?.0;
    let b = boolean(k(6), op, &b1, &tool(&b2))?.0;
    let m = boolean(k(7), BooleanOp::Subtract, &a, &tool(&b))?.0;
    let (bx, _) = crate::sweep::extrude(
        k(8),
        &profile(fa, rect(-h, h, -big, big))?,
        out,
        -back,
        reach,
    )?;
    Ok(boolean(k(9), BooleanOp::Intersect, &m, &tool(&bx))?.0)
}

/// Where a ramp's drawn kink lies past the path's end (ryucad 45.B): a
/// bead standing up puts its floor bend's inside corner, `t tan(φ/2)`
/// behind the drawn one, on the end; a bead standing down's inside is
/// its drawn side.
pub(crate) fn ramp_kink(depth: f64, run: f64, t: f64, up: bool) -> f64 {
    if up {
        t * crate::math::tan(0.5 * crate::math::atan2(depth, run))
    } else {
        0.0
    }
}

/// How far a bead's end reaches past its path's end (ryucad 45.B): the
/// half width `h` at a round or square end, the kink, run and lead at a
/// ramp, nothing at an open one.
pub(crate) fn bead_end_reach(s: &FormSpec, t: f64, end: BeadEnd, h: f64) -> f64 {
    let FormShape::Bead { depth, .. } = s.shape else {
        return h;
    };
    match end {
        BeadEnd::Open => 0.0,
        BeadEnd::Round | BeadEnd::Square => h,
        BeadEnd::Ramp { run } => ramp_kink(depth, run, t, s.up) + run + (s.radius + t) + t,
    }
}

/// A flat bead's footprint half width: half its width, its bend and a
/// thickness of lead. The one sum both the tools' reach and the outline
/// ryucad marks take, so they're the same bits (#1973).
pub(crate) fn flat_bead_half(width: f64, radius: f64, t: f64) -> f64 {
    0.5 * width + (radius + t) + t
}

/// A bead's full section across its path and its half section from the
/// axis out (first coordinate across, second out of the sheet), and the
/// footprint's half width `h`.
pub(crate) fn bead_sections(
    s: &FormSpec,
    t: f64,
    sign: f64,
) -> Result<(Vec<Segment>, Vec<Segment>, f64), Error> {
    let FormShape::Bead {
        width,
        depth,
        profile: kind,
        ..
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
    Ok(match kind {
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
            let h = flat_bead_half(width, s.radius, t);
            let pts = |from_axis: bool| flat_drawn(width, depth, h, sign, from_axis);
            let full =
                bent(&pts(false), t, s.radius, false).ok_or_else(|| bad(FormSize::Width, s))?;
            let hs = bent(&pts(true), t, s.radius, false).ok_or_else(|| bad(FormSize::Width, s))?;
            (full, hs, h)
        }
    })
}

fn bead(
    piece: OpKey,
    cut: OpKey,
    s: &FormSpec,
    t: f64,
    sign: f64,
) -> Result<(Body, Body, f64), Error> {
    // A square or ramp end after an arc runs on straight first (#1715).
    let s = &bead_lead_out(s, t);
    let FormShape::Bead {
        width,
        depth,
        profile: kind,
        ends: bead_ends,
    } = s.shape
    else {
        unreachable!("a bead");
    };
    let (full, half_sec, half) = bead_sections(s, t, sign)?;
    // A square end's half section mitred at its reach: its inner run
    // (the first segment, from the axis) must end inside the reach, or it
    // crosses the other half at the mitre.
    if bead_ends.contains(&BeadEnd::Square)
        && half_sec
            .first()
            .is_some_and(|g| chain::ends(g).1.x.abs() > half)
    {
        return Err(bad(FormSize::Width, s));
    }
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
    if spindle && bead_ends.contains(&super::super::BeadEnd::Round) {
        return Err(bad(FormSize::Width, s));
    }
    let (path, ends) = path_of(s)?;
    let z = s.frame.z().get();
    let closed = bead_ends.map(|e| e != super::super::BeadEnd::Open);
    let up = sign > 0.0;
    let ramp_reach = |run: f64| bead_end_reach(s, t, BeadEnd::Ramp { run }, half);
    let close = |boxed: bool| {
        bead_ends.map(|e| match e {
            BeadEnd::Open => Close::Open,
            BeadEnd::Round => Close::Round,
            BeadEnd::Square => Close::Square { reach: half, boxed },
            BeadEnd::Ramp { run } => Close::Square {
                reach: ramp_reach(run),
                boxed,
            },
        })
    };
    let ramps = bead_ends.map(|e| match e {
        BeadEnd::Ramp { run } => Some(run),
        _ => None,
    });
    let body = if ramps == [None, None] {
        capped(piece, &path, ends, z, full, half_sec, close(false))?
    } else {
        // Each ramp end a piece of bent prisms (ryucad 45.B), united face
        // to face to the section swept along the path stopped short of
        // it, the other ends closed as ever. Not blended: a blend of the
        // sharp ramp built or failed by the form's name (#1711).
        if kind != super::super::BeadProfile::Flat {
            return Err(bad(FormSize::Ramp, s));
        }
        for run in ramps.into_iter().flatten() {
            // The ramp's two bends, `r` and `r + t` drawn, along its slope.
            let slope = crate::math::hypot(run, depth);
            let half_turn = 0.5 * crate::math::atan2(depth, run);
            let bends = (2.0 * s.radius + t) * crate::math::tan(half_turn);
            if !(run.is_finite() && run > 0.0 && bends < slope) {
                return Err(bad(FormSize::Ramp, s));
            }
        }
        let drawn = flat_drawn(width, depth, half, sign, false);
        // The sweep stops `back` short of each ramp end, the ramp's piece
        // carrying the floor's bend from there (its whole tangent behind
        // the kink, and a sheet's thickness).
        let back = |run: f64| ramp_back(s, t, run);
        let mut trimmed = s.clone();
        let last = trimmed.chain.len() - 1;
        for (k, run) in ramps.iter().enumerate() {
            if let Some(run) = *run {
                let g = &mut trimmed.chain[if k == 0 { 0 } else { last }];
                let straight = matches!(g.curve, crate::geom::Curve2::Line2(_));
                if !straight || g.t1 - g.t0 <= back(run) + SHORTEST {
                    return Err(bad(FormSize::Length, s));
                }
                if k == 0 {
                    g.t0 += back(run);
                } else {
                    g.t1 -= back(run);
                }
            }
        }
        let (short, short_ends) = path_of(&trimmed)?;
        let all = close(false);
        let rest = [0, 1].map(|k| {
            if ramps[k].is_some() {
                Close::Open
            } else {
                all[k]
            }
        });
        let body = capped(
            piece,
            &short,
            short_ends,
            z,
            full.clone(),
            half_sec.clone(),
            rest,
        )?;
        let mut pieces = Vec::new();
        for (k, run) in ramps.iter().enumerate() {
            if let Some(run) = *run {
                let (p, tv) = ends[k];
                let out = if k == 0 { tv * -1.0 } else { tv };
                let base = 30 + 10 * k as u128;
                let e = ramp_piece(
                    piece,
                    base,
                    p,
                    out,
                    z,
                    &drawn,
                    run,
                    back(run),
                    ramp_reach(run),
                    t,
                    s.radius,
                    up,
                )?;
                pieces.push((base, e));
            }
        }
        let tools: Vec<Tool<'_>> = pieces
            .iter()
            .map(|(k, b)| Tool {
                key: ToolKey(part(piece, *k).0),
                body: b,
                place: Rigid::IDENTITY,
            })
            .collect();
        boolean(part(piece, 50), BooleanOp::Unite, &body, &tools)?.0
    };
    // An open end's cut runs `2t` on past its wall, so the plate's wall
    // is cut back round the bead's mouth with no face left in the
    // wall's plane.
    let longer;
    let (cut_path, cut_ends) = if closed == [true, true] {
        (&path, ends)
    } else {
        let mut c = s.chain.clone();
        let (first, last) = (&c[0], &c[c.len() - 1]);
        let (a, ta) = (chain::ends(first).0, chain::tangent(first, first.t0));
        let (b, tb) = (chain::ends(last).1, chain::tangent(last, last.t1));
        let (ta, tb) = (ta.ok_or(Error::Degenerate)?, tb.ok_or(Error::Degenerate)?);
        if !closed[0] {
            let l = super::section::line(91, a - ta * (2.0 * t), a).ok_or(Error::Degenerate)?;
            c.insert(0, l);
        }
        if !closed[1] {
            c.push(super::section::line(92, b, b + tb * (2.0 * t)).ok_or(Error::Degenerate)?);
        }
        longer = path_of(&FormSpec {
            chain: c,
            ..s.clone()
        })?;
        (&longer.0, longer.1)
    };
    let cut_body = capped(
        cut,
        cut_path,
        cut_ends,
        z,
        rect(-half, half, -2.0 * t, t),
        rect(0.0, half, -2.0 * t, t),
        close(true),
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

/// An offset's raised plate where it lies in the flat sheet, `past` beyond
/// each of the sheet's sides, and how far it is lifted (#2639); `None` for
/// any other form.
pub(crate) fn plate(
    key: OpKey,
    s: &FormSpec,
    t: f64,
    past: f64,
) -> Result<Option<(Body, Vector3)>, Error> {
    let FormShape::Offset { height, .. } = s.shape else {
        return Ok(None);
    };
    let fwd = chain::forward(&s.chain).ok_or_else(|| bad(FormSize::Length, s))?;
    let lp = chain::counterclockwise(&fwd, 10).ok_or_else(|| bad(FormSize::Width, s))?;
    let open = open_in_loop(s, &lp)?;
    let lead = (s.radius + t) + t;
    let inner = mixed(&lp, lead, 0.0, &open, 30).ok_or_else(|| bad(FormSize::Width, s))?;
    let body = slab(key, s, inner, -t - past, t + 2.0 * past)?;
    let lift = if s.up { height } else { -height };
    Ok(Some((body, s.frame.z().get() * lift)))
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

/// `lp` (counterclockwise) moved `d` to its left, as `chain::offset`
/// moves it, but each `open` stretch (a line) moved `d_open` instead:
/// shortened (or lengthened) by `d` at each end where its neighbours,
/// square to it, now meet its line, and joined to them across the step
/// `d_open - 0` by a short line where `d_open` isn't zero. Keyed from
/// `base`.
pub(crate) fn mixed(
    lp: &[Segment],
    d: f64,
    d_open: f64,
    open: &[usize],
    base: u128,
) -> Option<Vec<Segment>> {
    if open.is_empty() {
        return chain::offset(lp, d, base);
    }
    let moved = chain::offset(lp, d, base)?;
    let mut out = Vec::with_capacity(moved.len() + 2 * open.len());
    for (i, m) in moved.into_iter().enumerate() {
        if !open.contains(&i) {
            out.push(m);
            continue;
        }
        let g = &lp[i];
        let (a, b) = chain::ends(g);
        let u = chain::tangent(g, g.t0)?;
        let left = crate::geom::Vector2::new(-u.y, u.x);
        let (a1, b1) = (a + u * d, b - u * d);
        let (a2, b2) = (a1 + left * d_open, b1 + left * d_open);
        let k = base + 100 + 3 * i as u128;
        if d_open != 0.0 {
            out.push(super::section::line(k, a1, a2)?);
        }
        out.push(super::section::line(base + i as u128, a2, b2)?);
        if d_open != 0.0 {
            out.push(super::section::line(k + 1, b2, b1)?);
        }
    }
    Some(out)
}

/// The runs of `lp` between its open stretches, each from the stretch
/// after one open stretch to the one before the next.
fn runs(lp: &[Segment], open: &[usize]) -> Vec<Vec<Segment>> {
    let n = lp.len();
    open.iter()
        .enumerate()
        .map(|(j, &o)| {
            let next = open[(j + 1) % open.len()];
            let mut run = Vec::new();
            let mut i = (o + 1) % n;
            while i != next {
                run.push(lp[i].clone());
                i = (i + 1) % n;
            }
            run
        })
        .filter(|r| !r.is_empty())
        .collect()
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
    let open = open_in_loop(s, &lp)?;
    if !open.is_empty() {
        // Each run of ramped stretches swept as an open path, its ends
        // square in the walls; the plate kept on the walls along the
        // open stretches, the cut `2t` past them.
        let mut tools: Vec<(u128, Body)> = Vec::new();
        let mut first = None;
        for (r, run) in runs(&lp, &open).iter().enumerate() {
            let (p0, t0) = start_of(s, run)?;
            let key = if r == 0 {
                piece
            } else {
                part(piece, 10 + r as u128)
            };
            let (b, _) = along(
                key,
                &across(p0, z.cross(t0), z, sec.clone())?,
                &loop_path(s, run)?,
                &AlongOptions::default(),
            )?;
            if r == 0 {
                first = Some(b);
            } else {
                tools.push((10 + r as u128, b));
            }
        }
        let ring = first.ok_or_else(|| bad(FormSize::Width, s))?;
        let inner = mixed(&lp, lead, 0.0, &open, 30).ok_or_else(|| bad(FormSize::Width, s))?;
        tools.push((1, slab(part(piece, 1), s, inner, sign * height - t, t)?));
        let body = joined(piece, &ring, &tools)?;
        let outer = mixed(&lp, -(run + lead), -2.0 * t, &open, 40)
            .ok_or_else(|| bad(FormSize::Width, s))?;
        let cut_body = slab(cut, s, outer, -2.0 * t, 3.0 * t)?;
        return Ok((body, cut_body, run + lead));
    }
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

/// A straight 20 mm bead's sweep (`width` 5 mm, 1.5 mm deep, a 1 mm
/// sheet, bends of 0.5 mm) and its end's round cap, unjoined, with the
/// glue naming the faces where they coincide: the boolean's and the
/// seams' tests' case (ryukei 37). `flat` takes the flat profile, 10 mm
/// wide.
#[cfg(test)]
pub(crate) fn glue_fixture(flat: bool) -> (Body, Body, crate::intersect::Glue) {
    use super::super::BeadProfile;
    let t = 0.001;
    let profile = if flat {
        BeadProfile::Flat
    } else {
        BeadProfile::Round
    };
    let width = if flat { 0.010 } else { 0.005 };
    let s = FormSpec {
        key: Name::from_u128(9),
        frame: Frame::new(
            Point3::new(0.0, 0.0, t),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        up: true,
        shape: FormShape::Bead {
            width,
            depth: 0.0015,
            profile,
            ends: [BeadEnd::Open, BeadEnd::Round],
        },
        radius: 0.0005,
        chain: vec![
            super::section::line(1, Point2::new(0.0, 0.0), Point2::new(0.02, 0.0)).unwrap(),
        ],
        open: Vec::new(),
    };
    let (full, half, _) = bead_sections(&s, t, 1.0).unwrap();
    let (path, ends) = path_of(&s).unwrap();
    let z = s.frame.z().get();
    let key = OpKey(0x37a);
    let (p0, t0) = ends[0];
    let (sweep, _) = along(
        key,
        &across(p0, z.cross(t0), z, full).unwrap(),
        &path,
        &AlongOptions::default(),
    )
    .unwrap();
    let (p1, t1) = ends[1];
    let (cap, _) = revolve(
        part(key, 2),
        &across(p1, z.cross(t1), z, half).unwrap(),
        Axis::new(p1, z * -1.0).unwrap(),
        0.0,
        PI,
    )
    .unwrap();
    let glue = crate::intersect::Glue {
        tool: 1,
        target_faces: end_faces(&sweep, p1, t1),
        tool_faces: end_faces(&cap, p1, t1),
    };
    (sweep, cap, glue)
}
