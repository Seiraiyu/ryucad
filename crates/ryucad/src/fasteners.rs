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
pub mod place;

use crate::assembly::{Model, Occurrence};
use crate::doc::assembly::Rev;
use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::holes::{Holes, Row};
use crate::session::Session;
use ryukei::geom::{Box3, Point3, Rigid, Vector3};
use ryukei::tol::LINEAR_RESOLUTION;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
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
    /// A washer component's bore (ryucad 50.B), from its top face down.
    Washer,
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
    /// The component part its intent names (`hole --fastener-part`).
    pub fastener_part: Option<Id>,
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

/// The component part hole `fid` of `p` names for its fastener.
fn intent_part(p: &Part, fid: &Id) -> Option<Id> {
    match p.features.get(fid) {
        Some(Ok(Feature::Hole(h))) => h
            .fastener
            .as_ref()
            .and_then(|f| f.part.as_ref())
            .and_then(|f| Id::parse(&f.part, "part").ok()),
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
        fastener_part: intent_part(p, &r.feature),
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
                fastener_part: None,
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

/// How far two members' axes may turn from each other and still be one
/// line's: the cross product of their directions (about 0.06°). Solved
/// poses carry rounding far above the angular resolution, so joints are
/// grouped by what a screw sees, and `fastener_misaligned` says whether
/// it passes (plan 50.A, question Q-A).
pub const PARALLEL: f64 = 1e-3;

/// A member's or a screw's segment of its axis, metres.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Line {
    pub from: Point3,
    /// Unit.
    pub dir: Vector3,
    pub len: f64,
    pub radius: f64,
}

impl Line {
    fn to(&self) -> Point3 {
        self.from + self.dir * self.len
    }

    /// How far `p` is from this line (infinite).
    pub(crate) fn off(&self, p: Point3) -> f64 {
        (p - self.from).cross(self.dir).length()
    }

    /// Where `p` projects along this line, from its start.
    fn along(&self, p: Point3) -> f64 {
        (p - self.from).dot(self.dir)
    }

    fn bounds(&self) -> Box3 {
        let r = self.radius + LINEAR_RESOLUTION;
        let pad = Vector3::new(r, r, r);
        let (a, b) = (self.from, self.to());
        Box3::new(
            Point3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)) - pad,
            Point3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)) + pad,
        )
    }
}

/// Whether `a` and `b` are on one line of one joint: their directions
/// within [`PARALLEL`], each one's ends within the larger radius of the
/// other's line, and their spans along it overlapping or touching.
pub(crate) fn on_one_line(a: &Line, b: &Line) -> bool {
    if a.dir.cross(b.dir).length() > PARALLEL {
        return false;
    }
    let r = a.radius.max(b.radius) + LINEAR_RESOLUTION;
    if [a.off(b.from), a.off(b.to()), b.off(a.from), b.off(a.to())]
        .iter()
        .any(|d| *d > r)
    {
        return false;
    }
    let (s0, s1) = (a.along(b.from), a.along(b.to()));
    s0.min(s1) <= a.len + LINEAR_RESOLUTION && s0.max(s1) >= -LINEAR_RESOLUTION
}

impl Member {
    pub(crate) fn line(&self) -> Line {
        Line {
            from: self.mouth,
            dir: self.axis,
            len: self.depth,
            radius: self.drill / 2.0,
        }
    }
}

impl Screw {
    pub(crate) fn line(&self) -> Line {
        let major = self.thread.as_ref().map_or(0.0, |t| t.major);
        Line {
            from: self.seat,
            dir: self.axis,
            len: self.length,
            radius: major / 2.0,
        }
    }
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Joins `a` and `b`'s sets under the lower root, so the result doesn't
/// depend on the order pairs are found in.
fn union(parent: &mut [usize], a: usize, b: usize) {
    let (x, y) = (find(parent, a), find(parent, b));
    if x != y {
        parent[x.max(y)] = x.min(y);
    }
}

/// The sets of `lines` on one line ([`on_one_line`], transitively):
/// candidates by boxes swept along x, each set in index order, the sets
/// in order of their first index.
pub(crate) fn groups(lines: &[Line]) -> Vec<Vec<usize>> {
    let boxes: Vec<Box3> = lines.iter().map(Line::bounds).collect();
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|&i, &j| {
        boxes[i]
            .min()
            .x
            .total_cmp(&boxes[j].min().x)
            .then(i.cmp(&j))
    });
    let mut parent: Vec<usize> = (0..lines.len()).collect();
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if boxes[j].min().x > boxes[i].max().x {
                break;
            }
            if boxes[i].intersects(&boxes[j]) && on_one_line(&lines[i], &lines[j]) {
                union(&mut parent, i, j);
            }
        }
    }
    let mut sets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..lines.len() {
        let root = find(&mut parent, i);
        sets.entry(root).or_default().push(i);
    }
    sets.into_values().collect()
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
/// Occurrence `o`'s washer, if its part is a washer component: a member
/// from its top face down through its thickness, its drill its inner
/// diameter, so a joint's line runs through it.
fn washer_member(o: &Occurrence, p: &Part) -> Option<Member> {
    let (fid, c) = crate::components::component_of(p)?;
    if c.family != "washer" {
        return None;
    }
    let (t, d) = (c.si("thickness")?, c.si("inner_diameter")?);
    Some(Member {
        occurrence: o.path.clone(),
        part: o.part.clone(),
        reference: format!("{}/{fid}", p.id),
        kind: Kind::Washer,
        mouth: o.pose.apply_point(Point3::new(0.0, 0.0, t)),
        axis: o.pose.apply_vector(Vector3::new(0.0, 0.0, -1.0)),
        depth: t,
        drill: d,
        thread: None,
        form: Form::Plain,
        fastener: None,
        fastener_part: None,
    })
}

