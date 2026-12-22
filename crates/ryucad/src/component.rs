//! Component parts' solids (ryucad 46.D, design 1404): each family's
//! generator, from the dimensions the component pins, through ryukei.
//! Screws and nuts are a revolve of an exact profile about the part's z,
//! as a hole's tool is (`hole::tool`): across is the radius, along runs
//! down −z from the origin. A screw's origin is where it seats: under a
//! socket or button head, on top of a countersunk one. A T-nut is an
//! extrude of its section along y. A hex nut is an extrude of its
//! hexagon up +z from its seat, and a washer a revolve of its ring, each
//! seated on the origin (ryucad 50.B). Sockets and a T-nut's bore are cut by
//! a boolean. Every segment, loop and operation is keyed
//! `ryucad.component\0<part>\0<feature>\0<name>`, so a dimension edited
//! renames nothing. Simplified as suppliers' own models are: no threads
//! modelled (a cosmetic thread marks them), no knurls.

use crate::doc::component::{Component, End};
use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::rebuild::{Built, Origins, ToolBody, boolean_origins, finish};
use core::f64::consts::TAU;
use ryukei::boolean::{BooleanOp, Tool, ToolKey};
use ryukei::geom::{
    Axis, Circle2, Curve2, Frame, Frame2, Line2, Point2, Point3, Rigid, Vector2, Vector3,
};
use ryukei::name::OpKey;
use ryukei::sweep::{self, Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
use serde_json::json;

/// How far a cutting tool reaches past what it cuts.
const PAST: f64 = 1e-3;

/// The key of one of a component's segments, loops, tools or operations.
pub fn key(part: &Id, feature: &Id, name: &str) -> u128 {
    let mut bytes = b"ryucad.component\0".to_vec();
    for s in [part.as_str(), feature.as_str(), name] {
        bytes.extend_from_slice(s.as_bytes());
        bytes.push(0);
    }
    bytes.pop();
    OpKey::from_bytes(&bytes).0
}

/// A profile's corner `(across, along)` and the segment that leaves it: a
/// line to the next corner, or an arc about `arc` (counter-clockwise, the
/// short way, as a hole's ball).
struct Corner {
    at: (f64, f64),
    name: &'static str,
    arc: Option<(f64, f64)>,
}

fn line(at: (f64, f64), name: &'static str) -> Corner {
    Corner {
        at,
        name,
        arc: None,
    }
}

/// `invalid_extent` at a dimension.
fn extent(id: &Id, dim: &str, why: &str) -> Error {
    Error::new(Code::InvalidExtent, format!("component {id}: {why}"))
        .with("feature", id)
        .with("pointer", format!("/dimensions/{dim}"))
}

fn kernel(id: &Id, what: &str) -> impl Fn(ryukei::Error) -> Error {
    let (id, what) = (id.clone(), what.to_owned());
    move |e| {
        Error::new(Code::RebuildFailed, format!("component {id}: {what}: {e}"))
            .with("feature", &id)
            .with("kernel", format!("{e:?}"))
    }
}

/// The radii a component's thread gives, in metres: a stud's (the basic
/// major's half) and a tapped bore's (ryucad's tap drill's half).
pub struct Radii {
    pub stud: f64,
    pub bore: f64,
}

/// `c`'s thread's radii, if it has one; a thread with no built-in major
/// (a pipe thread, a project's standard) is refused.
pub fn radii(id: &Id, c: &Component) -> Result<Option<Radii>> {
    let Some(t) = &c.thread else {
        return Ok(None);
    };
    let unsupported = || {
        Error::new(
            Code::InvalidParam,
            format!(
                "component {id}: {} has no built-in major diameter and tap drill: a component's thread is a built-in screw thread",
                t.text()
            ),
        )
        .with("feature", id)
        .with("pointer", "/thread")
        .with("reason", "component_thread_unsupported")
    };
    let b = crate::doc::hole::resolve_any(&t.as_hole())
        .map_err(|e| e.with("feature", id))?
        .filter(|b| !b.standard.is_pipe())
        .ok_or_else(unsupported)?;
    let major = b.major.ok_or_else(unsupported)?.value as f64 / 1e9;
    let tap = ryu_standards::tap::rule(&b).ok_or_else(unsupported)?.nm as f64 / 1e9;
    Ok(Some(Radii {
        stud: major / 2.0,
        bore: tap / 2.0,
    }))
}

/// Origins as a hole's: each name's segment, or its cap and loop.
fn origins_of(op: OpKey, id: &Id, valid: &ValidProfile, keys: &crate::profile::Keys) -> Origins {
    crate::profile::origins(op, id, valid, keys)
        .into_iter()
        .map(|(n, o)| {
            let mut v = json!({"feature": id});
            for (from, to) in [
                ("entity", "segment"),
                ("entities", "segments"),
                ("cap", "cap"),
                ("loop", "loop"),
            ] {
                if let Some(e) = o.get(from) {
                    v[to] = e.clone();
                }
            }
            (n, v)
        })
        .collect()
}

/// One loop of `corners` in `frame`'s plane, keyed under `part`/`id`.
fn profile(
    part: &Id,
    id: &Id,
    frame: Frame,
    loop_name: &str,
    corners: &[Corner],
) -> Result<(ValidProfile, crate::profile::Keys)> {
    let mut keys = crate::profile::Keys::default();
    let segments: Vec<Segment> = corners
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let next = &corners[(i + 1) % corners.len()];
            let (a, b) = (
                Point2::new(c.at.0, c.at.1),
                Point2::new(next.at.0, next.at.1),
            );
            let k = key(part, id, c.name);
            keys.segments.insert(
                k,
                Id::parse(c.name, "entity").expect("a segment's name is an ID"),
            );
            let (curve, t0, t1) = match c.arc {
                None => {
                    let l = Line2::through(a, b).expect("a component's corners are apart");
                    (Curve2::Line2(l), 0.0, a.distance(b))
                }
                Some((cx, cy)) => {
                    let centre = Point2::new(cx, cy);
                    let x = Vector2::new(a.x - cx, a.y - cy);
                    let f2 = Frame2::new(centre, x, true).expect("an arc has a radius");
                    let circle = Circle2::new(f2, a.distance(centre)).expect("an arc has a radius");
                    let (dx, dy) = (b.x - cx, b.y - cy);
                    let mut t1 = ryukei::math::atan2(x.x * dy - x.y * dx, x.x * dx + x.y * dy);
                    if t1 <= 0.0 {
                        t1 += TAU;
                    }
                    (Curve2::Circle2(circle), 0.0, t1)
                }
            };
            Segment {
                key: SegmentKey(k),
                curve,
                t0,
                t1,
            }
        })
        .collect();
    let lk = key(part, id, loop_name);
    keys.loops.insert(
        lk,
        Id::parse(loop_name, "entity").expect("a loop's name is an ID"),
    );
    let valid = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(lk),
            segments,
        }],
    })
    .map_err(kernel(id, "its profile isn't one"))?;
    Ok((valid, keys))
}

