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
pub struct Screw;

fn threads_of(_o: &Occurrence, _p: &Part, _holes: &Holes) -> (Vec<Member>, Vec<Screw>) {
    (Vec::new(), Vec::new())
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
}