pub(crate) fn gather(
    session: &mut Session,
    asm: &Id,
    rev: &Rev,
) -> Result<(Vec<Member>, Vec<Screw>)> {
    let model = session.model(asm, rev)?;
    let mut parts: BTreeMap<(Id, String), Placed> = BTreeMap::new();
    for o in &model.occurrences {
        let k = (o.part.clone(), format!("{:?}", o.rev));
        if let std::collections::btree_map::Entry::Vacant(e) = parts.entry(k) {
            let part = part_at(session, &o.part, &o.rev)?;
            let holes = crate::holes::at(session, &o.part, &o.rev)?;
            e.insert(Placed { part, holes });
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
        members.extend(washer_member(o, &at.part));
    }
    Ok((members, screws))
}

/// What a member does in its joint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The hole the screw's head is at.
    Head,
    /// A clearance member between the head and the thread or nut side.
    Pass,
    /// The thread the screw engages.
    Thread,
    /// The far clearance hole, where a nut goes.
    NutSide,
    /// Past the thread.
    Beyond,
    /// A washer on the joint's line (ryucad 50.B).
    Washer,
}

impl Role {
    pub fn key(self) -> &'static str {
        match self {
            Role::Head => "head",
            Role::Pass => "pass",
            Role::Thread => "thread",
            Role::NutSide => "nut_side",
            Role::Beyond => "beyond",
            Role::Washer => "washer",
        }
    }
}

/// A member in its joint: `near` and `far` along the joint's axis from
/// its origin, metres.
#[derive(Clone, Debug)]
pub struct InJoint {
    pub member: Member,
    pub role: Role,
    pub near: f64,
    pub far: f64,
}

/// A screw in its joint: its seat and tip along the axis.
#[derive(Clone, Debug)]
pub struct ScrewIn {
    pub screw: Screw,
    pub seat: f64,
    pub tip: f64,
}

/// The joint's thread, and where it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct JointThread {
    pub designation: String,
    pub major: f64,
    pub pitch: f64,
    /// `thread` (its thread member), `fastener` (the head's intent) or
    /// `screw`.
    pub from: &'static str,
}

/// The screw lengths that fit a joint, metres from the seat, by the
/// common-practice rule (`source: common_practice` with its note).
#[derive(Clone, Debug, PartialEq)]
pub struct Lengths {
    pub min: f64,
    /// None when nothing is within reach.
    pub max: Option<f64>,
    /// How far the rule asks it to engage, or to pass a nut side.
    pub engagement: f64,
    /// A nut side's: add the nut's (and its washers') height.
    pub plus_nut: bool,
}

#[derive(Clone, Debug)]
pub struct Joint {
    pub id: String,
    /// `head`, `either` (clearance both ends, no mouth form, no screw) or
    /// `none` (no head hole).
    pub direction: &'static str,
    /// The head's mouth on the axis, the assembly's frame.
    pub origin: Point3,
    /// Unit, from the head into the joint.
    pub axis: Vector3,
    pub members: Vec<InJoint>,
    /// The washers on its line (ryucad 50.B), along the axis from its
    /// origin, in order: folded into `seat` and `grip_end`, never its
    /// members or its ID.
    pub washers: Vec<InJoint>,
    pub screws: Vec<ScrewIn>,
    pub thread: Option<JointThread>,
    /// Along the axis from the origin.
    pub seat: Option<f64>,
    pub grip_end: Option<f64>,
    /// A blind thread's end (question Q-B).
    pub thread_end: Option<f64>,
    pub thread_len: Option<f64>,
    /// From the seat to the first thing the tip meets; none when nothing
    /// is within reach.
    pub free: Option<f64>,
    pub lengths: Option<Lengths>,
    pub uncertain: bool,
}

/// What `joints` found.
#[derive(Clone, Debug, Default)]
pub struct Joints {
    pub joints: Vec<Joint>,
    /// Holes in one occurrence with nothing on their line.
    pub lone: Vec<Member>,
    /// Screws on no member's line.
    pub unholed: Vec<Screw>,
}

/// `path` as text: `<asm>/<a>/<b>`.
pub(crate) fn occurrence(asm: &Id, path: &[Id]) -> String {
    let mut s = asm.to_string();
    for p in path {
        s.push('/');
        s.push_str(p.as_str());
    }
    s
}

fn neg(v: Vector3) -> Vector3 {
    v * -1.0
}

/// The way a set runs, from its head, and what decided it: a screw's
/// direction; else the end opposite the one threaded end; else an end
/// whose mouth form faces out; else either way (`d0`).
fn orient(ms: &[&Member], ss: &[&Screw]) -> (Vector3, &'static str) {
    let d0 = ms
        .first()
        .map(|m| m.axis)
        .or(ss.first().map(|s| s.axis))
        .expect("a set");
    if let Some(s) = ss.first() {
        return (if s.axis.dot(d0) >= 0.0 { d0 } else { neg(d0) }, "head");
    }
    let o = ms[0].mouth;
    let span = |m: &Member| {
        let a = (m.mouth - o).dot(d0);
        let b = a + m.axis.dot(d0) * m.depth;
        (a.min(b), a.max(b))
    };
    let (mut lo, mut hi) = (0, 0);
    for (i, m) in ms.iter().enumerate() {
        if span(m).0 < span(ms[lo]).0 {
            lo = i;
        }
        if span(m).1 > span(ms[hi]).1 {
            hi = i;
        }
    }
    let threaded = |m: &Member| m.thread.is_some();
    if lo != hi {
        match (threaded(ms[lo]), threaded(ms[hi])) {
            (true, false) => return (neg(d0), "head"),
            (false, true) => return (d0, "head"),
            _ => {}
        }
    }
    let faces_out = |m: &Member, way: f64| m.form != Form::Plain && m.axis.dot(d0) * way > 0.0;
    if faces_out(ms[lo], 1.0) {
        return (d0, "head");
    }
    if faces_out(ms[hi], -1.0) {
        return (neg(d0), "head");
    }
    (d0, "either")
}