/// The plane through the part's z holding its x: across along x, along
/// down −z (as `hole::Drill::canonical`'s profile).
fn upright() -> Frame {
    Frame::new(
        Point3::ORIGIN,
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("the xz plane")
}

/// `corners` (across the radius, along down −z) turned about the z axis.
fn turned(part: &Id, id: &Id, op: &str, corners: &[Corner]) -> Result<Built> {
    let (valid, keys) = profile(part, id, upright(), op, corners)?;
    let k = OpKey(key(part, id, op));
    let axis = Axis::new(Point3::ORIGIN, Vector3::new(0.0, 0.0, -1.0)).expect("the z axis");
    let made = sweep::revolve(k, &valid, axis, 0.0, TAU)
        .map_err(kernel(id, "its profile doesn't turn into a solid"))?;
    finish(id, "component", made, origins_of(k, id, &valid, &keys))
}

/// `corners` in `frame`'s plane, swept along `dir` from `start` to `end`.
#[allow(clippy::too_many_arguments)]
fn swept(
    part: &Id,
    id: &Id,
    op: &str,
    frame: Frame,
    corners: &[Corner],
    dir: Vector3,
    start: f64,
    end: f64,
) -> Result<Built> {
    let (valid, keys) = profile(part, id, frame, op, corners)?;
    let k = OpKey(key(part, id, op));
    let made = sweep::extrude(k, &valid, dir, start, end)
        .map_err(kernel(id, "its profile doesn't sweep into a solid"))?;
    finish(id, "component", made, origins_of(k, id, &valid, &keys))
}

/// `target` less `tool`, whose faces keep the tool's names.
fn cut(part: &Id, id: &Id, name: &str, target: &Built, tool: &Built) -> Result<Built> {
    let tk = ToolKey(key(part, id, name));
    let tname = Id::parse(name, "entity").expect("a tool's name is an ID");
    let made = ryukei::boolean::boolean(
        OpKey(key(part, id, &format!("cut_{name}"))),
        BooleanOp::Subtract,
        &target.body,
        &[Tool {
            key: tk,
            body: &tool.body,
            place: Rigid::IDENTITY,
        }],
    )
    .map_err(kernel(id, &format!("its {name} doesn't cut")))?;
    let origins = boolean_origins(
        id,
        target,
        &[ToolBody::whole(tk, tool, &tname)],
        &made.0,
        &made.1,
    );
    finish(id, "component", made, origins)
}

/// A hexagonal socket `across` its flats and `depth` deep, down −z from a
/// top at height `top`; its walls `socket_1` to `socket_6`.
fn socket(part: &Id, id: &Id, top: f64, across: f64, depth: f64) -> Result<Built> {
    const SIDES: [&str; 6] = [
        "socket_1", "socket_2", "socket_3", "socket_4", "socket_5", "socket_6",
    ];
    let rho = across / 3f64.sqrt();
    let corners: Vec<Corner> = (0..6)
        .map(|i| {
            let a = core::f64::consts::FRAC_PI_6 + core::f64::consts::FRAC_PI_3 * f64::from(i);
            line(
                (rho * ryukei::math::cos(a), rho * ryukei::math::sin(a)),
                SIDES[i as usize],
            )
        })
        .collect();
    let frame = Frame::new(
        Point3::new(0.0, 0.0, top),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("a horizontal plane");
    swept(
        part,
        id,
        "socket",
        frame,
        &corners,
        Vector3::new(0.0, 0.0, -1.0),
        -PAST,
        depth,
    )
}

/// The dimension `name` in metres (or radians), which reading the file
/// checked is there.
fn dim(c: &Component, name: &str) -> f64 {
    c.si(name)
        .expect("the family's dimensions are checked when read")
}

/// A screw: its shank down from the origin, its head (socket or button)
/// above it, or a countersunk head down from its top at the origin.
fn screw(part: &Id, id: &Id, c: &Component, r: &Radii) -> Result<Built> {
    let (rs, l) = (r.stud, dim(c, "length"));
    let rh = dim(c, "head_diameter") / 2.0;
    let (s, t) = (dim(c, "socket_across_flats"), dim(c, "socket_depth"));
    if rh <= rs {
        return Err(extent(
            id,
            "head_diameter",
            "its head is no wider than its shank",
        ));
    }
    let rho = s / 3f64.sqrt();
    let (corners, top) = match c.family.as_str() {
        "countersunk_screw" => {
            let hc = (rh - rs) / ryukei::math::tan(dim(c, "head_angle") / 2.0);
            if hc >= l {
                return Err(extent(id, "length", "its head is as long as the screw"));
            }
            let at_floor = rh - t * ryukei::math::tan(dim(c, "head_angle") / 2.0);
            if rho >= at_floor || t >= l {
                return Err(extent(
                    id,
                    "socket_depth",
                    "its socket breaks out of its head",
                ));
            }
            (
                vec![
                    line((0.0, 0.0), "head_top"),
                    line((rh, 0.0), "head_cone"),
                    line((rs, hc), "shank"),
                    line((rs, l), "tip"),
                    line((0.0, l), "axis"),
                ],
                0.0,
            )
        }
        "button_head_screw" => {
            let k = dim(c, "head_height");
            let r = (rh * rh + k * k) / (2.0 * k);
            // The dome over the socket's corners stays above its floor.
            let over_corner = (k - r) + (r * r - rho * rho).max(0.0).sqrt();
            if rho >= rh || t >= k || over_corner <= k - t {
                return Err(extent(
                    id,
                    "socket_depth",
                    "its socket breaks out of its head",
                ));
            }
            (
                vec![
                    Corner {
                        at: (0.0, -k),
                        name: "head_dome",
                        arc: Some((0.0, -k + r)),
                    },
                    line((rh, 0.0), "bearing"),
                    line((rs, 0.0), "shank"),
                    line((rs, l), "tip"),
                    line((0.0, l), "axis"),
                ],
                k,
            )
        }
        _ => {
            let k = dim(c, "head_height");
            if rho >= rh || t >= k {
                return Err(extent(
                    id,
                    "socket_depth",
                    "its socket breaks out of its head",
                ));
            }
            (
                vec![
                    line((0.0, -k), "head_top"),
                    line((rh, -k), "head_side"),
                    line((rh, 0.0), "bearing"),
                    line((rs, 0.0), "shank"),
                    line((rs, l), "tip"),
                    line((0.0, l), "axis"),
                ],
                k,
            )
        }
    };
    let body = turned(part, id, "outline", &corners)?;
    let tool = socket(part, id, top, s, t)?;
    cut(part, id, "socket", &body, &tool)
}

/// A slot T-nut: its section (a shoulder `shoulder_width` wide on a base
/// `width` wide), with its top's centre at the origin, swept `length`
/// along y about it, less a tapped bore down its z.
fn t_nut(part: &Id, id: &Id, c: &Component, r: &Radii) -> Result<Built> {
    let (w, l, h) = (dim(c, "width"), dim(c, "length"), dim(c, "height"));
    let (ws, hs) = (dim(c, "shoulder_width"), dim(c, "shoulder_height"));
    if ws >= w {
        return Err(extent(
            id,
            "shoulder_width",
            "its shoulder is as wide as its base",
        ));
    }
    if hs >= h {
        return Err(extent(
            id,
            "shoulder_height",
            "its shoulder is as tall as the nut",
        ));
    }
    if 2.0 * r.bore >= ws {
        return Err(extent(
            id,
            "shoulder_width",
            "its bore is as wide as its shoulder",
        ));
    }
    let (a, b) = (ws / 2.0, w / 2.0);
    let section = [
        line((-a, 0.0), "top"),
        line((a, 0.0), "right_shoulder"),
        line((a, hs), "right_ledge"),
        line((b, hs), "right_side"),
        line((b, h), "bottom"),
        line((-b, h), "left_side"),
        line((-b, hs), "left_ledge"),
        line((-a, hs), "left_shoulder"),
    ];
    let body = swept(
        part,
        id,
        "section",
        upright(),
        &section,
        Vector3::new(0.0, 1.0, 0.0),
        -l / 2.0,
        l / 2.0,
    )?;
    let tool = turned(
        part,
        id,
        "bore_tool",
        &[
            line((0.0, -PAST), "bore_top"),
            line((r.bore, -PAST), "bore"),
            line((r.bore, h + PAST), "bore_bottom"),
            line((0.0, h + PAST), "bore_axis"),
        ],
    )?;
    cut(part, id, "bore", &body, &tool)
}

/// A press-in nut: its body above the origin, where it seats, its shank
/// below, a tapped bore through both.
fn press_in_nut(part: &Id, id: &Id, c: &Component, r: &Radii) -> Result<Built> {
    let (rb, hb) = (dim(c, "body_diameter") / 2.0, dim(c, "body_height"));
    let (rk, hk) = (dim(c, "shank_diameter") / 2.0, dim(c, "shank_height"));
    if rk >= rb {
        return Err(extent(
            id,
            "shank_diameter",
            "its shank is as wide as its body",
        ));
    }
    if r.bore >= rk {
        return Err(extent(
            id,
            "shank_diameter",
            "its bore is as wide as its shank",
        ));
    }
    turned(
        part,
        id,
        "outline",
        &[
            line((r.bore, -hb), "top"),
            line((rb, -hb), "body_side"),
            line((rb, 0.0), "seat"),
            line((rk, 0.0), "shank_side"),
            line((rk, hk), "shank_end"),
            line((r.bore, hk), "bore"),
        ],
    )
}

/// A hex nut: a hexagon `across_flats` across its flats, its seat on the
/// origin and its body `height` up +z, less a tapped bore (the tap
/// drill's) through it. Its flats face ±x.
fn hex_nut(part: &Id, id: &Id, c: &Component, r: &Radii) -> Result<Built> {
    const SIDES: [&str; 6] = ["flat_1", "flat_2", "flat_3", "flat_4", "flat_5", "flat_6"];
    let (s, h) = (dim(c, "across_flats"), dim(c, "height"));
    if 2.0 * r.bore >= s {
        return Err(extent(
            id,
            "across_flats",
            "its bore is as wide as its flats",
        ));
    }
    let rho = s / ryukei::math::sqrt(3.0);
    let corners: Vec<Corner> = (0..6)
        .map(|i| {
            let a = core::f64::consts::FRAC_PI_6 + core::f64::consts::FRAC_PI_3 * f64::from(i);
            line(
                (rho * ryukei::math::cos(a), rho * ryukei::math::sin(a)),
                SIDES[i as usize],
            )
        })
        .collect();
    let frame = Frame::new(
        Point3::ORIGIN,
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("a horizontal plane");
    let body = swept(
        part,
        id,
        "hexagon",
        frame,
        &corners,
        Vector3::new(0.0, 0.0, 1.0),
        0.0,
        h,
    )?;
    let tool = turned(
        part,
        id,
        "bore_tool",
        &[
            line((0.0, -h - PAST), "bore_top"),
            line((r.bore, -h - PAST), "bore"),
            line((r.bore, PAST), "bore_bottom"),
            line((0.0, PAST), "bore_axis"),
        ],
    )?;
    cut(part, id, "bore", &body, &tool)
}

/// A flat washer: a ring `inner_diameter` to `outer_diameter`, its seat on
/// the origin and its body `thickness` up +z.
fn washer(part: &Id, id: &Id, c: &Component) -> Result<Built> {
    let (ri, ro) = (
        dim(c, "inner_diameter") / 2.0,
        dim(c, "outer_diameter") / 2.0,
    );
    let t = dim(c, "thickness");
    if ro <= ri {
        return Err(extent(
            id,
            "outer_diameter",
            "its outside is no wider than its hole",
        ));
    }
    turned(
        part,
        id,
        "outline",
        &[
            line((ri, -t), "top"),
            line((ro, -t), "outside"),
            line((ro, 0.0), "seat"),
            line((ri, 0.0), "inside"),
        ],
    )
}

/// A rubber mount: a cylinder `diameter` × `height` from its bottom face
/// at the origin up, each end (`[bottom, top]`) a stud `stud_length` long,
/// a tapped bore `bore_depth` deep, or flat.
fn rubber_mount(part: &Id, id: &Id, c: &Component, r: Option<&Radii>) -> Result<Built> {
    let (rr, h) = (dim(c, "diameter") / 2.0, dim(c, "height"));
    let [bottom, top] = c.ends.expect("a rubber mount has its ends");
    let (rs, rb) = r.map_or((0.0, 0.0), |r| (r.stud, r.bore));
    if (bottom == End::Stud || top == End::Stud) && rs >= rr {
        return Err(extent(id, "diameter", "its stud is as wide as the mount"));
    }
    let ls = c.si("stud_length").unwrap_or(0.0);
    let db = c.si("bore_depth").unwrap_or(0.0);
    let bores = [bottom, top].iter().filter(|e| **e == End::Bore).count() as f64;
    if bores * db >= h {
        return Err(extent(id, "bore_depth", "its bores meet, or reach through"));
    }
    let mut k = Vec::new();
    // The top end, from the axis out, down the side.
    match top {
        End::Stud => {
            k.push(line((0.0, -h - ls), "top_stud_end"));
            k.push(line((rs, -h - ls), "top_stud"));
            k.push(line((rs, -h), "top_face"));
        }
        End::Bore => {
            k.push(line((0.0, -h + db), "top_bore_floor"));
            k.push(line((rb, -h + db), "top_bore"));
            k.push(line((rb, -h), "top_face"));
        }
        End::None => k.push(line((0.0, -h), "top_face")),
    }
    k.push(line((rr, -h), "side"));
    // The bottom end, in from the side, up the axis.
    k.push(line((rr, 0.0), "bottom_face"));
    match bottom {
        End::Stud => {
            k.push(line((rs, 0.0), "bottom_stud"));
            k.push(line((rs, ls), "bottom_stud_end"));
            k.push(line((0.0, ls), "axis"));
        }
        End::Bore => {
            k.push(line((rb, 0.0), "bottom_bore"));
            k.push(line((rb, -db), "bottom_bore_floor"));
            k.push(line((0.0, -db), "axis"));
        }
        End::None => k.push(line((0.0, 0.0), "axis")),
    }
    turned(part, id, "outline", &k)
}

/// The solid of component `id` of part `part`.
pub fn build(part: &Id, id: &Id, c: &Component) -> Result<Built> {
    let r = radii(id, c)?;
    match c.family.as_str() {
        "socket_head_screw" | "button_head_screw" | "countersunk_screw" => {
            screw(part, id, c, r.as_ref().expect("a screw has a thread"))
        }
        "slot_t_nut" => t_nut(part, id, c, r.as_ref().expect("a nut has a thread")),
        "press_in_nut" => press_in_nut(part, id, c, r.as_ref().expect("a nut has a thread")),
        "rubber_mount" => rubber_mount(part, id, c, r.as_ref()),
        "hex_nut" => hex_nut(part, id, c, r.as_ref().expect("a nut has a thread")),
        "washer" => washer(part, id, c),
        _ => unreachable!("every family has a generator"),
    }
}

/// Each threaded run of a component: its segment, whether it is a bore,
/// and whether it runs up +z from its mouth (a top stud, a bottom bore).
fn runs(c: &Component) -> Vec<(&'static str, bool, bool)> {
    match c.family.as_str() {
        "socket_head_screw" | "button_head_screw" | "countersunk_screw" => {
            vec![("shank", false, false)]
        }
        "slot_t_nut" | "press_in_nut" => vec![("bore", true, false)],
        "hex_nut" => vec![("bore", true, true)],
        "washer" => Vec::new(),
        _ => {
            let [bottom, top] = c.ends.expect("a rubber mount has its ends");
            let mut out = Vec::new();
            match bottom {
                End::Stud => out.push(("bottom_stud", false, false)),
                End::Bore => out.push(("bottom_bore", true, true)),
                End::None => {}
            }
            match top {
                End::Stud => out.push(("top_stud", false, true)),
                End::Bore => out.push(("top_bore", true, false)),
                End::None => {}
            }
            out
        }
    }
}

/// Component `fid`'s threads on `built`, its own solid: each threaded
/// run's faces, from its mouth along z to its end, with the numbers a
/// cosmetic thread of its side and size has.
pub fn threads(
    part: &crate::doc::project::Part,
    fid: &Id,
    c: &Component,
    built: &Built,
) -> Result<Vec<crate::thread::Thread>> {
    let Some(t) = &c.thread else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (segment, internal, up) in runs(c) {
        let mut names = Vec::new();
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for f in built.body.faces() {
            let face = built.body.face(f).expect("a face of the body");
            let name = face.name.to_string();
            if built
                .origins
                .get(&name)
                .is_none_or(|o| o["segment"] != segment)
            {
                continue;
            }
            for l in built.body.face_loops(f) {
                for fin in built.body.loop_fins(l) {
                    if let Some(v) = built.body.fin_start(fin).and_then(|v| built.body.vertex(v)) {
                        lo = lo.min(v.point.z);
                        hi = hi.max(v.point.z);
                    }
                }
            }
            names.push(format!("{}/{fid}/{name}", part.id));
        }
        if names.is_empty() || hi <= lo {
            continue;
        }
        let mut tt = t.as_hole();
        tt.class = crate::thread::default_class(&tt.standard, !internal);
        let n = crate::thread::numbers(part, fid, &tt, !internal)?;
        let (mouth, end, axis) = if up {
            (lo, hi, Vector3::new(0.0, 0.0, 1.0))
        } else {
            (hi, lo, Vector3::new(0.0, 0.0, -1.0))
        };
        out.push(crate::thread::Thread {
            hole: String::new(),
            feature: Some(format!("{}/{fid}", part.id)),
            spec: n.designation.clone(),
            designation: n.designation,
            standard: tt.standard.clone(),
            major: n.major,
            minor: n.minor,
            pitch: n.pitch,
            lead: n.lead,
            left: false,
            starts: 1,
            class: tt.class.clone(),
            internal,
            faces: names,
            axis,
            mouth: Point3::new(0.0, 0.0, mouth),
            end: Point3::new(0.0, 0.0, end),
        });
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::files::Feature;
    use crate::expr::Env;
    use crate::units::Unit;
    use serde_json::json;

    pub(crate) fn component(v: serde_json::Value) -> Component {
        let mut v = v;
        v["format"] = json!(34);
        v["kind"] = json!("ryucad.feature");
        v["type"] = json!("component");
        match Feature::from_json(&v, Unit::Mm, &Env::empty()).unwrap() {
            Feature::Component(c) => *c,
            _ => unreachable!(),
        }
    }

    fn ids() -> (Id, Id) {
        (
            Id::parse("s", "part").unwrap(),
            Id::parse("component", "feature").unwrap(),
        )
    }

    /// Its volume, within the bound the kernel certifies.
    pub(crate) fn volume(b: &Built) -> ryukei::measure::Value {
        ryukei::measure::mass(&b.body, 1.0, &Default::default())
            .unwrap()
            .volume
    }

    /// The exact volume `want` lies within the measured one's bound (a
    /// curved face's is a mesh's), and a billionth of it.
    pub(crate) fn close(got: ryukei::measure::Value, want: f64) {
        assert!(
            got.holds(want, 1e-9 * want),
            "{} (within {}) against {want}",
            got.value(),
            got.bound()
        );
    }

    const PI: f64 = core::f64::consts::PI;
    const ROOT3: f64 = 1.732_050_807_568_877_2;

    /// M3: major 3 mm.
    fn screw(family: &str, head: (&str, &str)) -> Component {
        component(json!({"family": family,
            "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", head.0: head.1,
                           "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}}))
    }

    #[test]
    fn a_socket_head_screw_is_its_shank_and_head_less_its_socket() {
        let (p, f) = ids();
        let b = build(&p, &f, &screw("socket_head_screw", ("head_height", "3 mm"))).unwrap();
        let (rs, rh) = (0.0015, 0.00275);
        let want =
            PI * rs * rs * 0.008 + PI * rh * rh * 0.003 - ROOT3 / 2.0 * 0.0025 * 0.0025 * 0.0013;
        close(volume(&b), want);
        // The shank's faces are named by their segment.
        let shank = b
            .origins
            .iter()
            .filter(|(_, o)| o["segment"] == "shank")
            .count();
        assert!(shank >= 1);
        assert!(b.origins.iter().any(|(_, o)| o["segment"] == "socket_1"));
    }

    #[test]
    fn a_countersunk_screws_head_is_a_cone_from_its_top() {
        let (p, f) = ids();
        let c = component(json!({"family": "countersunk_screw",
            "dimensions": {"length": "10 mm", "head_diameter": "6 mm", "head_angle": "90 deg",
                           "socket_across_flats": "2 mm", "socket_depth": "1.5 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}}));
        let b = build(&p, &f, &c).unwrap();
        let (rs, rh) = (0.0015, 0.003);
        let hc = rh - rs; // a 90 deg head: as deep as it is wide over the shank
        let want = PI * hc * (rh * rh + rh * rs + rs * rs) / 3.0 + PI * rs * rs * (0.010 - hc)
            - ROOT3 / 2.0 * 0.002 * 0.002 * 0.0015;
        close(volume(&b), want);
    }

    #[test]
    fn a_button_heads_dome_is_a_spherical_cap() {
        let (p, f) = ids();
        let b = build(
            &p,
            &f,
            &screw("button_head_screw", ("head_height", "1.65 mm")),
        )
        .unwrap();
        let (rs, rh, k, t, s) = (0.0015, 0.00275, 0.00165, 0.0013, 0.0025);
        let r = (rh * rh + k * k) / (2.0 * k);
        let zc = k - r; // the sphere's centre, above the bearing face
        let cap = PI * k * k * (3.0 * r - k) / 3.0;
        // The socket takes what of the dome is over its floor, k - t:
        // in polar coordinates over the hexagon, twelve wedges of 30 deg.
        let floor = k - t;
        let inner = |rho: f64| {
            (zc - floor) * rho * rho / 2.0 - ryukei::math::pow(r * r - rho * rho, 1.5) / 3.0
                + r * r * r / 3.0
        };
        let n = 2000;
        let mut socket = 0.0;
        for i in 0..=n {
            let th = (PI / 6.0) * i as f64 / n as f64;
            let w = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            socket += w * inner(s / 2.0 / ryukei::math::cos(th));
        }
        socket *= 12.0 * (PI / 6.0) / (3.0 * n as f64);
        let want = PI * rs * rs * 0.008 + cap - socket;
        close(volume(&b), want);
    }

    #[test]
    fn a_head_no_wider_than_its_shank_is_refused() {
        let (p, f) = ids();
        let c = component(json!({"family": "socket_head_screw",
            "dimensions": {"length": "8 mm", "head_diameter": "2.9 mm", "head_height": "3 mm",
                           "socket_across_flats": "1 mm", "socket_depth": "1 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}}));
        let e = build(&p, &f, &c).unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidExtent);
        assert_eq!(e.details["pointer"], "/dimensions/head_diameter");
    }

    #[test]
    fn a_t_nut_is_its_section_along_its_length_less_its_bore() {
        let (p, f) = ids();
        let c = component(json!({"family": "slot_t_nut",
            "dimensions": {"width": "10 mm", "length": "12 mm", "height": "6 mm",
                           "shoulder_width": "6 mm", "shoulder_height": "2 mm"},
            "thread": {"standard": "iso_metric", "size": "M4"}}));
        let b = build(&p, &f, &c).unwrap();
        let rb = 0.0033 / 2.0; // M4's 3.3 mm tap drill
        let want = 0.012 * (0.006 * 0.002 + 0.010 * 0.004) - PI * rb * rb * 0.006;
        close(volume(&b), want);
        assert!(b.origins.iter().any(|(_, o)| o["segment"] == "bore"));
    }

    #[test]
    fn a_press_in_nut_is_a_stepped_ring() {
        let (p, f) = ids();
        let c = component(json!({"family": "press_in_nut",
            "dimensions": {"body_diameter": "6.4 mm", "body_height": "1.5 mm",
                           "shank_diameter": "4.2 mm", "shank_height": "1 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}}));
        let b = build(&p, &f, &c).unwrap();
        let rb = 0.0025 / 2.0; // M3's 2.5 mm tap drill
        let want =
            PI * (0.0032 * 0.0032 - rb * rb) * 0.0015 + PI * (0.0021 * 0.0021 - rb * rb) * 0.001;
        close(volume(&b), want);
    }

    #[test]
    fn a_hex_nut_is_its_hexagon_less_its_tapped_bore() {
        let (p, f) = ids();
        let c = component(json!({"family": "hex_nut",
            "dimensions": {"across_flats": "5.5 mm", "height": "2.4 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}}));
        let b = build(&p, &f, &c).unwrap();
        // A hexagon's area is (√3 / 2) × s², s its across flats.
        let s = 0.0055;
        let rb = 0.0025 / 2.0; // M3's 2.5 mm tap drill
        let want = (ryukei::math::sqrt(3.0) / 2.0 * s * s - PI * rb * rb) * 0.0024;
        close(volume(&b), want);
        // Its seat is on the origin and its body above it.
        let bx = crate::interference::world_box(&b.body, &Rigid::IDENTITY).unwrap();
        assert!(
            bx.min().z.abs() < 1e-8 && (bx.max().z - 0.0024).abs() < 1e-8,
            "{bx:?}"
        );
        // Its tapped bore is one internal run, up +z from the seat, and
        // its faces are the bore's.
        assert_eq!(runs(&c), vec![("bore", true, true)]);
        assert!(b.origins.iter().any(|(_, o)| o["segment"] == "bore"));
        // A bore as wide as its flats is refused at its dimension.
        let thin = component(json!({"family": "hex_nut",
            "dimensions": {"across_flats": "2 mm", "height": "2.4 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}}));
        let e = build(&p, &f, &thin).unwrap_err();
        assert_eq!(e.details["pointer"], "/dimensions/across_flats");
    }

    #[test]
    fn a_washer_is_a_ring_on_its_origin_with_no_thread() {
        let (p, f) = ids();
        let c = component(json!({"family": "washer",
            "dimensions": {"inner_diameter": "3.2 mm", "outer_diameter": "7 mm",
                           "thickness": "0.5 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}}));
        let b = build(&p, &f, &c).unwrap();
        close(
            volume(&b),
            PI * (0.0035 * 0.0035 - 0.0016 * 0.0016) * 0.0005,
        );
        let bx = crate::interference::world_box(&b.body, &Rigid::IDENTITY).unwrap();
        assert!(
            bx.min().z.abs() < 1e-8 && (bx.max().z - 0.0005).abs() < 1e-8,
            "{bx:?}"
        );
        // It fits M3 but has no threaded run.
        assert!(runs(&c).is_empty());
        let e = build(
            &p,
            &f,
            &component(json!({"family": "washer",
            "dimensions": {"inner_diameter": "7 mm", "outer_diameter": "7 mm",
                           "thickness": "0.5 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}})),
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/dimensions/outer_diameter");
    }

    #[test]
    fn a_rubber_mounts_ends_are_studs_bores_or_flat() {
        let (p, f) = ids();
        let mount = |ends: [&str; 2]| {
            component(json!({"family": "rubber_mount", "ends": ends,
                "dimensions": {"diameter": "20 mm", "height": "15 mm", "stud_length": "18 mm",
                               "bore_depth": "6 mm"},
                "thread": {"standard": "iso_metric", "size": "M6"}}))
        };
        let (r, h) = (0.010, 0.015);
        let (rs, rb) = (0.003, 0.0025); // M6: 6 mm major, 5 mm tap drill
        let body = PI * r * r * h;
        let stud = PI * rs * rs * 0.018;
        let bore = PI * rb * rb * 0.006;
        close(
            volume(&build(&p, &f, &mount(["stud", "stud"])).unwrap()),
            body + 2.0 * stud,
        );
        close(
            volume(&build(&p, &f, &mount(["stud", "bore"])).unwrap()),
            body + stud - bore,
        );
        close(
            volume(&build(&p, &f, &mount(["bore", "bore"])).unwrap()),
            body - 2.0 * bore,
        );
        let flat = component(json!({"family": "rubber_mount", "ends": ["none", "none"],
            "dimensions": {"diameter": "20 mm", "height": "15 mm"}}));
        close(volume(&build(&p, &f, &flat).unwrap()), body);
        // Two bores that meet are refused.
        let deep = component(json!({"family": "rubber_mount", "ends": ["bore", "bore"],
            "dimensions": {"diameter": "20 mm", "height": "10 mm", "bore_depth": "6 mm"},
            "thread": {"standard": "iso_metric", "size": "M6"}}));
        let e = build(&p, &f, &deep).unwrap_err();
        assert_eq!(e.details["pointer"], "/dimensions/bore_depth");
    }
}
