//! Component parts' solids (ryucad 46.D, design 1404): each family's
//! generator, from the dimensions the component pins, through ryukei.
//! Screws and nuts are a revolve of an exact profile about the part's z,
//! as a hole's tool is (`hole::tool`): across is the radius, along runs
//! down −z from the origin. A screw's origin is where it seats: under a
//! socket or button head, on top of a countersunk one. A T-nut is an
//! extrude of its section along y. Sockets and a T-nut's bore are cut by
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

/// The solid of component `id` of part `part`.
pub fn build(part: &Id, id: &Id, c: &Component) -> Result<Built> {
    let r = radii(id, c)?;
    match c.family.as_str() {
        "socket_head_screw" | "button_head_screw" | "countersunk_screw" => {
            screw(part, id, c, r.as_ref().expect("a screw has a thread"))
        }
        f => Err(Error::new(
            Code::Internal,
            format!("component {id}: no generator for {f} yet"),
        )
        .with("feature", id)),
    }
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
            PI * rs * rs * 0.008 + PI * rh * rh * 0.003 - ROOT3 / 2.0 * 0.0025f64.powi(2) * 0.0013;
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
            - ROOT3 / 2.0 * 0.002f64.powi(2) * 0.0015;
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
            (zc - floor) * rho * rho / 2.0 - (r * r - rho * rho).powf(1.5) / 3.0 + r.powi(3) / 3.0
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
            socket += w * inner(s / 2.0 / th.cos());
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
}
