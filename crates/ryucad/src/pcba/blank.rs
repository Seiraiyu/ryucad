//! The bare board of a PCBA document (ryueda 9.B, design 1037): its
//! outline and cutouts as one profile with inner loops, every hole a
//! further loop (a round hole a full circle, a slot a stadium), extruded
//! from the board's top face at z = 0 down by its thickness. Every loop
//! and segment is keyed by the document's own keys (`outline`,
//! `cutout/<i>`, `hole/<key>`), never by order, so a face keeps its name
//! while the document changes elsewhere: a mate to the top face holds,
//! and a hole's wall is renamed only when its hole is.

use crate::doc::blank::BoardBlank;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::rebuild::{Built, Run, finish, op_key};
use core::f64::consts::TAU;
use ryu_mcad as mcad;
use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Rigid, Vector2, Vector3};
use ryukei::math;
use ryukei::name::OpKey;
use ryukei::sweep::{self, Loop, LoopKey, Profile, Segment, SegmentKey};
use serde_json::Value;
use std::collections::BTreeMap;

const NM: f64 = 1e-9;

/// The document a board blank reads, from the part's imported files.
pub fn document(part: &Part, id: &Id, b: &BoardBlank) -> Result<mcad::Pcba> {
    let file = part.imports.get(&b.file.path).ok_or_else(|| {
        Error::new(
            Code::ImportFileMissing,
            format!("{} reads {}, which isn't there", id, b.file.path),
        )
        .with("feature", id)
        .with("file", &b.file.path)
    })?;
    if file.blake3 != b.file.blake3 {
        return Err(Error::new(
            Code::ImportFileChanged,
            format!("{} isn't the file {id} was written against", b.file.path),
        )
        .with("feature", id)
        .with("expected", &b.file.blake3)
        .with("found", &file.blake3));
    }
    read(&file.bytes, &b.file.path)
}

/// A PCBA document from bytes, its faults as ryucad's codes.
pub fn read(bytes: &[u8], path: &str) -> Result<mcad::Pcba> {
    mcad::read(bytes).map_err(|f| match f {
        mcad::Fault::TooNew(n) => Error::new(
            Code::PcbaFormatTooNew,
            format!("{path} is format {n}, newer than this ryucad reads"),
        )
        .with("format", n),
        mcad::Fault::Invalid { pointer, why } => Error::new(
            Code::PcbaUnreadable,
            format!("{path} isn't a PCBA document ryucad reads: {why}"),
        )
        .with("pointer", pointer)
        .with("reason", why),
    })
}