/// `members` and `screws` grouped, oriented and given roles (`asm` names
/// their occurrences).
pub(crate) fn assemble(asm: &Id, members: Vec<Member>, screws: Vec<Screw>) -> Joints {
    let lines: Vec<Line> = members
        .iter()
        .map(Member::line)
        .chain(screws.iter().map(Screw::line))
        .collect();
    let n = members.len();
    let mut out = Joints::default();
    for set in groups(&lines) {
        let ms: Vec<&Member> = set
            .iter()
            .filter(|&&i| i < n)
            .map(|&i| &members[i])
            .collect();
        let ss: Vec<&Screw> = set
            .iter()
            .filter(|&&i| i >= n)
            .map(|&i| &screws[i - n])
            .collect();
        let (ws, ms): (Vec<&Member>, Vec<&Member>) =
            ms.into_iter().partition(|m| m.kind == Kind::Washer);
        if ms.is_empty() {
            out.unholed.extend(ss.into_iter().cloned());
            continue;
        }
        let places: BTreeSet<&Vec<Id>> = ms.iter().map(|m| &m.occurrence).collect();
        if places.len() < 2 && ss.is_empty() {
            out.lone
                .extend(ms.into_iter().filter(|m| m.kind == Kind::Hole).cloned());
            continue;
        }
        let (axis, mut direction) = orient(&ms, &ss);
        let o = ms[0].mouth;
        let mut placed: Vec<InJoint> = ms
            .iter()
            .map(|m| {
                let a = (m.mouth - o).dot(axis);
                let b = a + m.axis.dot(axis) * m.depth;
                InJoint {
                    member: (*m).clone(),
                    role: Role::Pass,
                    near: a.min(b),
                    far: a.max(b),
                }
            })
            .collect();
        placed.sort_by(|a, b| a.near.total_cmp(&b.near));
        let base = placed[0].near;
        // On the first member's own axis (the head's), level with its
        // near end: a joint without a screw is judged along it.
        let first = &placed[0].member;
        let origin = first.mouth - axis * ((first.mouth - o).dot(axis) - base);
        for p in &mut placed {
            p.near -= base;
            p.far -= base;
        }
        let head_ok = placed[0].member.kind == Kind::Hole && placed[0].member.thread.is_none();
        if !head_ok {
            direction = "none";
        }
        roles(&mut placed, head_ok);
        let mut washers: Vec<InJoint> = ws
            .iter()
            .map(|m| {
                let a = (m.mouth - origin).dot(axis);
                let b = a + m.axis.dot(axis) * m.depth;
                InJoint {
                    member: (*m).clone(),
                    role: Role::Washer,
                    near: a.min(b),
                    far: a.max(b),
                }
            })
            .collect();
        washers.sort_by(|a, b| a.near.total_cmp(&b.near));
        let screws_in = ss
            .iter()
            .map(|s| {
                let seat = (s.seat - origin).dot(axis);
                ScrewIn {
                    screw: (*s).clone(),
                    seat,
                    tip: seat + s.axis.dot(axis) * s.length,
                }
            })
            .collect();
        let head = &placed[0].member;
        let mut joint = Joint {
            id: format!("{}/{}", occurrence(asm, &head.occurrence), head.reference),
            direction,
            origin,
            axis,
            members: placed,
            washers,
            screws: screws_in,
            thread: None,
            seat: None,
            grip_end: None,
            thread_end: None,
            thread_len: None,
            free: None,
            lengths: None,
            uncertain: false,
        };
        joint.measure();
        out.joints.push(joint);
    }
    out
}

/// Roles along a joint sorted by `near`: the head first (when it is a
/// clearance hole), the first threaded member after it the thread, those
/// between passes, those after beyond; with no thread, the last is the
/// nut side.
fn roles(placed: &mut [InJoint], head_ok: bool) {
    let start = usize::from(head_ok);
    if head_ok {
        placed[0].role = Role::Head;
    }
    match placed
        .iter()
        .skip(start)
        .position(|p| p.member.thread.is_some())
    {
        Some(k) => {
            let t = start + k;
            for (i, p) in placed.iter_mut().enumerate().skip(start) {
                p.role = match i.cmp(&t) {
                    std::cmp::Ordering::Less => Role::Pass,
                    std::cmp::Ordering::Equal => Role::Thread,
                    std::cmp::Ordering::Greater => Role::Beyond,
                };
            }
        }
        None if placed.len() > 1 => {
            let last = placed.len() - 1;
            placed[last].role = Role::NutSide;
        }
        None => {}
    }
}

/// The thread of a metric fastener intent (`iso4762`, `M3`): ISO 261's
/// coarse pitch.
fn intent_thread(f: &(String, String)) -> Option<JointThread> {
    if !f.0.starts_with("iso") {
        return None;
    }
    let size = ryu_standards::iso_metric::size(&f.1)?;
    let pitch = *size.pitches.first()?;
    Some(JointThread {
        designation: f.1.clone(),
        major: size.major as f64 * 1e-9,
        pitch: pitch as f64 * 1e-9,
        from: "fastener",
    })
}

/// A member's thread along the joint's axis, from its origin.
fn region(origin: Point3, axis: Vector3, m: &Member) -> Option<(f64, f64)> {
    let t = m.thread.as_ref()?;
    let at = (m.mouth - origin).dot(axis);
    let way = if m.axis.dot(axis) >= 0.0 { 1.0 } else { -1.0 };
    let (a, b) = (at + way * t.start, at + way * t.end);
    Some((a.min(b), a.max(b)))
}

impl Joint {
    /// From the seat to where the thread starts, or to the nut side's far
    /// face.
    pub fn grip(&self) -> Option<f64> {
        Some(self.grip_end? - self.seat?)
    }

