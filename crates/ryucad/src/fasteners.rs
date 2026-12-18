//! Fastener joints (ryucad 50.A, design 1500): the holes and threads of
//! an assembly's occurrences, in its frame, grouped into joints (aligned
//! members in contact along one line), each oriented from its head with
//! its members' roles, its seat, grip, thread and free reach, and the
//! screw lengths that fit by the common-practice rule. Screws (component
//! occurrences of a screw family, and studs) are each joint's fasteners.
//! Everything is read from the model and the parts' hole listings: no
//! record of a stack is kept, so a hand-placed screw is checked as one
//! `fasteners.place` placed (50.B). `fasteners::check` turns joints into
//! warnings.

pub mod check;

use crate::assembly::Occurrence;
use crate::doc::assembly::Rev;
use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::Result;
use crate::holes::{Holes, Row};
use crate::session::Session;
use ryukei::geom::{Point3, Vector3};
use ryukei::tol::LINEAR_RESOLUTION;
use std::collections::BTreeMap;
use std::sync::Arc;

/// A thread as a joint reads it, metres; `start` and `end` from its
/// member's mouth.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadOf {
    pub designation: String,
    pub major: f64,
    pub pitch: f64,
    pub start: f64,
    pub end: f64,
}

/// What a member's mouth is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Plain,
    /// Diameter and depth.
    Counterbore(f64, f64),
    /// Diameter and included angle.
    Countersink(f64, f64),
    /// A counterdrill's or spotface's floor, its depth.
    Floor(f64),
}