/// A key for the profile, from the part, the feature and the document's
/// own name for the loop or segment.
fn key(part: &Id, id: &Id, name: &str) -> u128 {
    let mut bytes = b"ryucad.board_blank\0".to_vec();
    bytes.extend_from_slice(part.as_str().as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(id.as_str().as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(name.as_bytes());
    OpKey::from_bytes(&bytes).0
}

fn pt(p: mcad::Nm2) -> Point2 {
    Point2::new(p[0] as f64 * NM, p[1] as f64 * NM)
}

/// The centre of the circle through three integer points, exactly then
/// rounded once to metres; `None` when they lie in a line.
fn centre(a: mcad::Nm2, m: mcad::Nm2, b: mcad::Nm2) -> Option<(Point2, bool)> {
    let (ax, ay) = (i128::from(a[0]), i128::from(a[1]));
    let (mx, my) = (i128::from(m[0]) - ax, i128::from(m[1]) - ay);
    let (bx, by) = (i128::from(b[0]) - ax, i128::from(b[1]) - ay);
    let d = 2 * (mx * by - my * bx);
    if d == 0 {
        return None;
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let ux = (by * m2 - my * b2) as f64 / d as f64;
    let uy = (mx * b2 - bx * m2) as f64 / d as f64;
    Some((
        Point2::new((ax as f64 + ux) * NM, (ay as f64 + uy) * NM),
        d > 0,
    ))
}

/// A segment from `a` to `b` along a line, or an arc through `mid`.
fn segment(a: mcad::Nm2, e: &mcad::Edge, key: SegmentKey) -> std::result::Result<Segment, String> {
    match e {
        mcad::Edge::Line { to } => {
            let (p, q) = (pt(a), pt(*to));
            let line = Line2::through(p, q).map_err(|e| format!("{e:?}"))?;
            Ok(Segment {
                key,
                curve: Curve2::Line2(line),
                t0: 0.0,
                t1: math::hypot(q.x - p.x, q.y - p.y),
            })
        }
        mcad::Edge::Arc { mid, to } => {
            let (c, ccw) = centre(a, *mid, *to).ok_or("an arc through three points in a line")?;
            // Counterclockwise from its first end to its last; a clockwise
            // arc is that walked backwards.
            let (from, till) = if ccw {
                (pt(a), pt(*to))
            } else {
                (pt(*to), pt(a))
            };
            let x = Vector2::new(from.x - c.x, from.y - c.y);
            let r = math::hypot(x.x, x.y);
            let frame = Frame2::new(c, x, true).map_err(|e| format!("{e:?}"))?;
            let circle = Circle2::new(frame, r).map_err(|e| format!("{e:?}"))?;
            let (dx, dy) = (till.x - c.x, till.y - c.y);
            let mut s = math::atan2(x.x * dy - x.y * dx, x.x * dx + x.y * dy);
            if s <= 0.0 {
                s += TAU;
            }
            let (t0, t1) = if ccw { (0.0, s) } else { (s, 0.0) };
            Ok(Segment {
                key,
                curve: Curve2::Circle2(circle),
                t0,
                t1,
            })
        }
    }
}

fn contour_loop(
    c: &mcad::Contour,
    k: &dyn Fn(&str) -> u128,
    name: &str,
) -> std::result::Result<Loop, String> {
    let mut at = c.start;
    let mut segments = Vec::new();
    for (i, e) in c.edges.iter().enumerate() {
        segments.push(segment(at, e, SegmentKey(k(&format!("{name}/{i}"))))?);
        at = match e {
            mcad::Edge::Line { to } | mcad::Edge::Arc { to, .. } => *to,
        };
    }
    Ok(Loop {
        key: LoopKey(k(name)),
        segments,
    })
}

/// A hole's loop: a full circle, or a slot's stadium.
fn hole_loop(h: &mcad::Hole, k: &dyn Fn(&str) -> u128) -> std::result::Result<Loop, String> {
    let name = format!("hole/{}", h.key);
    let r = h.drill_nm as f64 * NM / 2.0;
    let c = pt(h.at);
    let err = |e: ryukei::Error| format!("{e:?}");
    let segments = match h.to {
        None => {
            let frame = Frame2::new(c, Vector2::new(1.0, 0.0), true).map_err(err)?;
            vec![Segment {
                key: SegmentKey(k(&format!("{name}/0"))),
                curve: Curve2::Circle2(Circle2::new(frame, r).map_err(err)?),
                t0: 0.0,
                t1: TAU,
            }]
        }
        Some(to) => {
            let d = pt(to);
            let (ux, uy) = (d.x - c.x, d.y - c.y);
            let len = math::hypot(ux, uy);
            if len == 0.0 {
                return Err("a slot of no length".into());
            }
            let (nx, ny) = (-uy / len * r, ux / len * r);
            let p = |q: Point2, s: f64| Point2::new(q.x + s * nx, q.y + s * ny);
            let side = |a: Point2, b: Point2, i: usize| -> std::result::Result<Segment, String> {
                Ok(Segment {
                    key: SegmentKey(k(&format!("{name}/{i}"))),
                    curve: Curve2::Line2(Line2::through(a, b).map_err(err)?),
                    t0: 0.0,
                    t1: math::hypot(b.x - a.x, b.y - a.y),
                })
            };
            let end = |q: Point2, from: Point2, i: usize| -> std::result::Result<Segment, String> {
                let frame =
                    Frame2::new(q, Vector2::new(from.x - q.x, from.y - q.y), true).map_err(err)?;
                Ok(Segment {
                    key: SegmentKey(k(&format!("{name}/{i}"))),
                    curve: Curve2::Circle2(Circle2::new(frame, r).map_err(err)?),
                    t0: 0.0,
                    t1: TAU / 2.0,
                })
            };
            vec![
                side(p(c, -1.0), p(d, -1.0), 0)?,
                end(d, p(d, -1.0), 1)?,
                side(p(d, 1.0), p(c, 1.0), 2)?,
                end(c, p(c, 1.0), 3)?,
            ]
        }
    };
    Ok(Loop {
        key: LoopKey(k(&name)),
        segments,
    })
}

/// The bare board of `b`'s document.
pub fn build(part: &Part, id: &Id, b: &BoardBlank, _run: &Run) -> Result<Built> {
    let doc = document(part, id, b)?;
    built(&part.id, id, &doc)
}

/// The bare board of `doc`, as feature `id` of part `part` builds it.
pub fn built(part: &Id, id: &Id, doc: &mcad::Pcba) -> Result<Built> {
    let k = |name: &str| key(part, id, name);
    let invalid = |why: String| {
        Error::new(
            Code::ProfileInvalid,
            format!("{id}'s board can't be drawn: {why}"),
        )
        .with("feature", id)
    };
    let mut loops = vec![contour_loop(&doc.board.outline, &k, "outline").map_err(invalid)?];
    for (i, c) in doc.board.cutouts.iter().enumerate() {
        loops.push(contour_loop(c, &k, &format!("cutout/{i}")).map_err(invalid)?);
    }
    for h in &doc.board.holes {
        loops.push(hole_loop(h, &k).map_err(invalid)?);
    }
    let frame = Frame::from_rigid(&Rigid::IDENTITY).map_err(|e| invalid(format!("{e:?}")))?;
    let valid = sweep::ValidProfile::new(Profile { frame, loops }).map_err(|e| {
        Error::new(
            Code::ProfileInvalid,
            format!("{id}'s board outline, cutouts and holes don't make a profile: {e:?}"),
        )
        .with("feature", id)
        .with("kernel", format!("{e:?}"))
    })?;
    let thickness = doc.board.thickness_nm as f64 * NM;
    let made = sweep::extrude(
        op_key(part, id),
        &valid,
        Vector3::new(0.0, 0.0, -1.0),
        0.0,
        thickness,
    )
    .map_err(|e| {
        Error::new(
            Code::RebuildFailed,
            format!("{id}'s board doesn't extrude: {e:?}"),
        )
        .with("feature", id)
        .with("kernel", format!("{e:?}"))
    })?;
    finish(id, "board_blank", made, BTreeMap::<String, Value>::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (Id, Id) {
        (
            Id::parse("two-board", "part").unwrap(),
            Id::parse("blank", "feature").unwrap(),
        )
    }

    fn volume(b: &Built) -> f64 {
        ryukei::measure::mass(&b.body, 1.0, &Default::default())
            .unwrap()
            .volume
            .value()
    }

    #[test]
    fn the_blank_is_the_outline_less_its_holes_board_thick() {
        let (p, f) = ids();
        let doc = mcad::testing::two_parts();
        let b = built(&p, &f, &doc).unwrap();
        let want = 0.020 * 0.010 * 0.0016 - std::f64::consts::PI * 0.00015 * 0.00015 * 0.0016;
        assert!(
            (volume(&b) - want).abs() < 1e-12 * want.max(1.0),
            "{} against {want}",
            volume(&b)
        );
    }

    #[test]
    fn a_slot_and_an_arc_outline_build() {
        let (p, f) = ids();
        let mut doc = mcad::testing::two_parts();
        doc.board.holes.push(mcad::Hole {
            key: "hole/slot".into(),
            at: [4_000_000, 4_000_000],
            to: Some([6_000_000, 4_000_000]),
            drill_nm: 800_000,
            plated: false,
            kind: mcad::HoleKind::Hole,
        });
        // A round corner: the outline's last line replaced by an arc.
        doc.board.outline.edges[1] = mcad::Edge::Arc {
            mid: [22_000_000, 5_000_000],
            to: [20_000_000, 10_000_000],
        };
        let b = built(&p, &f, &doc).unwrap();
        assert!(volume(&b) > 0.0);
    }

    #[test]
    fn faces_keep_their_names_when_a_hole_moves() {
        let (p, f) = ids();
        let doc = mcad::testing::two_parts();
        let mut moved = doc.clone();
        moved.board.holes[0].at = [11_000_000, 5_000_000];
        let (a, b) = (built(&p, &f, &doc).unwrap(), built(&p, &f, &moved).unwrap());
        let names = |x: &Built| -> std::collections::BTreeSet<String> {
            x.body
                .faces()
                .map(|fc| format!("{:?}", x.body.face(fc).unwrap().name))
                .collect()
        };
        assert_eq!(names(&a), names(&b));
    }

    #[test]
    fn a_crossing_outline_is_the_features_error() {
        let (p, f) = ids();
        let mut doc = mcad::testing::two_parts();
        doc.board.outline.edges[1] = mcad::Edge::Line {
            to: [0, 10_000_000],
        };
        doc.board.outline.edges[2] = mcad::Edge::Line {
            to: [20_000_000, 10_000_000],
        };
        assert_eq!(built(&p, &f, &doc).unwrap_err().code, Code::ProfileInvalid);
    }
}