    /// The seat, grip end, thread and blind thread's end.
    fn measure(&mut self) {
        let head = &self.members[0];
        if head.role == Role::Head {
            let faces_along = head.member.axis.dot(self.axis) > 0.0;
            self.seat = Some(if faces_along {
                head.member.form.seat()
            } else {
                0.0
            });
        }
        if let Some(t) = self.members.iter().find(|m| m.role == Role::Thread) {
            if let Some((a, b)) = region(self.origin, self.axis, &t.member) {
                self.grip_end = Some(a);
                self.thread_len = Some(b - a);
                // A blind thread limits the reach (question Q-B); a thread
                // through its member, a nut's or an insert's, doesn't.
                if t.member.kind == Kind::Hole && b < t.far - LINEAR_RESOLUTION {
                    self.thread_end = Some(b);
                }
            }
            let th = t.member.thread.as_ref().expect("a thread member");
            self.thread = Some(JointThread {
                designation: th.designation.clone(),
                major: th.major,
                pitch: th.pitch,
                from: "thread",
            });
        } else if let Some(n) = self.members.iter().find(|m| m.role == Role::NutSide) {
            self.grip_end = Some(n.far);
        }
        if self.thread.is_none() {
            self.thread = self.members[0]
                .member
                .fastener
                .as_ref()
                .and_then(intent_thread);
        }
        if self.thread.is_none()
            && let Some(t) = self.screws.first().and_then(|s| s.screw.thread.as_ref())
        {
            self.thread = Some(JointThread {
                designation: t.designation.clone(),
                major: t.major,
                pitch: t.pitch,
                from: "screw",
            });
        }
        // Washers stacked on the seat lift it; those on a nut side's far
        // face carry its grip end past them (a nut's thread is its own).
        if let Some(mut s) = self.seat {
            while let Some(w) = self
                .washers
                .iter()
                .find(|w| (w.far - s).abs() <= STACKED && w.near < s)
            {
                s = w.near;
            }
            self.seat = Some(s);
        }
        let nut_side = self.members.iter().any(|m| m.role == Role::NutSide);
        if nut_side && let Some(mut g) = self.grip_end {
            while let Some(w) = self
                .washers
                .iter()
                .find(|w| (w.near - g).abs() <= STACKED && w.far > g)
            {
                g = w.far;
            }
            self.grip_end = Some(g);
        }
    }
}

/// How near a washer's face must be to a seat or a grip end to be
/// stacked on it.
const STACKED: f64 = 1e-6;

/// How far past a joint's far end its reach is looked for.
pub const REACH: f64 = 0.1;

/// A solid of an occurrence, to cast joints' lines through.
pub(crate) struct Obstacle {
    path: Vec<Id>,
    to_part: Rigid,
    built: Arc<crate::rebuild::Built>,
    faces: crate::hole::exits::Faces,
    bounds: Box3,
}

pub(crate) fn obstacles(model: &Model) -> Vec<Obstacle> {
    let mut out = Vec::new();
    for o in &model.occurrences {
        for s in &o.solids {
            let Some(bounds) = crate::interference::world_box(&s.built.body, &o.pose) else {
                continue;
            };
            out.push(Obstacle {
                path: o.path.clone(),
                to_part: o.pose.inverse(),
                built: Arc::clone(&s.built),
                faces: crate::hole::exits::Faces::of(&s.built.body),
                bounds,
            });
        }
    }
    out
}

impl Joint {
    /// From the seat to the first thing a tip meets: the blind thread's
    /// end, or the first material of any occurrence but the joint's
    /// screws along the axis within [`REACH`] past its far end.
    fn reach(&mut self, obstacles: &[Obstacle], job: &ryu_session::job::Job) {
        let Some(seat) = self.seat else {
            return;
        };
        let skip: BTreeSet<&Vec<Id>> = self.screws.iter().map(|s| &s.screw.occurrence).collect();
        let far = self.members.iter().map(|m| m.far).fold(seat, f64::max) + REACH;
        let from = self.origin + self.axis * seat;
        let line = Line {
            from,
            dir: self.axis,
            len: far - seat,
            radius: 0.0,
        }
        .bounds();
        let work = crate::work::work(job);
        let mut best = self.thread_end.map(|t| t - seat);
        for ob in obstacles {
            if skip.contains(&ob.path) || !ob.bounds.intersects(&line) {
                continue;
            }
            let p = ob.to_part.apply_point(from);
            let d = ob.to_part.apply_vector(self.axis);
            match crate::hole::exits::exits_in(&ob.built.body, &ob.faces, p, d, &work) {
                Ok(stretches) => {
                    if let Some(s) = stretches.iter().find(|s| s[1] > LINEAR_RESOLUTION) {
                        let t = s[0].max(0.0);
                        if t <= far - seat {
                            best = Some(best.map_or(t, |b: f64| b.min(t)));
                        }
                    }
                }
                Err(_) => self.uncertain = true,
            }
        }
        self.free = best;
    }
}

/// What the rule takes (design 1500, Lengths).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// A thread engages at least this times its diameter.
    pub min_engagement: f64,
    /// Past a nut by at least this many pitches.
    pub protrusion: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            min_engagement: 1.0,
            protrusion: 2.0,
        }
    }
}

impl Options {
    /// Given values over the defaults, each a finite number above 0.
    pub fn new(min_engagement: Option<f64>, protrusion: Option<f64>) -> Result<Options> {
        let d = Options::default();
        let o = Options {
            min_engagement: min_engagement.unwrap_or(d.min_engagement),
            protrusion: protrusion.unwrap_or(d.protrusion),
        };
        for (k, x) in [
            ("min_engagement", o.min_engagement),
            ("protrusion", o.protrusion),
        ] {
            if !(x > 0.0 && x.is_finite()) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("{k} is a number above 0, not {x}"),
                )
                .with("param", k));
            }
        }
        Ok(o)
    }
}

impl Joint {
    /// Into a thread, at least `min_engagement` × D or the whole thread,
    /// whichever is shorter; past a nut side, `protrusion` pitches (and
    /// the nut). Never past the free reach.
    fn lengths_by(&mut self, o: Options) {
        let (Some(seat), Some(end), Some(t)) = (self.seat, self.grip_end, self.thread.as_ref())
        else {
            return;
        };
        let into = self.members.iter().any(|m| m.role == Role::Thread);
        let (need, plus_nut) = if into {
            (
                (o.min_engagement * t.major).min(self.thread_len.unwrap_or(f64::INFINITY)),
                false,
            )
        } else {
            (o.protrusion * t.pitch, true)
        };
        self.lengths = Some(Lengths {
            min: end + need - seat,
            max: self.free,
            engagement: need,
            plus_nut,
        });
    }
}