impl Form {
    /// Where a head seats, from the mouth.
    pub fn seat(&self) -> f64 {
        match *self {
            Form::Counterbore(_, d) | Form::Floor(d) => d,
            Form::Plain | Form::Countersink(..) => 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A hole row.
    Hole,
    /// An internal thread: a component's bore, or a cosmetic thread.
    Thread,
}

/// One hole, or one internal thread, of an occurrence, in the
/// assembly's frame.
#[derive(Clone, Debug)]
pub struct Member {
    pub occurrence: Vec<Id>,
    pub part: Id,
    /// A hole row's reference, or a thread's (`<part>/<feature>`).
    pub reference: String,
    pub kind: Kind,
    pub mouth: Point3,
    /// Unit, into the material.
    pub axis: Vector3,
    /// How far its bore runs from the mouth, metres.
    pub depth: f64,
    /// Its drill's diameter (a thread's least minor diameter).
    pub drill: f64,
    pub thread: Option<ThreadOf>,
    pub form: Form,
    /// The hole's fastener intent `(standard, size)`.
    pub fastener: Option<(String, String)>,
}

/// `p`'s fastener intent for hole feature `fid`.
fn intent(p: &Part, fid: &Id) -> Option<(String, String)> {
    match p.features.get(fid) {
        Some(Ok(Feature::Hole(h))) => h
            .fastener
            .as_ref()
            .map(|f| (f.standard.clone(), f.size.clone())),
        _ => None,
    }
}

/// Row `r` of occurrence `o`'s part `p` as a member; none for a hole
/// whose depth isn't known.
fn hole_member(o: &Occurrence, p: &Part, r: &Row) -> Option<Member> {
    if !r.depth.0.is_finite() {
        return None;
    }
    let s = &r.sizes;
    let form = if let Some((d, depth)) = &s.counterbore {
        Form::Counterbore(d.si, depth.si)
    } else if let Some((d, a)) = &s.countersink {
        Form::Countersink(d.si, a.si)
    } else if let Some((_, depth, _)) = &s.counterdrill {
        Form::Floor(depth.si)
    } else if let Some((_, depth)) = &s.spotface {
        Form::Floor(depth.si)
    } else {
        Form::Plain
    };
    let thread = s.thread.as_ref().map(|t| ThreadOf {
        designation: t.designation.clone(),
        major: t.major.as_ref().map_or(s.drill.si, |m| m.si),
        pitch: t.pitch.si,
        start: s.thread_start(),
        end: r.depth.2.filter(|x| x.is_finite()).unwrap_or(r.depth.0),
    });
    Some(Member {
        occurrence: o.path.clone(),
        part: o.part.clone(),
        reference: r.reference.clone(),
        kind: Kind::Hole,
        mouth: o.pose.apply_point(r.position),
        axis: o.pose.apply_vector(r.axis),
        depth: r.depth.0,
        drill: s.drill.si,
        thread,
        form,
        fastener: intent(p, &r.feature),
    })
}

/// A screw or stud of a component occurrence, in the assembly's frame.
#[derive(Clone, Debug)]
pub struct Screw {
    pub occurrence: Vec<Id>,
    pub part: Id,
    pub family: String,
    pub mpn: Option<String>,
    /// Where it seats: a screw's origin, a stud's thread mouth.
    pub seat: Point3,
    /// Unit, from the seat along the shank.
    pub axis: Vector3,
    /// From the seat to the tip.
    pub length: f64,
    pub thread: Option<ThreadOf>,
    pub head_diameter: Option<f64>,
    pub head_angle: Option<f64>,
}

/// From `mouth` to `end` as a unit direction and a length, none when they
/// meet.
fn span(mouth: Point3, end: Point3) -> Option<(Vector3, f64)> {
    let v = end - mouth;
    let l = v.length();
    (l > LINEAR_RESOLUTION).then(|| (v * (1.0 / l), l))
}

/// Occurrence `o`'s internal threads as members, and its screws: a
/// screw family's from its origin and length, any other external
/// component thread (a stud) from its own mouth and end.
fn threads_of(o: &Occurrence, p: &Part, holes: &Holes) -> (Vec<Member>, Vec<Screw>) {
    let (mut members, mut screws) = (Vec::new(), Vec::new());
    let component = crate::components::component_of(p);
    for t in &holes.threads {
        let Some((axis, depth)) = span(t.mouth, t.end) else {
            continue;
        };
        let of = ThreadOf {
            designation: t.designation.clone(),
            major: t.major,
            pitch: t.pitch,
            start: 0.0,
            end: depth,
        };
        if t.internal {
            members.push(Member {
                occurrence: o.path.clone(),
                part: o.part.clone(),
                reference: t.feature.clone().unwrap_or_else(|| t.hole.clone()),
                kind: Kind::Thread,
                mouth: o.pose.apply_point(t.mouth),
                axis: o.pose.apply_vector(axis),
                depth,
                drill: t.minor.map_or(t.major - t.pitch, |m| m[0]),
                thread: Some(of),
                form: Form::Plain,
                fastener: None,
            });
            continue;
        }
        let Some((_, c)) = component else {
            continue;
        };
        let fam = c.family();
        let mpn = c.supplier.as_ref().map(|s| s.mpn.clone());
        let screw = if fam.fastener.is_some() {
            let Some(length) = c.si("length") else {
                continue;
            };
            Screw {
                occurrence: o.path.clone(),
                part: o.part.clone(),
                family: fam.name.to_owned(),
                mpn,
                seat: o.pose.apply_point(Point3::new(0.0, 0.0, 0.0)),
                axis: o.pose.apply_vector(Vector3::new(0.0, 0.0, -1.0)),
                length,
                thread: Some(of),
                head_diameter: c.si("head_diameter"),
                head_angle: c.si("head_angle"),
            }
        } else {
            Screw {
                occurrence: o.path.clone(),
                part: o.part.clone(),
                family: fam.name.to_owned(),
                mpn,
                seat: o.pose.apply_point(t.mouth),
                axis: o.pose.apply_vector(axis),
                length: depth,
                thread: Some(of),
                head_diameter: None,
                head_angle: None,
            }
        };
        screws.push(screw);
    }
    (members, screws)
}

/// A part's files and holes at a revision, read once per part placed.
struct Placed {
    part: Part,
    holes: Arc<Holes>,
}

fn part_at(session: &mut Session, part: &Id, rev: &Rev) -> Result<Part> {
    if *rev == Rev::Working {
        return Ok(session.project().part(part)?.clone());
    }
    Ok(session.node(part, rev)?.0)
}

/// Every member and screw of `asm`'s occurrences at `rev` (of the
/// assembly's model), in occurrence order, then row order.
pub(crate) fn gather(
    session: &mut Session,
    asm: &Id,
    rev: &Rev,
) -> Result<(Vec<Member>, Vec<Screw>)> {
    let model = session.model(asm, rev)?;
    let mut parts: BTreeMap<(Id, String), Placed> = BTreeMap::new();
    for o in &model.occurrences {
        let k = (o.part.clone(), format!("{:?}", o.rev));
        if !parts.contains_key(&k) {
            let part = part_at(session, &o.part, &o.rev)?;
            let holes = crate::holes::at(session, &o.part, &o.rev)?;
            parts.insert(k, Placed { part, holes });
        }
    }
    let (mut members, mut screws) = (Vec::new(), Vec::new());
    for o in &model.occurrences {
        let at = &parts[&(o.part.clone(), format!("{:?}", o.rev))];
        members.extend(
            at.holes
                .rows
                .iter()
                .filter_map(|r| hole_member(o, &at.part, r)),
        );
        let (m, s) = threads_of(o, &at.part, &at.holes);
        members.extend(m);
        screws.extend(s);
    }
    Ok((members, screws))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testing::{call, fresh};
    use serde_json::json;

    /// A part `id`: a box `b` of `x × y × z` mm, a datum point `c` at
    /// (`at`, z) on its top, and a hole `h` there of `spec`.
    pub(crate) fn plate(s: &mut Session, id: &str, xyz: [f64; 3], at: [f64; 2], spec: &str) {
        call(s, "part.create", json!({"part": id})).unwrap();
        call(
            s,
            "feature.add",
            json!({"part": id, "type": "box", "id": "b",
                   "params": {"x": xyz[0], "y": xyz[1], "z": xyz[2]}}),
        )
        .unwrap();
        call(
            s,
            "feature.add",
            json!({"part": id, "type": "point", "id": "c", "by": "coordinates",
                   "coordinates": [at[0], at[1], xyz[2]]}),
        )
        .unwrap();
        call(
            s,
            "feature.add",
            json!({"part": id, "type": "hole", "id": "h", "spec": spec,
                   "targets": ["b"], "places": {"a": {"at": format!("{id}/c")}}}),
        )
        .unwrap();
    }

    /// An instance `id` of `of` in assembly `frame` at `origin` (mm).
    pub(crate) fn place(s: &mut Session, id: &str, of: &str, origin: [f64; 3], fixed: bool) {
        call(
            s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id, "of": of,
                   "fixed": fixed, "placement": {"origin": origin}}),
        )
        .unwrap();
    }