/// What `asm`'s working joints are cached by: the model's hash, each part
/// placed's holes key (or its revision), and the options' bits.
fn cache_key(session: &mut Session, model: &Model, o: Options) -> Result<String> {
    let mut h = blake3::Hasher::new();
    h.update(model.hash.as_bytes());
    let mut seen = BTreeSet::new();
    for oc in &model.occurrences {
        let rev = format!("{:?}", oc.rev);
        if !seen.insert((oc.part.clone(), rev.clone())) {
            continue;
        }
        h.update(oc.part.as_str().as_bytes());
        h.update(&[0]);
        if oc.rev == Rev::Working {
            h.update(crate::holes::key(session, &oc.part)?.as_bytes());
        } else {
            h.update(rev.as_bytes());
        }
        h.update(&[0]);
    }
    h.update(&o.min_engagement.to_bits().to_le_bytes());
    h.update(&o.protrusion.to_bits().to_le_bytes());
    Ok(h.finalize().to_hex()[..32].to_owned())
}

/// `asm`'s joints at `rev` (the working files when none), the working
/// files' cached on the session's store.
pub fn joints(
    session: &mut Session,
    asm: &Id,
    rev: Option<&str>,
    opts: Options,
) -> Result<Arc<Joints>> {
    let (_, session) = session.at(rev)?;
    let p = session.project().part(asm)?;
    if crate::part::part_kind(p) != crate::doc::files::PartKind::Assembly {
        return Err(Error::new(
            Code::WrongPartKind,
            format!("{asm} is a part: only an assembly has fastener joints"),
        )
        .with("part", asm));
    }
    let model = session.model(asm, &Rev::Working)?;
    let key = cache_key(session, &model, opts)?;
    if let Some((k, j)) = session.store().joints.get(asm)
        && *k == key
    {
        return Ok(Arc::clone(j));
    }
    let (members, screws) = gather(session, asm, &Rev::Working)?;
    let obs = obstacles(&model);
    let mut found = assemble(asm, members, screws);
    let job = session.job().clone();
    {
        use rayon::prelude::*;
        found
            .joints
            .par_iter_mut()
            .for_each(|j| j.reach(&obs, &job));
    }
    // A cancel that stopped a cast mid-way left a reach undecided.
    job.check()?;
    for j in &mut found.joints {
        j.lengths_by(opts);
    }
    let found = Arc::new(found);
    session.put_joints(asm.clone(), key, Arc::clone(&found));
    Ok(found)
}

fn mm(x: f64) -> Value {
    json!(x * 1e3)
}

fn opt_mm(x: Option<f64>) -> Value {
    x.map_or(Value::Null, mm)
}

impl Member {
    pub fn to_json(&self, asm: &Id) -> Value {
        json!({"occurrence": occurrence(asm, &self.occurrence), "part": self.part,
               "ref": self.reference,
               "kind": match self.kind {
                   Kind::Hole => "hole",
                   Kind::Thread => "thread",
                   Kind::Washer => "washer",
               },
               "drill_mm": self.drill * 1e3,
               "thread": self.thread.as_ref().map(|t| t.designation.clone())})
    }
}

impl Lengths {
    pub fn to_json(&self) -> Value {
        json!({"min_mm": self.min * 1e3, "max_mm": opt_mm(self.max),
               "engagement_mm": self.engagement * 1e3, "plus_nut": self.plus_nut,
               "fits": self.max.is_none_or(|m| m + LINEAR_RESOLUTION >= self.min),
               "source": "common_practice", "note": ryu_standards::common_practice::NOTE})
    }
}

impl Joint {
    pub fn to_json(&self, asm: &Id) -> Value {
        let o = self.origin;
        let members: Vec<Value> = self
            .members
            .iter()
            .map(|m| {
                let mut x = m.member.to_json(asm);
                x["role"] = json!(m.role.key());
                x["from_mm"] = mm(m.near);
                x["to_mm"] = mm(m.far);
                x
            })
            .collect();
        let fasteners: Vec<Value> = self
            .screws
            .iter()
            .map(|s| {
                json!({"occurrence": occurrence(asm, &s.screw.occurrence), "part": s.screw.part,
                       "family": s.screw.family, "mpn": s.screw.mpn,
                       "length_mm": s.screw.length * 1e3,
                       "seat_mm": s.seat * 1e3, "tip_mm": s.tip * 1e3})
            })
            .collect();
        let mut v = json!({
            "id": self.id, "direction": self.direction,
            "origin_m": [o.x, o.y, o.z], "axis": [self.axis.x, self.axis.y, self.axis.z],
            "thread": self.thread.as_ref().map(|t| json!({"designation": t.designation,
                "major_mm": t.major * 1e3, "pitch_mm": t.pitch * 1e3, "from": t.from})),
            "members": members,
            "seat_mm": opt_mm(self.seat), "grip_mm": opt_mm(self.grip()),
            "free_mm": opt_mm(self.free),
            "lengths": self.lengths.as_ref().map(Lengths::to_json),
            "fasteners": fasteners,
        });
        if self.uncertain {
            v["uncertain"] = json!(true);
        }
        if !self.washers.is_empty() {
            v["washers"] = json!(
                self.washers
                    .iter()
                    .map(|w| {
                        let mut x = w.member.to_json(asm);
                        x["role"] = json!(w.role.key());
                        x["from_mm"] = mm(w.near);
                        x["to_mm"] = mm(w.far);
                        x
                    })
                    .collect::<Vec<_>>()
            );
        }
        v
    }

    /// An `either` joint from its other end: the last member's far end
    /// is the origin, the axis turned round, the members in reverse,
    /// measured again (its reach cast again through `obstacles`). Its ID
    /// stays its own.
    pub(crate) fn reversed(&self, o: Options, obstacles: &[Obstacle]) -> Joint {
        let far = self.members.last().map_or(0.0, |m| m.far);
        let flip = |m: &InJoint| InJoint {
            near: far - m.far,
            far: far - m.near,
            ..m.clone()
        };
        let mut members: Vec<InJoint> = self.members.iter().rev().map(flip).collect();
        let n = members.len();
        for (i, m) in members.iter_mut().enumerate() {
            m.role = if i == 0 {
                Role::Head
            } else if i + 1 == n {
                Role::NutSide
            } else {
                Role::Pass
            };
        }
        let mut washers: Vec<InJoint> = self.washers.iter().rev().map(flip).collect();
        washers.sort_by(|a, b| a.near.total_cmp(&b.near));
        let mut j = Joint {
            origin: self.origin + self.axis * far,
            axis: neg(self.axis),
            members,
            washers,
            screws: Vec::new(),
            seat: None,
            grip_end: None,
            thread_end: None,
            thread_len: None,
            free: None,
            lengths: None,
            uncertain: false,
            ..self.clone()
        };
        j.measure();
        j.reach(obstacles, &ryu_session::job::Job::default());
        j.lengths_by(o);
        j
    }

    /// Whether any member or screw lies under instance path `under`.
    pub(crate) fn under(&self, under: &[Id]) -> bool {
        self.members
            .iter()
            .any(|m| m.member.occurrence.starts_with(under))
            || self
                .screws
                .iter()
                .any(|s| s.screw.occurrence.starts_with(under))
    }
}

/// An instance path from its text (`a/b`).
pub(crate) fn path_of(text: &str) -> Result<Vec<Id>> {
    text.split('/').map(|s| Id::parse(s, "instance")).collect()
}

/// `fasteners.list`.
pub fn request(
    session: &mut Session,
    part: &str,
    instance: Option<&str>,
    lone: bool,
    rev: Option<&str>,
    opts: Options,
) -> Result<Value> {
    let asm = crate::part::part_id(part)?;
    let under = instance.map(path_of).transpose()?.unwrap_or_default();
    let j = joints(session, &asm, rev, opts)?;
    let joints: Vec<Value> = j
        .joints
        .iter()
        .filter(|x| x.under(&under))
        .map(|x| x.to_json(&asm))
        .collect();
    let mut v = json!({"assembly": asm, "count": joints.len(), "joints": joints,
        "options": {"min_engagement": opts.min_engagement, "protrusion": opts.protrusion}});
    let unholed: Vec<String> = j
        .unholed
        .iter()
        .filter(|s| s.occurrence.starts_with(&under))
        .map(|s| occurrence(&asm, &s.occurrence))
        .collect();
    if !unholed.is_empty() {
        v["unholed"] = json!(unholed);
    }
    if lone {
        v["lone"] = json!(
            j.lone
                .iter()
                .filter(|m| m.occurrence.starts_with(&under))
                .map(|m| m.to_json(&asm))
                .collect::<Vec<_>>()
        );
    }
    Ok(v)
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
        plate(
            &mut s,
            "top",
            [20.0, 20.0, 5.0],
            [10.0, 10.0],
            "CBORE ISO4762 M3 THRU",
        );
        plate(
            &mut s,
            "base",
            [20.0, 20.0, 10.0],
            [10.0, 10.0],
            "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
        );
        call(
            &mut s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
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
        assert!(
            (t.end - 0.006).abs() < 1e-9 && (base.depth - 0.008).abs() < 1e-9,
            "{t:?} {}",
            base.depth
        );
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

    /// Component `id`: an M3 flat washer `t` mm thick (3.2 × 7).
    pub(crate) fn washer(s: &mut Session, id: &str, t: f64) {
        call(s, "part.create", json!({"part": id})).unwrap();
        call(
            s,
            "feature.add",
            json!({"part": id, "type": "component", "id": "component",
                   "family": "washer", "thread": "iso_metric:M3",
                   "dimensions": {"inner_diameter": "3.2 mm", "outer_diameter": "7 mm",
                                  "thickness": format!("{t} mm")}}),
        )
        .unwrap();
    }

    /// Component `hex`: an M3 hex nut, 5.5 across flats, 2.4 high.
    pub(crate) fn hex_nut(s: &mut Session) {
        call(s, "part.create", json!({"part": "hex"})).unwrap();
        call(
            s,
            "feature.add",
            json!({"part": "hex", "type": "component", "id": "component",
                   "family": "hex_nut", "thread": "iso_metric:M3",
                   "dimensions": {"across_flats": "5.5 mm", "height": "2.4 mm"}}),
        )
        .unwrap();
    }

    /// `place`, with the instance's z along `z`.
    pub(crate) fn place_z(s: &mut Session, id: &str, of: &str, origin: [f64; 3], z: [f64; 3]) {
        call(
            s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id, "of": of,
                   "fixed": false, "placement": {"origin": origin, "z": z}}),
        )
        .unwrap();
    }

    /// Two 5 mm plates through ⌀3.4 at (10, 10), `x` fixed at z 0 and `y`
    /// on it.
    pub(crate) fn through_pair(s: &mut Session) {
        plate(s, "a", [20.0, 20.0, 5.0], [10.0, 10.0], "DIA 3.4 THRU");
        call(
            s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
        place(s, "x", "a", [0.0, 0.0, 0.0], true);
        place(s, "y", "a", [0.0, 0.0, 5.0], false);
    }

    #[test]
    fn a_head_washer_lifts_the_seat_and_a_nut_sides_washer_the_grip_end() {
        let (_dir, mut s) = fresh();
        through_pair(&mut s);
        washer(&mut s, "w", 0.5);
        hex_nut(&mut s);
        // A washer on top (z 10 up), one under the bottom plate and the
        // nut under it, both turned to face down.
        place_z(&mut s, "hw", "w", [10.0, 10.0, 10.0], [0.0, 0.0, 1.0]);
        place_z(&mut s, "nw", "w", [10.0, 10.0, 0.0], [0.0, 0.0, -1.0]);
        place_z(&mut s, "n", "hex", [10.0, 10.0, -0.5], [0.0, 0.0, -1.0]);
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        assert_eq!(j.joints.len(), 1, "{:?}", j.joints);
        let joint = &j.joints[0];
        // The washers are on the joint, never its members or its ID.
        assert_eq!(joint.washers.len(), 2, "{joint:?}");
        assert!(joint.members.iter().all(|m| m.member.kind != Kind::Washer));
        // Its ends are a hole and the nut's thread, so it runs one way.
        assert_eq!(joint.members.last().unwrap().role, Role::Thread);
        assert_eq!(
            joint.members.last().unwrap().member.occurrence[0].as_str(),
            "n"
        );
        // The seat is the head washer's top, 0.5 mm before the mouth.
        assert!(
            (joint.seat.unwrap() + 0.0005).abs() < 1e-9,
            "{:?}",
            joint.seat
        );
        // The grip: the washer, two plates, the washer: 11 mm.
        assert!(
            (joint.grip().unwrap() - 0.011).abs() < 1e-9,
            "{:?}",
            joint.grip()
        );
        let v = joint.to_json(&frame());
        assert_eq!(v["washers"].as_array().unwrap().len(), 2);
        assert_eq!(v["washers"][0]["role"], "washer");
    }

    #[test]
    fn a_nut_sides_washer_with_no_nut_carries_the_grip_end() {
        let (_dir, mut s) = fresh();
        through_pair(&mut s);
        washer(&mut s, "w", 0.5);
        place_z(&mut s, "nw", "w", [10.0, 10.0, 0.0], [0.0, 0.0, -1.0]);
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        let joint = &j.joints[0];
        assert_eq!(joint.members.last().unwrap().role, Role::NutSide);
        assert!(
            (joint.grip().unwrap() - 0.0105).abs() < 1e-9,
            "{:?}",
            joint.grip()
        );
    }

    #[test]
    fn an_either_joint_reversed_runs_from_its_other_end() {
        let (_dir, mut s) = fresh();
        through_pair(&mut s);
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        let a = &j.joints[0];
        assert_eq!(a.direction, "either");
        let model = s.model(&frame(), &Rev::Working).unwrap();
        let b = a.reversed(Options::default(), &obstacles(&model));
        assert!((a.axis + b.axis).length() < 1e-12);
        assert_eq!(
            b.members[0].member.occurrence,
            a.members.last().unwrap().member.occurrence
        );
        assert_eq!(b.members[0].role, Role::Head);
        assert_eq!(b.members.last().unwrap().role, Role::NutSide);
        assert!((a.grip().unwrap() - b.grip().unwrap()).abs() < 1e-12);
        assert_eq!(b.id, a.id, "the joint keeps its ID");
    }

    #[test]
    fn a_joint_with_no_washer_answers_as_it_did() {
        let (_dir, mut s) = fresh();
        through_pair(&mut s);
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        assert!(j.joints[0].washers.is_empty());
        assert!(j.joints[0].to_json(&frame()).get("washers").is_none());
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

    pub(crate) fn line(from: [f64; 3], dir: [f64; 3], len: f64, radius: f64) -> Line {
        let d = Vector3::new(dir[0], dir[1], dir[2]);
        Line {
            from: Point3::new(from[0], from[1], from[2]),
            dir: d * (1.0 / d.length()),
            len,
            radius,
        }
    }

    #[test]
    fn lines_pair_when_coaxial_enough_and_in_contact() {
        let a = line([0.0, 0.0, 0.015], [0.0, 0.0, -1.0], 0.005, 0.0017);
        let below = |x: f64, z: f64, dir: [f64; 3]| line([x, 0.0, z], dir, 0.008, 0.00125);
        // The plate below, touching: one line.
        assert!(on_one_line(&a, &below(0.0, 0.010, [0.0, 0.0, -1.0])));
        // Drilled from below, so its axis runs the other way: still one line.
        assert!(on_one_line(&a, &below(0.0, 0.002, [0.0, 0.0, 1.0])));
        // 0.3 mm off, inside the larger radius: one line (misaligned is the check's).
        assert!(on_one_line(&a, &below(0.0003, 0.010, [0.0, 0.0, -1.0])));
        // 2 mm off: not.
        assert!(!on_one_line(&a, &below(0.002, 0.010, [0.0, 0.0, -1.0])));
        // A gap of 1 mm along the axis: not in contact.
        assert!(!on_one_line(&a, &below(0.0, 0.009, [0.0, 0.0, -1.0])));
        // Turned 0.1 rad: not one line.
        assert!(!on_one_line(&a, &below(0.0, 0.010, [0.1, 0.0, -1.0])));
    }

    #[test]
    fn groups_join_what_touches_and_keep_their_order() {
        let lines = [
            line([0.0, 0.0, 0.015], [0.0, 0.0, -1.0], 0.005, 0.0017),
            line([0.05, 0.0, 0.010], [0.0, 0.0, -1.0], 0.010, 0.0017),
            line([0.0, 0.0, 0.010], [0.0, 0.0, -1.0], 0.008, 0.00125),
            // 1 mm below line 1's end: a gap, so a set of its own.
            line([0.05, 0.0, -0.001], [0.0, 0.0, -1.0], 0.003, 0.0017),
            // Touching line 3's end: joins it.
            line([0.05, 0.0, -0.004], [0.0, 0.0, -1.0], 0.002, 0.0017),
        ];
        assert_eq!(groups(&lines), [vec![0, 2], vec![1], vec![3, 4]]);
    }

    #[test]
    fn a_joint_runs_from_its_counterbore_to_its_thread() {
        let (_dir, mut s) = stacked();
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        assert_eq!(j.joints.len(), 1, "{:?}", j.joints);
        let joint = &j.joints[0];
        assert_eq!(joint.id, "frame/t/top/h/a");
        assert_eq!(joint.direction, "head");
        let roles: Vec<_> = joint
            .members
            .iter()
            .map(|m| (m.member.reference.as_str(), m.role))
            .collect();
        assert_eq!(roles, [("top/h/a", Role::Head), ("base/h/a", Role::Thread)]);
        assert!((joint.axis - Vector3::new(0.0, 0.0, -1.0)).length() < 1e-12);
        assert!(j.lone.is_empty() && j.unholed.is_empty());
    }

    #[test]
    fn a_hole_alone_is_lone_and_a_clearance_run_goes_either_way() {
        let (_dir, mut s) = fresh();
        plate(&mut s, "a", [20.0, 20.0, 5.0], [10.0, 10.0], "DIA 3.4 THRU");
        plate(&mut s, "b", [20.0, 20.0, 5.0], [10.0, 10.0], "DIA 3.4 THRU");
        call(
            &mut s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
        place(&mut s, "x", "a", [0.0, 0.0, 0.0], true);
        place(&mut s, "y", "b", [0.0, 0.0, 5.0], false);
        place(&mut s, "z", "a", [50.0, 0.0, 0.0], false);
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        assert_eq!(j.joints.len(), 1, "{:?}", j.joints);
        assert_eq!(j.joints[0].direction, "either");
        assert_eq!(j.joints[0].members.last().unwrap().role, Role::NutSide);
        assert_eq!(j.lone.len(), 1);
        assert_eq!(j.lone[0].occurrence[0].as_str(), "z");
    }

    #[test]
    fn the_grip_runs_from_the_counterbore_floor_to_the_thread() {
        let (_dir, mut s) = stacked();
        let holes = crate::holes::list(&mut s, &Id::parse("top", "part").unwrap(), None).unwrap();
        let cb = holes.rows[0].sizes.counterbore.as_ref().unwrap().1.si;
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        let joint = &j.joints[0];
        assert!((joint.seat.unwrap() - cb).abs() < 1e-12);
        assert!(
            (joint.grip_end.unwrap() - 0.005).abs() < 1e-9,
            "{:?}",
            joint.grip_end
        );
        assert!((joint.grip().unwrap() - (0.005 - cb)).abs() < 1e-9);
        assert!(
            (joint.thread_end.unwrap() - 0.011).abs() < 1e-9,
            "blind: 5 + 6 mm, {:?}",
            joint.thread_end
        );
        assert!((joint.thread_len.unwrap() - 0.006).abs() < 1e-9);
        let t = joint.thread.as_ref().unwrap();
        assert_eq!((t.designation.as_str(), t.from), ("M3x0.5-6H", "thread"));
        assert!((t.major - 0.003).abs() < 1e-12 && (t.pitch - 0.0005).abs() < 1e-12);
    }

    #[test]
    fn the_free_reach_stops_at_the_blind_threads_end_or_at_material() {
        let (_dir, mut s) = stacked();
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        let joint = &j.joints[0];
        let seat = joint.seat.unwrap();
        assert!(
            (joint.free.unwrap() - (0.011 - seat)).abs() < 1e-9,
            "{:?}",
            joint.free
        );
        assert!(!joint.uncertain);
        // Through holes both, and a block 3 mm under the base: the block stops it.
        let (_d2, mut s) = fresh();
        plate(&mut s, "a", [20.0, 20.0, 5.0], [10.0, 10.0], "DIA 3.4 THRU");
        plate(
            &mut s,
            "b",
            [20.0, 20.0, 5.0],
            [10.0, 10.0],
            "M3x0.5-6H THRU",
        );
        call(&mut s, "part.create", json!({"part": "block"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "block", "type": "box", "id": "k",
                   "params": {"x": 20, "y": 20, "z": 4}}),
        )
        .unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
        place(&mut s, "k", "block", [0.0, 0.0, -7.0], true);
        place(&mut s, "y", "b", [0.0, 0.0, 0.0], false);
        place(&mut s, "x", "a", [0.0, 0.0, 5.0], false);
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        let joint = &j.joints[0];
        assert_eq!(joint.thread_end, None, "a through thread doesn't limit");
        assert!(
            (joint.free.unwrap() - 0.013).abs() < 1e-9,
            "10 mm of plates and a 3 mm gap: {:?}",
            joint.free
        );
    }

    #[test]
    fn lengths_engage_one_diameter_and_stop_short_of_the_reach() {
        let (_dir, mut s) = stacked();
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        let joint = &j.joints[0];
        let l = joint.lengths.as_ref().unwrap();
        let grip = joint.grip().unwrap();
        assert!(
            (l.min - (grip + 0.003)).abs() < 1e-9,
            "1.0 × D into the thread"
        );
        assert!((l.max.unwrap() - joint.free.unwrap()).abs() < 1e-12);
        assert!(!l.plus_nut);
        // 1.5 × D asks for 4.5 mm.
        let o = Options::new(Some(1.5), None).unwrap();
        let j = joints(&mut s, &frame(), None, o).unwrap();
        assert!((j.joints[0].lengths.as_ref().unwrap().min - (grip + 0.0045)).abs() < 1e-9);
        assert!(Options::new(Some(0.0), None).is_err());
    }

    #[test]
    fn fasteners_list_answers_each_joint_and_caches_it() {
        let (_dir, mut s) = stacked();
        let v = call(&mut s, "fasteners.list", json!({"part": "frame"})).unwrap();
        assert_eq!(v["count"], 1, "{v}");
        let j = &v["joints"][0];
        assert_eq!(j["id"], "frame/t/top/h/a");
        assert_eq!(j["members"][0]["role"], "head");
        assert_eq!(j["members"][1]["occurrence"], "frame/b");
        assert_eq!(j["thread"]["designation"], "M3x0.5-6H");
        assert_eq!(j["lengths"]["source"], "common_practice");
        assert_eq!(j["lengths"]["note"], ryu_standards::common_practice::NOTE);
        assert_eq!(j["fasteners"], json!([]));
        assert_eq!(v.get("lone"), None, "only with holes");
        let again = call(&mut s, "fasteners.list", json!({"part": "frame"})).unwrap();
        assert_eq!(v, again);
        assert!(s.store().joints.contains_key(&frame()));
        let e = call(&mut s, "fasteners.list", json!({"part": "top"})).unwrap_err();
        assert_eq!(e.code, Code::WrongPartKind);
        let e = call(
            &mut s,
            "fasteners.list",
            json!({"part": "frame", "protrusion": 0}),
        )
        .unwrap_err();
        assert_eq!(e.details["param"], "protrusion");
    }

    #[test]
    fn a_joint_without_a_screw_runs_along_its_heads_axis() {
        let (_dir, mut s) = stacked();
        // The top plate 0.3 mm over: the joint's origin is on its hole's
        // axis, not the base's.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "t", "placement": {"origin": [0.3, 0.0, 10.0]}}),
        )
        .unwrap();
        let j = joints(&mut s, &frame(), None, Options::default()).unwrap();
        let o = j.joints[0].origin;
        assert!(
            (o - Point3::new(0.0103, 0.010, 0.015)).length() < 1e-12,
            "{o:?}"
        );
    }
}