    /// `frame`: plate `top` (20 × 20 × 5, a counterbored ISO 4762 M3 hole
    /// through) on plate `base` (20 × 20 × 10, M3 tapped 6 deep, drilled 8),
    /// both at (10, 10).
    pub(crate) fn stacked() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = fresh();
        plate(&mut s, "top", [20.0, 20.0, 5.0], [10.0, 10.0], "CBORE ISO4762 M3 THRU");
        plate(
            &mut s,
            "base",
            [20.0, 20.0, 10.0],
            [10.0, 10.0],
            "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
        );
        call(&mut s, "part.create", json!({"part": "frame", "kind": "assembly"})).unwrap();
        place(&mut s, "b", "base", [0.0, 0.0, 0.0], true);
        place(&mut s, "t", "top", [0.0, 0.0, 10.0], false);
        (dir, s)
    }

    pub(crate) fn frame() -> Id {
        Id::parse("frame", "part").unwrap()
    }

    #[test]
    fn hole_rows_are_members_where_their_occurrences_put_them() {
        let (_dir, mut s) = stacked();
        let (members, _) = gather(&mut s, &frame(), &Rev::Working).unwrap();
        let refs: Vec<_> = members
            .iter()
            .map(|m| (m.occurrence[0].as_str(), m.reference.as_str()))
            .collect();
        assert_eq!(refs, [("b", "base/h/a"), ("t", "top/h/a")]);
        let top = &members[1];
        assert!(
            (top.mouth - Point3::new(0.010, 0.010, 0.015)).length() < 1e-12,
            "{:?}",
            top.mouth
        );
        assert!((top.axis - Vector3::new(0.0, 0.0, -1.0)).length() < 1e-12);
        assert!((top.depth - 0.005).abs() < 1e-9, "{}", top.depth);
        assert!(matches!(top.form, Form::Counterbore(..)));
        assert_eq!(top.fastener, Some(("iso4762".into(), "M3".into())));
        let base = &members[0];
        let t = base.thread.as_ref().unwrap();
        assert_eq!(t.designation, "M3x0.5-6H");
        assert!((t.end - 0.006).abs() < 1e-9 && (base.depth - 0.008).abs() < 1e-9, "{t:?} {}", base.depth);
    }

    /// Component `id`: an ISO 4762 M3 × `length` mm socket head screw.
    pub(crate) fn screw(s: &mut Session, id: &str, length: f64) {
        call(s, "part.create", json!({"part": id})).unwrap();
        call(
            s,
            "feature.add",
            json!({"part": id, "type": "component", "id": "component",
                   "family": "socket_head_screw", "thread": "iso_metric:M3",
                   "dimensions": {"length": format!("{length} mm"), "head_diameter": "5.5 mm",
                                  "head_height": "3 mm", "socket_across_flats": "2.5 mm",
                                  "socket_depth": "1.3 mm"}}),
        )
        .unwrap();
    }

    /// Component `nut`: an M3 press-in nut.
    pub(crate) fn nut(s: &mut Session) {
        call(s, "part.create", json!({"part": "nut"})).unwrap();
        call(
            s,
            "feature.add",
            json!({"part": "nut", "type": "component", "id": "component",
                   "family": "press_in_nut", "thread": "iso_metric:M3",
                   "dimensions": {"body_diameter": "6.4 mm", "body_height": "1.5 mm",
                                  "shank_diameter": "4.2 mm", "shank_height": "1 mm"}}),
        )
        .unwrap();
    }

    #[test]
    fn screws_seat_at_their_origin_and_nuts_are_thread_members() {
        let (_dir, mut s) = stacked();
        screw(&mut s, "screw", 8.0);
        place(&mut s, "s", "screw", [10.0, 10.0, 12.0], false);
        nut(&mut s);
        place(&mut s, "n", "nut", [30.0, 0.0, 0.0], false);
        let (members, screws) = gather(&mut s, &frame(), &Rev::Working).unwrap();
        assert_eq!(screws.len(), 1, "{screws:?}");
        let sc = &screws[0];
        assert!((sc.seat - Point3::new(0.010, 0.010, 0.012)).length() < 1e-12);
        assert!((sc.axis - Vector3::new(0.0, 0.0, -1.0)).length() < 1e-12);
        assert!((sc.length - 0.008).abs() < 1e-12);
        assert!(sc.thread.as_ref().unwrap().designation.starts_with("M3"));
        assert_eq!(sc.head_diameter, Some(0.0055));
        let nut: Vec<_> = members.iter().filter(|m| m.kind == Kind::Thread).collect();
        assert_eq!(nut.len(), 1, "{members:?}");
        assert_eq!(nut[0].occurrence[0].as_str(), "n");
    }
}
