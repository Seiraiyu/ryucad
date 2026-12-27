//! Solving sketch features with `ryusketch`, and reporting what the solve
//! found in the sketch's own IDs.
//!
//! A sketch's stored positions are *current* when every constraint holds
//! at them, its dimensions evaluated as they are now: the solver then
//! returns them with the very same bits, and rebuild uses them as stored.
//! Otherwise the sketch is *stale*: rebuild uses positions solved in
//! memory from the stored ones and warns `sketch_stale`.

use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::doc::project::{ImportFile, Part};
use crate::doc::reference::Reference;
use crate::doc::sketch::{
    ConstraintType, DEFAULT_FONT, ENTITY_FIELDS, Entity, FontRef, Geometry, Index, OnFace, Plane,
    Sketch, Text, TextAlign, TextVAlign, clean, constraint_fault, constraint_from_json,
    entity_fault, no_entity, si,
};
use crate::doc::sweep::RevolveAxis;
use crate::error::{Code, Error, Result};
use crate::expr::Env;
use crate::rebuild::{Results, placement};
use crate::session::Session;
use crate::units::{Field, Quantity, Unit};
use ryukei::geom::{Point3, Rigid};
use ryusketch::{Coord, State};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What a solve found, in the sketch's IDs.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub converged: bool,
    pub state: State,
    pub dof: usize,
    /// Entities that can still move, and the coordinates that can.
    pub free: Vec<(Id, Vec<Coord>)>,
    pub redundant: Vec<Vec<Id>>,
    pub conflicting: Vec<Vec<Id>>,
    /// Closed loops of profile curves: each curve, and whether it is
    /// walked from its end to its start.
    pub loops: Vec<Vec<(Id, bool)>>,
    /// Curves that join but don't close, and the points where they stop.
    pub open: Vec<(Vec<Id>, Vec<Id>)>,
    /// Each open chain walked end to end (curve and whether it is walked
    /// backwards), or the points where it branches: `open`'s order.
    pub paths: Vec<ChainWalk>,
}

/// An open chain walked end to end (each curve and whether it is walked
/// backwards), or the points where it branches.
pub type ChainWalk = std::result::Result<Vec<(Id, bool)>, Vec<Id>>;

impl Report {
    fn new(r: &ryusketch::Report, index: &Index) -> Report {
        let e = |i: &u32| index.entities[*i as usize].clone();
        let c = |set: &Vec<u32>| -> Vec<Id> {
            let mut ids: Vec<Id> = set
                .iter()
                .map(|i| index.constraints[*i as usize].clone())
                .collect();
            ids.sort();
            ids
        };
        Report {
            converged: r.converged,
            state: r.state,
            dof: r.dof,
            free: r
                .free
                .iter()
                .map(|f| (e(&f.entity), f.moves.clone()))
                .collect(),
            redundant: r.redundant.iter().map(c).collect(),
            conflicting: r.conflicting.iter().map(c).collect(),
            loops: r
                .loops
                .iter()
                .map(|l| {
                    l.segments
                        .iter()
                        .map(|s| (e(&s.entity), s.reversed))
                        .collect()
                })
                .collect(),
            open: r
                .open
                .iter()
                .map(|ch| {
                    (
                        ch.entities.iter().map(e).collect(),
                        ch.ends.iter().map(e).collect(),
                    )
                })
                .collect(),
            paths: r
                .paths
                .iter()
                .map(|p| match p {
                    Ok(w) => Ok(w.iter().map(|s| (e(&s.entity), s.reversed)).collect()),
                    Err(points) => Err(points.iter().map(e).collect()),
                })
                .collect(),
        }
    }

    pub fn state_str(&self) -> &'static str {
        match self.state {
            State::Under => "under",
            State::Well => "well",
            State::Over => "over",
        }
    }

    pub fn to_json(&self) -> Value {
        let coord = |c: &Coord| match c {
            Coord::X => "x",
            Coord::Y => "y",
            Coord::R => "r",
        };
        json!({
            "converged": self.converged,
            "state": self.state_str(),
            "dof": self.dof,
            "free": self.free.iter().map(|(id, m)| {
                json!({"entity": id, "moves": m.iter().map(coord).collect::<Vec<_>>()})
            }).collect::<Vec<_>>(),
            "redundant": self.redundant,
            "conflicting": self.conflicting,
            "loops": self.loops.iter().map(|l| {
                json!({"entities": l.iter().map(|(id, _)| id).collect::<Vec<_>>(),
                       "reversed": l.iter().map(|(_, r)| r).collect::<Vec<_>>()})
            }).collect::<Vec<_>>(),
            "open": self.open.iter().map(|(entities, ends)| {
                json!({"entities": entities, "ends": ends})
            }).collect::<Vec<_>>(),
        })
    }
}

/// A sketch with its positions solved.
#[derive(Clone, Debug, PartialEq)]
pub struct Solved {
    /// The sketch at its solved positions.
    pub sketch: Sketch,
    pub report: Report,
    /// Whether the stored positions didn't hold, so these were solved in
    /// memory.
    pub stale: bool,
    /// The sketch's frame: its plane's placement.
    pub frame: Rigid,
    /// BLAKE3 of the solved positions, frame and report.
    pub hash: String,
    /// Its texts laid out at their anchors (plan 55.B), by ID: empty until
    /// [`Solved::with_texts`] lays them out with the part's fonts.
    pub texts: BTreeMap<Id, std::sync::Arc<crate::text::Placed>>,
}

impl Solved {
    /// The solved sketch with every text laid out at its anchor in
    /// `fonts` (the part's), and hashed with them. A font or glyph fault
    /// fails the sketch, naming it.
    pub fn with_texts(
        mut self,
        part: &Id,
        sketch: &Id,
        fonts: &BTreeMap<String, crate::doc::project::ImportFile>,
    ) -> Result<Solved> {
        if !self.sketch.has_text() {
            return Ok(self);
        }
        self.texts = crate::text::place_all(part, sketch, &self.sketch, fonts)?;
        self.hash = hash(&self.sketch, &self.frame, &self.report, &self.texts);
        Ok(self)
    }
}

/// A sketch file as the solver takes it, and the solver's positions taken
/// back. This is ryucad's half of a sketch. ryucad-doc leaves it out, so
/// readers of projects build without the solver (ryucad 48).
pub trait Bridge {
    /// The sketch as the solver takes it, with the IDs it uses. Texts
    /// aren't solver geometry: the bridge checks them as the file does
    /// ([`Sketch::on_text`], [`Sketch::check_texts`]) and leaves them out.
    fn solver(&self) -> Result<(ryusketch::Sketch, Index)>;

    /// [`Bridge::solver`], with the points and circles in `fixed` held
    /// where they are.
    fn solver_fixing(&self, fixed: &BTreeSet<&Id>) -> Result<(ryusketch::Sketch, Index)>;

    /// Takes solved positions and radii from the solver's sketch, as clean
    /// values.
    fn take_positions(&mut self, solved: &ryusketch::Sketch, index: &Index);
}

impl Bridge for Sketch {
    fn solver(&self) -> Result<(ryusketch::Sketch, Index)> {
        self.solver_fixing(&BTreeSet::new())
    }

    fn solver_fixing(&self, fixed: &BTreeSet<&Id>) -> Result<(ryusketch::Sketch, Index)> {
        let index = Index::of(self);
        let mut out = ryusketch::Sketch::default();
        let find = |id: &Id, at: String| index.entity(id).ok_or_else(|| no_entity(id, at));
        for (i, (id, e)) in self.entities.iter().enumerate() {
            let at = |f: &str| format!("/entities/{id}/{f}");
            let construction = e.construction;
            let solver = match &e.geometry {
                Geometry::Point { m } => ryusketch::Entity::Point {
                    at: *m,
                    fixed: fixed.contains(id),
                },
                Geometry::Line { start, end } => ryusketch::Entity::Line {
                    a: find(start, at("start"))?,
                    b: find(end, at("end"))?,
                    construction,
                },
                Geometry::Arc { center, start, end } => ryusketch::Entity::Arc {
                    center: find(center, at("center"))?,
                    start: find(start, at("start"))?,
                    end: find(end, at("end"))?,
                    construction,
                },
                Geometry::Circle { center, r_m } => ryusketch::Entity::Circle {
                    center: find(center, at("center"))?,
                    r: *r_m,
                    fixed: fixed.contains(id),
                    construction,
                },
                Geometry::Text(t) => {
                    // Not solver geometry: only its anchor is (ryucad 55.B).
                    find(&t.at, at("at"))?;
                    continue;
                }
            };
            out.entities.insert(i as u32, solver);
        }
        for (i, (id, c)) in self.constraints.iter().enumerate() {
            let e: Vec<u32> = c
                .entities
                .iter()
                .zip(ENTITY_FIELDS)
                .map(|(e, f)| {
                    let i = find(e, format!("/constraints/{id}/{f}"))?;
                    self.on_text(id, e, f)?;
                    Ok(i)
                })
                .collect::<Result<_>>()?;
            let v = c.value.as_ref().map_or(0.0, si);
            use ConstraintType as T;
            use ryusketch::Constraint as S;
            let solver = match c.ty {
                T::Coincident => S::Coincident(e[0], e[1]),
                T::Horizontal => S::Horizontal(e[0]),
                T::Vertical => S::Vertical(e[0]),
                T::Parallel => S::Parallel(e[0], e[1]),
                T::Perpendicular => S::Perpendicular(e[0], e[1]),
                T::Tangent => S::Tangent(e[0], e[1]),
                T::Equal => S::Equal(e[0], e[1]),
                T::Symmetric => S::Symmetric(e[0], e[1], e[2]),
                T::Midpoint => S::Midpoint(e[0], e[1]),
                T::On => S::On(e[0], e[1]),
                T::Concentric => S::Concentric(e[0], e[1]),
                T::Fix => S::Fix(e[0]),
                T::Distance => S::Distance(e[0], e[1], v),
                T::DistanceX => S::DistanceX(e[0], e[1], v),
                T::DistanceY => S::DistanceY(e[0], e[1], v),
                T::Length => S::Length(e[0], v),
                T::Angle => S::Angle(e[0], e[1], v),
                T::Radius => S::Radius(e[0], v),
                T::Diameter => S::Diameter(e[0], v),
            };
            out.constraints.insert(i as u32, solver);
        }
        out.validate().map_err(|e| solver_fault(&index, e))?;
        // What the solver never sees, in the file check's place: last.
        self.check_texts()?;
        Ok((out, index))
    }

    fn take_positions(&mut self, solved: &ryusketch::Sketch, index: &Index) {
        for (i, id) in index.entities.iter().enumerate() {
            let e = self.entities.get_mut(id).expect("indexed");
            let Some(solved_e) = solved.entities.get(&(i as u32)) else {
                continue; // a text: no solver entity
            };
            match (&mut e.geometry, solved_e) {
                (Geometry::Point { m }, ryusketch::Entity::Point { at, .. }) => {
                    *m = at.map(clean);
                }
                (Geometry::Circle { r_m, .. }, ryusketch::Entity::Circle { r, .. }) => {
                    *r_m = clean(*r);
                }
                _ => {}
            }
        }
    }
}

/// A solver's validation fault, in the file's terms.
fn solver_fault(index: &Index, e: ryusketch::SketchError) -> Error {
    match e {
        ryusketch::SketchError::BadEntity { entity, why } => {
            entity_fault(&index.entities[entity as usize], why)
        }
        ryusketch::SketchError::BadConstraint { constraint, why } => {
            constraint_fault(&index.constraints[constraint as usize], why)
        }
    }
}

/// Solves a sketch from its stored positions, whether or not every
/// constraint can be made to hold: the sketch at the solution, and the
/// report.
pub fn solve_any(id: &Id, s: &Sketch, ctx: &Context) -> Result<(Sketch, Report)> {
    let (sketch, solver, index) = projected(s, ctx)?;
    let solved = ryusketch::solve(&solver)
        .map_err(|e| Error::new(Code::Internal, format!("sketch {id}: {e}")).with("feature", id))?;
    let mut sketch = sketch;
    sketch.take_positions(&solved.sketch, &index);
    Ok((sketch, Report::new(&solved.report, &index)))
}

/// The sketch with what `ctx` projects put in place, and the solver's
/// sketch with those entities fixed.
fn projected(s: &Sketch, ctx: &Context) -> Result<(Sketch, ryusketch::Sketch, Index)> {
    let mut sketch = s.clone();
    for (id, p) in &ctx.projected {
        match (sketch.entities.get_mut(id).map(|e| &mut e.geometry), p) {
            (Some(Geometry::Point { m }), Projected::At(at)) => *m = *at,
            (Some(Geometry::Circle { r_m, .. }), Projected::Radius(r)) => *r_m = clean(*r),
            _ => unreachable!("projections fix points and circles of the sketch"),
        }
    }
    let fixed = ctx.projected.keys().collect();
    let (solver, index) = sketch.solver_fixing(&fixed)?;
    Ok((sketch, solver, index))
}

/// Solves an edited sketch. What was moved is first held where it was put,
/// so it stays there if everything else can follow; the solve from there
/// gives the sketch's own report.
pub fn solve_edited(id: &Id, s: &Sketch, moved: &[Id], ctx: &Context) -> Result<(Sketch, Report)> {
    let mut start = s.clone();
    if !moved.is_empty() {
        let (_, mut solver, index) = projected(s, ctx)?;
        let first = solver.constraints.len() as u32;
        for (c, m) in (first..).zip(moved) {
            let e = index.entity(m).expect("moved entities exist");
            solver.constraints.insert(c, ryusketch::Constraint::Fix(e));
        }
        if let Ok(held) = ryusketch::solve(&solver)
            && held.report.converged
        {
            start.take_positions(&held.sketch, &index);
        }
    }
    solve_any(id, &start, ctx)
}

/// `sketch_unsolved` for a sketch whose constraints can't all hold.
fn unsolved(id: &Id, report: &Report) -> Error {
    Error::new(
        Code::SketchUnsolved,
        format!("sketch {id}: its constraints can't all be made to hold"),
    )
    .with("feature", id)
    .with("report", report.to_json())
}

/// A sketch whose constraints are redundant or in conflict (#1665): the
/// message names the first redundant set (else the first conflicting
/// one) and the constraint to drop, the one of the set this edit added
/// last (`added`, in order), else the set's last; `hint` says the same.
fn overconstrained(id: &Id, report: &Report, added: &[Id]) -> Error {
    let (set, says) = match (report.redundant.first(), report.conflicting.first()) {
        (Some(s), _) => (s, "say the same thing"),
        (None, Some(s)) => (s, "can't all hold"),
        (None, None) => {
            return Error::new(
                Code::SketchOverconstrained,
                format!("sketch {id}: some constraints are redundant or in conflict"),
            )
            .with("feature", id)
            .with("report", report.to_json());
        }
    };
    let drop = added
        .iter()
        .rev()
        .find(|a| set.contains(a))
        .or_else(|| set.last())
        .expect("a set has members");
    let names: Vec<&str> = set.iter().map(Id::as_str).collect();
    let why = if added.contains(drop) {
        "the last of them this edit adds"
    } else {
        "the last of them"
    };
    Error::new(
        Code::SketchOverconstrained,
        format!(
            "sketch {id}: constraints {} {says}; remove {drop}, {why}",
            names.join(", ")
        ),
    )
    .with("feature", id)
    .with("report", report.to_json())
    .with(
        "hint",
        format!(
            "leave out {drop} (on a written sketch, {{\"op\": \"remove\", \"id\": \"{drop}\"}}): \
             the rest of the set already holds what it says"
        ),
    )
}

/// What a sketch reads from outside itself: the frame of its plane, and
/// where its projected entities go.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    pub frame: Rigid,
    /// The points and circles projections fix, by ID.
    pub projected: BTreeMap<Id, Projected>,
}

/// What a projection fixes: a point's position, in the sketch's frame, or
/// a circle's radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projected {
    At([f64; 2]),
    Radius(f64),
}

impl Context {
    /// The context of a sketch that reads no other feature: on an origin
    /// plane or a placement. `None` for one that does, whose context comes
    /// from the features before it ([`context`]).
    pub fn standalone(s: &Sketch) -> Option<Result<Context>> {
        if !s.references().is_empty() || !s.geometry().is_empty() {
            return None;
        }
        // The unit only writes a zero origin; it doesn't change the frame.
        let p = s.plane.placement(Unit::M)?;
        Some(placement(&p).map(|frame| Context {
            frame,
            projected: BTreeMap::new(),
        }))
    }
}

/// The context of sketch `id` from the results of the features before it;
/// `order` is the part's list as it is, or as a write would leave it.
pub fn context(
    part: &Part,
    order: &[Id],
    id: &Id,
    s: &Sketch,
    results: &dyn Results,
) -> Result<Context> {
    if let Some(c) = Context::standalone(s) {
        return c;
    }
    let at = crate::geometry::At {
        part,
        order,
        owner: id,
        results,
    };
    let frame = match &s.plane {
        Plane::Face(on) => face_frame(part, order, id, on, results)?,
        // A datum plane's frame, or another sketch's, as it has it.
        Plane::Datum(g) => {
            let p = crate::geometry::one(&at, "plane", g, crate::geometry::Want::Plane)?.plane();
            Rigid::from_frame(&p.frame)
        }
        p => placement(&p.placement(Unit::M).expect("not on a face"))?,
    };
    let mut projected = BTreeMap::new();
    for (eid, e) in &s.entities {
        if let Some(g) = &e.projected {
            // A datum point, or any point but a vertex, is a fixed point.
            let Some(r) = g.reference() else {
                let role = format!("entities.{eid}");
                let p = crate::geometry::one(&at, &role, g, crate::geometry::Want::Point)?.point();
                if !matches!(e.geometry, Geometry::Point { .. }) {
                    return Err(Error::new(
                        Code::ProjectionUnsupported,
                        format!(
                            "sketch {id}: {eid} projects {}, a point: only a point entity takes one",
                            g.text(&part.id)
                        ),
                    )
                    .with("feature", id)
                    .with("role", role)
                    .with("reference", g.text(&part.id)));
                }
                let q = frame.inverse().apply_point(p);
                // A point entity is fixed by its own projection alone.
                projected.insert(eid.clone(), Projected::At([clean(q.x), clean(q.y)]));
                continue;
            };
            let at = Projection {
                part,
                order,
                sketch: id,
                entity: eid,
                r,
                frame: &frame,
            };
            at.project(e, results, &mut projected)?;
        }
    }
    Ok(Context { frame, projected })
}

/// One projected entity of a sketch, and where it sits.
struct Projection<'a> {
    part: &'a Part,
    order: &'a [Id],
    sketch: &'a Id,
    entity: &'a Id,
    r: &'a Reference,
    frame: &'a Rigid,
}

impl Projection<'_> {
    fn role(&self) -> String {
        format!("entities.{}", self.entity)
    }

    fn fail(&self, code: Code, msg: &str) -> Error {
        let text = self.r.text(&self.part.id);
        Error::new(
            code,
            format!(
                "sketch {}: {} projects {text}, which {msg}",
                self.sketch, self.entity
            ),
        )
        .with("feature", self.sketch)
        .with("role", self.role())
        .with("reference", text)
    }

    /// A point of the model in the sketch's plane.
    fn flat(&self, p: Point3) -> [f64; 2] {
        let q = self.frame.inverse().apply_point(p);
        [clean(q.x), clean(q.y)]
    }

    /// Fixes `id` at `p`. A point fixed twice must be fixed in one place.
    fn put(&self, out: &mut BTreeMap<Id, Projected>, id: &Id, p: Projected) -> Result<()> {
        match (out.get(id), p) {
            (Some(Projected::At(a)), Projected::At(b))
                if ryukei::math::hypot(a[0] - b[0], a[1] - b[1])
                    > ryukei::tol::LINEAR_RESOLUTION =>
            {
                Err(self.fail(
                    Code::ProjectionUnsupported,
                    &format!("puts {id} somewhere another projection doesn't"),
                ))
            }
            (Some(_), _) => Ok(()),
            (None, p) => {
                out.insert(id.clone(), p);
                Ok(())
            }
        }
    }

    /// Where the entity's projection fixes its points and radius.
    fn project(
        &self,
        e: &Entity,
        results: &dyn Results,
        out: &mut BTreeMap<Id, Projected>,
    ) -> Result<()> {
        use crate::reference::{Follow, kind, resolve, wrong_kind};
        use ryukei::geom::{Curve, Vector3};
        use ryukei::topo::EntityId;
        let role = self.role();
        // A projection takes the edge's extent, not only its line.
        let (b, found) = resolve(
            self.part,
            self.order,
            self.sketch,
            &role,
            Follow::One,
            self.r,
            results,
        )?;
        let body = &b.body;
        let wrong =
            |what: &str, want: &str| wrong_kind(self.part, self.sketch, &role, self.r, what, want);
        let want = match e.geometry {
            Geometry::Point { .. } => "a vertex",
            Geometry::Line { .. } => "a straight edge",
            Geometry::Arc { .. } => "an arc of a circle",
            Geometry::Circle { .. } => "a whole circle",
            Geometry::Text(_) => unreachable!("validated: a text isn't projected"),
        };
        let vertex = |v| body.vertex(v).expect("a live vertex").point;
        match (&e.geometry, found) {
            (Geometry::Point { .. }, EntityId::Vertex(v)) => {
                self.put(out, self.entity, Projected::At(self.flat(vertex(v))))
            }
            (Geometry::Line { start, end }, EntityId::Edge(x)) => {
                let edge = body.edge(x).expect("a live edge");
                match body.curve(edge.curve) {
                    Some(Curve::Line(_)) => {}
                    Some(Curve::Circle(_)) => return Err(wrong("circular edge", want)),
                    _ => {
                        return Err(self.fail(
                            Code::ProjectionUnsupported,
                            "is neither straight nor a circle",
                        ));
                    }
                }
                let (a, z) = (self.flat(vertex(edge.start)), self.flat(vertex(edge.end)));
                if ryukei::math::hypot(z[0] - a[0], z[1] - a[1]) <= ryukei::tol::LINEAR_RESOLUTION {
                    return Err(self.fail(
                        Code::ProjectionUnsupported,
                        "runs along the sketch's normal",
                    ));
                }
                self.put(out, start, Projected::At(a))?;
                self.put(out, end, Projected::At(z))
            }
            (Geometry::Arc { center, .. } | Geometry::Circle { center, .. }, EntityId::Edge(x)) => {
                let edge = body.edge(x).expect("a live edge");
                let c = match body.curve(edge.curve) {
                    Some(Curve::Circle(c)) => c,
                    Some(Curve::Line(_)) => return Err(wrong("straight edge", want)),
                    _ => {
                        return Err(self.fail(
                            Code::ProjectionUnsupported,
                            "is neither straight nor a circle",
                        ));
                    }
                };
                let n = self.frame.apply_vector(Vector3::new(0.0, 0.0, 1.0));
                let axis = c.frame().z().get();
                if axis.cross(n).length() > ryukei::tol::ANGULAR_RESOLUTION {
                    return Err(self.fail(
                        Code::ProjectionUnsupported,
                        "is a circle not parallel to the sketch",
                    ));
                }
                let closed = edge.start == edge.end;
                self.put(out, center, Projected::At(self.flat(c.frame().origin())))?;
                match &e.geometry {
                    Geometry::Circle { .. } if closed => {
                        self.put(out, self.entity, Projected::Radius(c.radius()))
                    }
                    Geometry::Arc { start, end, .. } if !closed => {
                        // Counterclockwise in the sketch: along the edge
                        // when the circle turns the sketch's way.
                        let (a, z) = (vertex(edge.start), vertex(edge.end));
                        let (a, z) = if axis.dot(n) > 0.0 { (a, z) } else { (z, a) };
                        self.put(out, start, Projected::At(self.flat(a)))?;
                        self.put(out, end, Projected::At(self.flat(z)))
                    }
                    _ if closed => Err(wrong("whole circle", want)),
                    _ => Err(wrong("arc of a circle", want)),
                }
            }
            (_, found) => Err(wrong(kind(found), want)),
        }
    }
}

/// Each listed feature that reads an entity of sketch `sketch` by
/// `{feature, entity}`, with the entity, in list order.
pub fn readers_of_entities(part: &Part, sketch: &Id) -> Vec<(Id, Id)> {
    let mut out = Vec::new();
    for f in part.order() {
        let Some(Ok(x)) = part.features.get(f) else {
            continue;
        };
        for (_, g) in x.geometry() {
            if let crate::doc::geometry::GeomRef::Sketch { feature, entity } = g
                && feature == sketch
                && !out.contains(&(f.clone(), entity.clone()))
            {
                out.push((f.clone(), entity.clone()));
            }
        }
    }
    out
}

/// The context of sketch `id` of `part` from the part's current rebuild.
pub fn context_now(session: &mut Session, part: &Id, id: &Id, s: &Sketch) -> Result<Context> {
    if let Some(c) = Context::standalone(s) {
        return c;
    }
    let p = session.project().part(part)?.clone();
    let results = session.rebuilt(part)?;
    let c = context(&p, p.order(), id, s, results);
    c.map_err(|e| session.explain(part, e))
}

/// The frame of a sketch on a face: the face's outward normal, the part
/// origin (or a vertex) projected onto its plane, and `x` along the
/// part's `x` (or `y`, if `x` is along the normal) or a straight edge,
/// projected onto the plane.
pub(crate) fn face_frame(
    part: &Part,
    order: &[Id],
    id: &Id,
    on: &OnFace,
    results: &dyn Results,
) -> Result<Rigid> {
    use crate::geometry::{At, Want, one};
    use crate::reference::{Follow, plane, resolve};
    use ryukei::geom::{Frame, Point3, Vector3};
    let found = resolve(part, order, id, "plane", Follow::Carrier, &on.face, results)?;
    let (p0, n) = plane(part, id, "plane", &on.face, found)?;
    let at = At {
        part,
        order,
        owner: id,
        results,
    };
    let onto = |q: Point3| q - n * (q - p0).dot(n);
    let origin = match &on.origin {
        Some(r) => onto(one(&at, "origin", r, Want::Point)?.point()),
        // The centre of the face's tight box, as query terms read it.
        None if on.centre => {
            let (built, entity) = found;
            let ryukei::topo::EntityId::Face(f) = entity else {
                unreachable!("plane takes faces only")
            };
            let b = crate::inspect::face_extent(&built.body, f);
            onto(b.min().lerp(b.max(), 0.5))
        }
        None => onto(Point3::new(0.0, 0.0, 0.0)),
    };
    let hint = match &on.x {
        Some(r) => {
            let l = one(&at, "x", r, Want::Axis)?.axis();
            let d = l.to - l.origin;
            let d = d - n * d.dot(n);
            if Frame::new(origin, n, d).is_err() {
                return Err(Error::new(
                    Code::ReferenceWrongKind,
                    format!(
                        "{id}: its x {} runs along the face's normal",
                        r.text(&part.id)
                    ),
                )
                .with("feature", id)
                .with("role", "x")
                .with("reference", r.text(&part.id)));
            }
            d
        }
        None => {
            let x = Vector3::new(1.0, 0.0, 0.0);
            if Frame::new(origin, n, x).is_ok() {
                x
            } else {
                Vector3::new(0.0, 1.0, 0.0)
            }
        }
    };
    let frame = Frame::new(origin, n, hint).map_err(|e| {
        Error::new(
            Code::InvalidPlacement,
            format!("sketch {id}: its face gives no frame"),
        )
        .with("feature", id)
        .with("kernel", format!("{e:?}"))
    })?;
    Ok(Rigid::from_frame(&frame))
}

/// Solves a sketch that reads no other feature from its stored positions.
pub fn solve(id: &Id, s: &Sketch) -> Result<Solved> {
    match Context::standalone(s) {
        Some(c) => solve_in(id, s, &c?),
        None => Err(Error::new(
            Code::Internal,
            format!("sketch {id} reads other features: solve it in its part"),
        )
        .with("feature", id)),
    }
}

/// Solves a sketch from its stored positions, in `ctx`. A sketch whose
/// constraints can't all be made to hold is `sketch_unsolved`, with the
/// report.
pub fn solve_in(id: &Id, s: &Sketch, ctx: &Context) -> Result<Solved> {
    let (sketch, report) = solve_any(id, s, ctx)?;
    if !report.converged {
        return Err(unsolved(id, &report));
    }
    let frame = ctx.frame;
    let hash = hash(&sketch, &frame, &report, &BTreeMap::new());
    Ok(Solved {
        texts: BTreeMap::new(),
        stale: sketch != *s,
        sketch,
        report,
        frame,
        hash,
    })
}

fn hash(
    s: &Sketch,
    frame: &Rigid,
    report: &Report,
    texts: &BTreeMap<Id, std::sync::Arc<crate::text::Placed>>,
) -> String {
    let mut h = blake3::Hasher::new();
    h.update(crate::doc::canonical::to_string(&s.fields()).as_bytes());
    for x in frame.rotation_matrix().iter().flatten() {
        h.update(&x.to_bits().to_le_bytes());
    }
    let o = frame.apply_point(ryukei::geom::Point3::new(0.0, 0.0, 0.0));
    for x in [o.x, o.y, o.z] {
        h.update(&x.to_bits().to_le_bytes());
    }
    h.update(report.to_json().to_string().as_bytes());
    // Each text's face and its glyphs' control points: a height that
    // reads a parameter moves no field. Nothing for a sketch without
    // text, which hashes as before.
    for (id, t) in texts {
        h.update(b"ryucad.text\0");
        h.update(id.as_str().as_bytes());
        h.update(&[0]);
        h.update(t.face.id().as_bytes());
        h.update(&[u8::from(t.construction)]);
        for g in &t.layout.glyphs {
            h.update(&(g.char_index as u64).to_le_bytes());
            for c in &g.contours {
                for run in &c.runs {
                    for piece in run.pieces() {
                        for p in piece.points() {
                            h.update(&p[0].to_bits().to_le_bytes());
                            h.update(&p[1].to_bits().to_le_bytes());
                        }
                    }
                }
            }
        }
    }
    h.finalize().to_hex()[..32].to_owned()
}

/// What `sketch.get` and `sketch.solve` say of a laid-out text: its ink
/// bounds in the sketch's frame and the model's (each box's two corners),
/// the widest line's advance, the cap height, its lines and its outlined
/// glyphs. Its `polylines` come from the drawing (`sketch_view`).
fn text_report(p: &crate::text::Placed, at: &dyn Fn([f64; 2]) -> [f64; 3]) -> Value {
    let l = &p.layout;
    let mut v = json!({"advance": l.advance(), "height": l.height, "lines": l.lines,
                       "glyphs": l.glyphs.len()});
    if let Some((lo, hi)) = l.ink_bounds() {
        v["bounds"] = json!({"sketch": [lo, hi], "model": [at(lo), at(hi)]});
    }
    v
}

/// Each report's fields onto its text's entity in `entities`.
fn report_texts(
    entities: &mut Value,
    texts: &BTreeMap<Id, std::sync::Arc<crate::text::Placed>>,
    at: &dyn Fn([f64; 2]) -> [f64; 3],
) {
    for (id, p) in texts {
        if let Value::Object(r) = text_report(p, at) {
            for (k, x) in r {
                entities[id.as_str()][k] = x;
            }
        }
    }
}

/// The warning for a sketch rebuilt from positions solved in memory.
pub fn stale_warning(id: &Id) -> Value {
    json!({
        "code": "sketch_stale",
        "feature": id,
        "message": format!(
            "sketch {id}: its stored positions don't satisfy its constraints; \
             rebuilt from positions solved in memory (run `ryucad doctor` to write them)"
        ),
    })
}

/// An entity type's prefix for generated IDs: `p3`, `l2`, `a1`, `ci4`, `t1`.
fn prefix(ty: &str) -> &'static str {
    match ty {
        "point" => "p",
        "line" => "l",
        "arc" => "a",
        "circle" => "ci",
        "text" => "t",
        t if ConstraintType::parse(t).is_ok_and(|t| t.value().is_some()) => "d",
        _ => "c",
    }
}

/// `<prefix><n>` for `n` one past the largest the sketch uses with that
/// prefix. Never a gap: a loop is anchored on its first point, so a new
/// point must not sort before the old ones.
fn fresh(s: &Sketch, prefix: &str) -> Id {
    let n = s
        .entities
        .keys()
        .chain(s.constraints.keys())
        .filter_map(|id| id.as_str().strip_prefix(prefix)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    Id::parse(&format!("{prefix}{}", n + 1), "entity").expect("a valid ID")
}

fn op_error(i: usize, field: &str, msg: String) -> Error {
    let at = if field.is_empty() {
        format!("/ops/{i}")
    } else {
        format!("/ops/{i}/{field}")
    };
    Error::new(Code::InvalidParam, msg).with("pointer", at)
}

/// A rough position, two quantities in the default unit.
fn rough(v: &Value, i: usize, unit: Unit, env: &Env) -> Result<[f64; 2]> {
    let a = v
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or_else(|| op_error(i, "at", "at is two quantities: [x, y]".into()))?;
    let q = |k: usize| {
        Quantity::from_json_in(&a[k], unit, &|n| env.get(n))
            .map(|q| clean(q.meters()))
            .map_err(|e| e.with("pointer", format!("/ops/{i}/at/{k}")))
    };
    Ok([q(0)?, q(1)?])
}

/// The ID an op names, which must exist.
fn named(s: &Sketch, o: &Map<String, Value>, i: usize) -> Result<Id> {
    let id = o
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| op_error(i, "id", "this op names an entity or constraint: id".into()))?;
    let id = Id::parse(id, "entity").map_err(|e| e.with("pointer", format!("/ops/{i}/id")))?;
    if !s.entities.contains_key(&id) && !s.constraints.contains_key(&id) {
        return Err(
            Error::new(Code::NotFound, format!("the sketch has no {id}"))
                .with("id", &id)
                .with("pointer", format!("/ops/{i}/id")),
        );
    }
    Ok(id)
}

/// Refuses fields an op doesn't take.
fn only(o: &Map<String, Value>, i: usize, fields: &[&str]) -> Result<()> {
    match o.keys().find(|k| !fields.contains(&k.as_str())) {
        None => Ok(()),
        Some(k) => {
            // The file's names for what an op takes as quantities.
            let hint = match k.as_str() {
                "r_m" if fields.contains(&"r") => "; a circle's radius is r",
                "m" if fields.contains(&"at") => "; a point's position is at",
                _ => "",
            };
            let accepts: Vec<&str> = fields.iter().copied().filter(|f| *f != "op").collect();
            Err(op_error(
                i,
                k,
                format!(
                    "this op takes no {k}{hint} (it takes {})",
                    accepts.join(", ")
                ),
            )
            .with("accepts", accepts))
        }
    }
}

/// What a batch of edits did besides changing the sketch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    /// The IDs `add` ops gave or were given, in order.
    pub added: Vec<Id>,
    /// What `move` ops put somewhere.
    pub moved: Vec<Id>,
}

/// Applies a batch of edits to a sketch of `part`, in order. `fonts` are
/// the project's `fonts/` files, by path: a text naming one records its
/// BLAKE3.
pub fn apply(
    s: &mut Sketch,
    part: &Id,
    ops: &[Value],
    unit: Unit,
    env: &Env,
    fonts: &BTreeMap<String, ImportFile>,
) -> Result<Applied> {
    let mut added = Vec::new();
    let mut moved = Vec::new();
    // Every entity the sketch has held during the batch, and the op that
    // added each curve, so a point that was never there is `not_found`.
    let mut seen: BTreeSet<Id> = s.entities.keys().cloned().collect();
    let mut adds: BTreeMap<Id, usize> = BTreeMap::new();
    for (i, op) in ops.iter().enumerate() {
        let o = op.as_object().ok_or_else(|| {
            op_error(
                i,
                "",
                "an op is an object such as {\"op\": \"add\", ...}".into(),
            )
        })?;
        match o.get("op").and_then(Value::as_str) {
            Some("add") => add(s, o, i, part, unit, env, fonts, &mut added)?,
            Some("remove") => {
                only(o, i, &["op", "id"])?;
                let id = named(s, o, i)?;
                s.entities.remove(&id);
                s.constraints.remove(&id);
                s.constraints.retain(|_, c| !c.entities.contains(&id));
            }
            Some("set") => {
                only(
                    o,
                    i,
                    &[
                        "op",
                        "id",
                        "value",
                        "construction",
                        "text",
                        "font",
                        "height",
                        "width",
                        "align",
                        "valign",
                        "angle",
                        "spacing",
                        "line_spacing",
                    ],
                )?;
                let id = named(s, o, i)?;
                set(s, &id, o, i, unit, env, fonts)?;
            }
            Some("move") => {
                only(o, i, &["op", "id", "at", "r"])?;
                let id = named(s, o, i)?;
                moved.push(id.clone());
                match (
                    s.entities.get_mut(&id).map(|e| &mut e.geometry),
                    o.get("at"),
                    o.get("r"),
                ) {
                    (Some(Geometry::Point { m }), Some(at), None) => *m = rough(at, i, unit, env)?,
                    (Some(Geometry::Circle { r_m, .. }), None, Some(r)) => {
                        *r_m = Quantity::from_json_in(r, unit, &|n| env.get(n))
                            .map_err(|e| e.with("pointer", format!("/ops/{i}/r")))?
                            .meters()
                    }
                    (Some(Geometry::Text(t)), Some(at), None) => {
                        // A text moves with its anchor, held there.
                        let anchor = t.at.clone();
                        let m = rough(at, i, unit, env)?;
                        if let Some(Entity {
                            geometry: Geometry::Point { m: p },
                            ..
                        }) = s.entities.get_mut(&anchor)
                        {
                            *p = m;
                        }
                        moved.push(anchor);
                    }
                    _ => {
                        return Err(op_error(
                            i,
                            "",
                            format!(
                                "move a point or a text with at, or a circle with r; {id} is none of these"
                            ),
                        ));
                    }
                }
            }
            _ => return Err(op_error(i, "op", "op is add, remove, set or move".into())),
        }
        for id in s.entities.keys() {
            if seen.insert(id.clone()) {
                adds.insert(id.clone(), i);
            }
        }
    }
    // A curve can't outlive the points it is built on.
    for (id, e) in &s.entities {
        if let Some((field, p)) = e
            .geometry
            .points()
            .into_iter()
            .find(|(_, p)| !s.entities.contains_key(*p))
        {
            if !seen.contains(p) {
                let at = adds.get(id).map_or_else(
                    || format!("/entities/{id}/{field}"),
                    |i| format!("/ops/{i}/{field}"),
                );
                return Err(Error::new(
                    Code::NotFound,
                    format!(
                        "{id}'s {field} {p} isn't a point of the sketch; add it first, or leave a projected curve's points out"
                    ),
                )
                .with("entity", p)
                .with("pointer", at));
            }
            return Err(Error::new(
                Code::HasDependents,
                format!("{p} is gone but {id} is built on it; remove {id} too"),
            )
            .with("entity", p)
            .with("dependents", [id]));
        }
    }
    s.validate()?;
    moved.retain(|id| s.entities.contains_key(id));
    Ok(Applied { added, moved })
}

/// The point an op names in field `f`. A projected curve that leaves it
/// out gets a new one, which the projection will place.
fn point_of(
    s: &mut Sketch,
    o: &Map<String, Value>,
    (i, ty, f): (usize, &str, &str),
    projected: bool,
    added: &mut Vec<Id>,
) -> Result<Id> {
    match o.get(f) {
        Some(v) => {
            let v = v
                .as_str()
                .ok_or_else(|| op_error(i, f, format!("a {ty} needs {f}: a point's ID")))?;
            Id::parse(v, "entity").map_err(|e| e.with("pointer", format!("/ops/{i}/{f}")))
        }
        None if projected => {
            let id = fresh(s, "p");
            let geometry = Geometry::Point { m: [0.0, 0.0] };
            s.entities.insert(
                id.clone(),
                Entity {
                    geometry,
                    construction: false,
                    projected: None,
                },
            );
            added.push(id.clone());
            Ok(id)
        }
        None => Err(op_error(i, f, format!("a {ty} needs {f}: a point's ID"))),
    }
}

/// The entity types `add` takes.
const ENTITIES: [&str; 5] = ["point", "line", "arc", "circle", "text"];

/// Adds an entity or a constraint, and records what it added.
#[allow(clippy::too_many_arguments)]
fn add(
    s: &mut Sketch,
    o: &Map<String, Value>,
    i: usize,
    part: &Id,
    unit: Unit,
    env: &Env,
    fonts: &BTreeMap<String, ImportFile>,
    added: &mut Vec<Id>,
) -> Result<()> {
    let ty = o
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| op_error(i, "type", "add needs a type".into()))?;
    let id = match o.get("id") {
        Some(v) => {
            let id = v
                .as_str()
                .ok_or_else(|| op_error(i, "id", "id is a string".into()))?;
            let id =
                Id::parse(id, "entity").map_err(|e| e.with("pointer", format!("/ops/{i}/id")))?;
            if s.entities.contains_key(&id) || s.constraints.contains_key(&id) {
                return Err(
                    Error::new(Code::DuplicateId, format!("the sketch already has {id}"))
                        .with("id", &id)
                        .with("pointer", format!("/ops/{i}/id")),
                );
            }
            id
        }
        None => fresh(s, prefix(ty)),
    };
    let construction = match o.get("construction") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(op_error(
                i,
                "construction",
                "construction is true or false".into(),
            ));
        }
    };
    let projected = match o.get("projected") {
        None => None,
        Some(v) => {
            let text = v.as_str().ok_or_else(|| {
                op_error(
                    i,
                    "projected",
                    "projected is a vertex or edge: <part>/<feature>/<name>".into(),
                )
            })?;
            Some(
                crate::doc::geometry::GeomRef::parse(text, part)
                    .map_err(|e| e.with("pointer", format!("/ops/{i}/projected")))?,
            )
        }
    };
    let auto = projected.is_some();
    if ty == "text" && auto {
        return Err(op_error(
            i,
            "projected",
            "a text isn't projected; project its anchor point".into(),
        ));
    }
    let mut point = |s: &mut Sketch, f: &str| point_of(s, o, (i, ty, f), auto, added);
    let geometry = match ty {
        "point" => {
            only(o, i, &["op", "id", "type", "at", "projected"])?;
            let m = match o.get("at") {
                Some(at) => rough(at, i, unit, env)?,
                None if auto => [0.0, 0.0],
                None => return Err(op_error(i, "at", "a point needs at: [x, y]".into())),
            };
            Some(Geometry::Point { m })
        }
        "line" => {
            only(
                o,
                i,
                &[
                    "op",
                    "id",
                    "type",
                    "start",
                    "end",
                    "construction",
                    "projected",
                ],
            )?;
            Some(Geometry::Line {
                start: point(s, "start")?,
                end: point(s, "end")?,
            })
        }
        "arc" => {
            only(
                o,
                i,
                &[
                    "op",
                    "id",
                    "type",
                    "center",
                    "start",
                    "end",
                    "construction",
                    "projected",
                ],
            )?;
            Some(Geometry::Arc {
                center: point(s, "center")?,
                start: point(s, "start")?,
                end: point(s, "end")?,
            })
        }
        "circle" => {
            only(
                o,
                i,
                &[
                    "op",
                    "id",
                    "type",
                    "center",
                    "r",
                    "construction",
                    "projected",
                ],
            )?;
            let r_m = match o.get("r") {
                Some(r) => clean(
                    Quantity::from_json_in(r, unit, &|n| env.get(n))
                        .map_err(|e| e.with("pointer", format!("/ops/{i}/r")))?
                        .meters(),
                ),
                None if auto => 0.0,
                None => return Err(op_error(i, "r", "a circle needs r".into())),
            };
            Some(Geometry::Circle {
                center: point(s, "center")?,
                r_m,
            })
        }
        "text" => {
            only(
                o,
                i,
                &[
                    "op",
                    "id",
                    "type",
                    "text",
                    "font",
                    "height",
                    "width",
                    "at",
                    "align",
                    "valign",
                    "angle",
                    "spacing",
                    "line_spacing",
                    "construction",
                ],
            )?;
            let at = match o.get("at") {
                Some(Value::String(p)) => {
                    Id::parse(p, "entity").map_err(|e| e.with("pointer", format!("/ops/{i}/at")))?
                }
                Some(v) => {
                    // A position: a new point there, before the text.
                    let m = rough(v, i, unit, env)?;
                    let p = fresh(s, "p");
                    s.entities.insert(
                        p.clone(),
                        Entity {
                            geometry: Geometry::Point { m },
                            construction: false,
                            projected: None,
                        },
                    );
                    added.push(p.clone());
                    p
                }
                None => {
                    return Err(op_error(
                        i,
                        "at",
                        "a text needs at: a point's ID, or [x, y] for a new point".into(),
                    ));
                }
            };
            let mut t = Text {
                text: String::new(),
                font: FontRef::Bundled(DEFAULT_FONT.to_owned()),
                height: None,
                at,
                align: TextAlign::Start,
                valign: TextVAlign::Baseline,
                angle: None,
                spacing: None,
                line_spacing: None,
                width: None,
            };
            text_from_op(&mut t, o, i, unit, env, fonts)?;
            Some(Geometry::Text(Box::new(t)))
        }
        _ => None,
    };
    match geometry {
        Some(geometry) => {
            s.entities.insert(
                id.clone(),
                Entity {
                    geometry,
                    construction,
                    projected,
                },
            );
        }
        None => {
            if auto {
                return Err(op_error(
                    i,
                    "projected",
                    "only a point, line, arc or circle is projected".into(),
                ));
            }
            if ConstraintType::parse(ty).is_err() {
                let constraints: Vec<&str> =
                    ConstraintType::ALL.iter().map(|t| t.as_str()).collect();
                return Err(op_error(
                    i,
                    "type",
                    format!(
                        "unknown type {ty:?}: an entity ({}) or a constraint ({}); \
                         `ryucad sketch edit --help` lists their fields",
                        ENTITIES.join(", "),
                        constraints.join(", ")
                    ),
                )
                .with("entities", ENTITIES)
                .with("constraints", constraints));
            }
            let mut c = o.clone();
            c.remove("op");
            c.remove("id");
            let c = constraint_from_json(&Value::Object(c), &format!("/ops/{i}"), unit, env)?;
            s.constraints.insert(id.clone(), c);
        }
    }
    added.push(id);
    Ok(())
}

/// The text fields an op sets, onto `t`: a field given as null goes back
/// to its default (an optional quantity left out, start, baseline, the
/// default font).
fn text_from_op(
    t: &mut Text,
    o: &Map<String, Value>,
    i: usize,
    unit: Unit,
    env: &Env,
    fonts: &BTreeMap<String, ImportFile>,
) -> Result<()> {
    if let Some(v) = o.get("text") {
        t.text = v
            .as_str()
            .ok_or_else(|| op_error(i, "text", "text is a string; \\n breaks a line".into()))?
            .to_owned();
    }
    if let Some(v) = o.get("font") {
        t.font = match v {
            Value::Null => FontRef::Bundled(DEFAULT_FONT.to_owned()),
            v => font_ref(v, i, fonts)?,
        };
    }
    let length = Field::Length(unit);
    for (k, field, slot) in [
        ("height", length, &mut t.height),
        ("width", length, &mut t.width),
        ("spacing", length, &mut t.spacing),
        ("line_spacing", length, &mut t.line_spacing),
        ("angle", Field::Angle, &mut t.angle),
    ] {
        if let Some(v) = o.get(k) {
            *slot = quantity_field(v, field, i, k, env)?;
        }
    }
    if let Some(v) = o.get("align") {
        t.align = match v.as_str() {
            None if v.is_null() => TextAlign::Start,
            Some("start") => TextAlign::Start,
            Some("center") => TextAlign::Center,
            Some("end") => TextAlign::End,
            _ => return Err(op_error(i, "align", "align is start, center or end".into())),
        };
    }
    if let Some(v) = o.get("valign") {
        t.valign = match v.as_str() {
            None if v.is_null() => TextVAlign::Baseline,
            Some("baseline") => TextVAlign::Baseline,
            Some("middle") => TextVAlign::Middle,
            Some("top") => TextVAlign::Top,
            Some("bottom") => TextVAlign::Bottom,
            _ => {
                return Err(op_error(
                    i,
                    "valign",
                    "valign is baseline, middle, top or bottom".into(),
                ));
            }
        };
    }
    Ok(())
}

/// An optional quantity of a text, evaluated now (as a dimension's is):
/// null leaves it out.
fn quantity_field(
    v: &Value,
    field: Field,
    i: usize,
    k: &str,
    env: &Env,
) -> Result<Option<Quantity>> {
    if v.is_null() {
        return Ok(None);
    }
    Quantity::from_json_as(v, field, &|n| env.get(n))
        .map(Some)
        .map_err(|e| e.with("pointer", format!("/ops/{i}/{k}")))
}

/// A text's font as an op names it: a project font file `fonts/<name>`,
/// whose BLAKE3 it records, or a bundled face by ID or name (any case),
/// written by its ID. A font that can't be found is Task 9's
/// `font_missing`, so the write and the rebuild say the same thing.
fn font_ref(v: &Value, i: usize, fonts: &BTreeMap<String, ImportFile>) -> Result<FontRef> {
    let name = v.as_str().ok_or_else(|| {
        op_error(
            i,
            "font",
            "font is a bundled face's name or ID, or fonts/<file>".into(),
        )
    })?;
    let named = if name.starts_with("fonts/") {
        FontRef::File {
            path: name.to_owned(),
            blake3: fonts
                .get(name)
                .map_or_else(String::new, |f| f.blake3.clone()),
        }
    } else {
        FontRef::Bundled(name.to_owned())
    };
    match crate::text::resolve(&named, fonts) {
        Ok(crate::text::Face::Bundled(b)) => Ok(FontRef::Bundled(b.id().to_owned())),
        Ok(_) => Ok(named),
        Err(e) => Err(e.with("pointer", format!("/ops/{i}/font"))),
    }
}

fn set(
    s: &mut Sketch,
    id: &Id,
    o: &Map<String, Value>,
    i: usize,
    unit: Unit,
    env: &Env,
    fonts: &BTreeMap<String, ImportFile>,
) -> Result<()> {
    if let Some(v) = o.get("value") {
        let c = s
            .constraints
            .get_mut(id)
            .filter(|c| c.ty.value().is_some())
            .ok_or_else(|| op_error(i, "value", format!("{id} is not a dimension")))?;
        let field = match c.ty.value().expect("a dimension") {
            Field::Length(_) => Field::Length(unit),
            f => f,
        };
        c.value = Some(
            Quantity::from_json_as(v, field, &|n| env.get(n))
                .map_err(|e| e.with("pointer", format!("/ops/{i}/value")))?,
        );
    }
    if let Some(v) = o.get("construction") {
        let e = s
            .entities
            .get_mut(id)
            .filter(|e| !matches!(e.geometry, Geometry::Point { .. }))
            .ok_or_else(|| {
                op_error(
                    i,
                    "construction",
                    format!("{id} is not a line, arc, circle or text"),
                )
            })?;
        e.construction = v
            .as_bool()
            .ok_or_else(|| op_error(i, "construction", "construction is true or false".into()))?;
    }
    const TEXT: [&str; 9] = [
        "text",
        "font",
        "height",
        "width",
        "align",
        "valign",
        "angle",
        "spacing",
        "line_spacing",
    ];
    if let Some(k) = TEXT.iter().find(|k| o.contains_key(**k)) {
        let Some(Entity {
            geometry: Geometry::Text(t),
            ..
        }) = s.entities.get_mut(id)
        else {
            return Err(op_error(i, k, format!("{id} is not a text")));
        };
        text_from_op(t, o, i, unit, env, fonts)?;
    }
    if o.get("value").is_none()
        && o.get("construction").is_none()
        && !TEXT.iter().any(|k| o.contains_key(*k))
    {
        return Err(op_error(
            i,
            "",
            "set a dimension's value, a curve's or a text's construction, or a text's fields"
                .into(),
        ));
    }
    Ok(())
}

/// The sketch feature `id` of a part.
fn sketch_of(session: &Session, part: &Id, id: &Id) -> Result<Sketch> {
    let p = session.project().part(part)?;
    match crate::part::feature(p, id)? {
        Feature::Sketch(s) => Ok(s.clone()),
        f => Err(Error::new(
            Code::InvalidParam,
            format!("{id} is a {}, not a sketch", f.type_name()),
        )
        .with("feature", id)),
    }
}

/// `sketch.edit`: applies a batch of edits with one solve, and writes the
/// solved positions, or refuses the whole batch.
pub fn edit(
    session: &mut Session,
    part: &str,
    sketch: &str,
    ops: &[Value],
    expected: Option<&str>,
) -> Result<Value> {
    let (pid, fid) = (
        crate::part::part_id(part)?,
        crate::part::feature_id(sketch)?,
    );
    let unit = session.project().manifest.default_unit;
    let p = session.project().part(&pid)?;
    crate::part::check_revision(p, expected)?;
    let list = crate::part::order(p)?;
    let env = p.env.clone();
    let mut s = sketch_of(session, &pid, &fid)?;
    let fonts = session.project().fonts.clone();
    let applied = apply(&mut s, &pid, ops, unit, &env, &fonts)?;
    // What sweeps and holes name must stay.
    for f in crate::part::sweeps_of(p, &fid) {
        let names = match p.features[&f].as_ref().expect("a loaded sweep") {
            Feature::Extrude(e) => e.loops.clone(),
            Feature::Revolve(r) => match &r.axis {
                RevolveAxis::Line(l) => [r.loops.clone(), vec![l.clone()]].concat(),
                RevolveAxis::Ref(_) => r.loops.clone(),
            },
            Feature::Hole(h) => h.points.clone(),
            // A form's points (ryucad 42.B), a base flange's loops: both
            // read their sketch, and a base flange's sketch edit reached
            // the arm below before.
            Feature::Form(x) => x.points.clone(),
            Feature::BaseFlange(b) => b.loops.clone(),
            Feature::Sweep(w) => w.profile.loops.clone(),
            Feature::Planar(x) => x.profile.loops.clone(),
            // The loops of every section on this sketch.
            Feature::Loft(l) => l
                .sections
                .iter()
                .filter(|x| x.sketch() == Some(&fid))
                .flat_map(|x| x.loops.clone())
                .collect(),
            _ => unreachable!("a sweep, a planar face or a hole"),
        };
        if let Some(gone) = names.iter().find(|e| !s.entities.contains_key(*e)) {
            return Err(Error::new(
                Code::HasDependents,
                format!("{f} names {gone}; change {f} first"),
            )
            .with("entity", gone)
            .with("features", [&f]));
        }
    }
    // And what datums and other features read of it by entity.
    for (f, g) in readers_of_entities(p, &fid) {
        if !s.entities.contains_key(&g) {
            return Err(Error::new(
                Code::HasDependents,
                format!("{f} reads {fid}/{g}; change {f} first"),
            )
            .with("entity", &g)
            .with("features", [&f]));
        }
    }
    let ctx = context_now(session, &pid, &fid, &s)?;
    let (solved, report) = solve_edited(&fid, &s, &applied.moved, &ctx)?;
    if !report.converged {
        return Err(unsolved(&fid, &report));
    }
    if report.state == State::Over {
        return Err(overconstrained(&fid, &report, &applied.added));
    }
    // Each text laid out as the rebuild will, so its font's and layout's
    // faults come back from this write.
    crate::text::place_all(&pid, &fid, &solved, &fonts)?;
    // Whether the solve moved anything.
    let changed = solved != s;
    let f = Feature::Sketch(solved);
    let before = current(session, &pid)?;
    let assemblies = crate::mate::current(session, &pid)?;
    crate::save::save(session, &pid, &[(&fid, &f)], list)?;
    let sketches = keep_current(session, &pid, &before)?;
    let assemblies = crate::mate::keep_current(session, &assemblies)?;
    let revision = &session.project().part(&pid)?.revision;
    let mut v = json!({"feature": fid, "added": applied.added, "changed": changed,
                       "report": report.to_json(), "revision": revision});
    if !sketches.is_empty() {
        v["sketches"] = json!(sketches);
    }
    if !assemblies.is_empty() {
        v["assemblies"] = json!(assemblies);
    }
    Ok(v)
}

/// `sketch.solve`: the report for a sketch as it is, or with a batch of
/// edits applied, and where its entities would be. Writes nothing.
pub fn solve_request(
    session: &mut Session,
    part: &str,
    sketch: &str,
    ops: &[Value],
) -> Result<Value> {
    let (pid, fid) = (
        crate::part::part_id(part)?,
        crate::part::feature_id(sketch)?,
    );
    let unit = session.project().manifest.default_unit;
    let env = session.project().part(&pid)?.env.clone();
    let mut s = sketch_of(session, &pid, &fid)?;
    let fonts = session.project().fonts.clone();
    let applied = apply(&mut s, &pid, ops, unit, &env, &fonts)?;
    let ctx = context_now(session, &pid, &fid, &s)?;
    let (solved, report) = solve_edited(&fid, &s, &applied.moved, &ctx)?;
    let placed = crate::text::place_all(&pid, &fid, &solved, &fonts)?;
    let frame = ctx.frame;
    let at3 = |m: [f64; 2]| {
        let p = frame.apply_point(ryukei::geom::Point3::new(m[0], m[1], 0.0));
        [p.x, p.y, p.z]
    };
    let mut entities = solved.fields()["entities"].clone();
    report_texts(&mut entities, &placed, &at3);
    Ok(
        json!({"feature": fid, "added": applied.added, "changed": solved != s,
              "report": report.to_json(), "entities": entities}),
    )
}

/// `sketch.get`: the solved geometry in the sketch's frame and in model
/// space, each entity's and constraint's state, and the report; each
/// curve's polyline (arcs and circles to `quality`'s angle) and each
/// dimension's label ([`crate::sketch_view`]). A sketch that can't be
/// solved gives its best try, with the report saying so.
/// A sketch's frame in its part's frame, as `sketch get` reports it:
/// `origin` (metres, with `origin_value` in the project's unit) and the
/// unit directions `x`, `y` and `z`. `feature.add` answers it for a new
/// sketch (#1944), since on a face which way the sketch's x and y run is
/// the face's choice, not the caller's.
pub fn frame(session: &mut Session, part: &Id, id: &Id) -> Result<Value> {
    let stored = sketch_of(session, part, id)?;
    let f = context_now(session, part, id, &stored)?.frame;
    let o = f.apply_point(ryukei::geom::Point3::new(0.0, 0.0, 0.0));
    let axis = |x: f64, y: f64, z: f64| {
        let v = f.apply_vector(ryukei::geom::Vector3::new(x, y, z));
        [v.x, v.y, v.z]
    };
    let mut v = json!({"origin": [o.x, o.y, o.z], "x": axis(1.0, 0.0, 0.0),
                       "y": axis(0.0, 1.0, 0.0), "z": axis(0.0, 0.0, 1.0)});
    crate::measure::with_units(&mut v, session.project().manifest.default_unit, &["origin"]);
    Ok(v)
}

pub fn get(
    session: &mut Session,
    part: &str,
    sketch: &str,
    quality: crate::mesh::Quality,
) -> Result<Value> {
    let (pid, fid) = (
        crate::part::part_id(part)?,
        crate::part::feature_id(sketch)?,
    );
    let unit = session.project().manifest.default_unit;
    let stored = sketch_of(session, &pid, &fid)?;
    let ctx = context_now(session, &pid, &fid, &stored)?;
    let (solved, report) = solve_any(&fid, &stored, &ctx)?;
    let frame = ctx.frame;
    let at = |m: [f64; 2]| {
        let p = frame.apply_point(ryukei::geom::Point3::new(m[0], m[1], 0.0));
        [p.x, p.y, p.z]
    };
    let axis = |x: f64, y: f64, z: f64| {
        let v = frame.apply_vector(ryukei::geom::Vector3::new(x, y, z));
        [v.x, v.y, v.z]
    };
    let fonts = session.project().fonts.clone();
    let mut texts = BTreeMap::new();
    let mut faults = BTreeMap::new();
    for (id, e) in &solved.entities {
        let Geometry::Text(t) = &e.geometry else {
            continue;
        };
        let Some(Geometry::Point { m }) = solved.entities.get(&t.at).map(|p| &p.geometry) else {
            continue;
        };
        match crate::text::place(&pid, &fid, id, t, e.construction, *m, &fonts) {
            Ok(p) => {
                texts.insert(id.clone(), std::sync::Arc::new(p));
            }
            Err(e) => {
                faults.insert(id.clone(), e);
            }
        }
    }
    let view = Solved {
        texts,
        stale: solved != stored,
        hash: String::new(),
        sketch: solved,
        report,
        frame,
    };
    let (solved, report) = (&view.sketch, &view.report);
    let states = crate::sketch_view::entity_states(solved, report);
    let cstates = crate::sketch_view::constraint_states(solved, report);
    let drawing = crate::sketch_view::drawing(&view, quality.angle(), unit);
    let mut entities = solved.fields()["entities"].clone();
    for (id, e) in &solved.entities {
        let v = &mut entities[id.as_str()];
        v["state"] = json!(states[id].as_str());
        match &e.geometry {
            Geometry::Point { m } => v["at"] = json!(at(*m)),
            Geometry::Arc { center, start, .. } => {
                let m = |p: &Id| match solved.entities[p].geometry {
                    Geometry::Point { m } => m,
                    _ => unreachable!("validated"),
                };
                let (c, s) = (m(center), m(start));
                v["r_m"] = json!(ryukei::math::hypot(s[0] - c[0], s[1] - c[1]));
            }
            _ => {}
        }
    }
    for c in &drawing.curves {
        let v = &mut entities[c.entity.as_str()];
        if matches!(
            solved.entities.get(&c.entity).map(|e| &e.geometry),
            Some(Geometry::Text(_))
        ) {
            // A text is a polyline a contour, in glyph order.
            if !v["polylines"].is_array() {
                v["polylines"] = json!([]);
            }
            if let Some(a) = v["polylines"].as_array_mut() {
                a.push(json!(c.points));
            }
        } else {
            v["polyline"] = json!(c.points);
        }
    }
    report_texts(&mut entities, &view.texts, &at);
    for (id, e) in &faults {
        entities[id.as_str()]["error"] = json!({"code": e.code, "message": e.message});
    }
    let mut constraints = serde_json::Map::new();
    for (id, c) in &solved.constraints {
        let mut v = json!({"type": c.ty.as_str()});
        for (e, f) in c.entities.iter().zip(crate::doc::sketch::ENTITY_FIELDS) {
            v[f] = json!(e);
        }
        if let Some(q) = &c.value {
            v["value"] = q.report();
        }
        v["state"] = json!(cstates[id].as_str());
        constraints.insert(id.to_string(), v);
    }
    for l in &drawing.labels {
        constraints[l.constraint.as_str()]["label"] = json!({"at": l.at, "text": l.text});
    }
    let o = frame.apply_point(ryukei::geom::Point3::new(0.0, 0.0, 0.0));
    let mut v = json!({
        "feature": fid,
        "frame": {"origin": [o.x, o.y, o.z], "x": axis(1.0, 0.0, 0.0),
                  "y": axis(0.0, 1.0, 0.0), "z": axis(0.0, 0.0, 1.0)},
        "stale": view.stale,
        "report": report.to_json(),
        "quality": quality.as_str(),
        "entities": entities,
        "constraints": constraints,
        "revision": session.project().part(&pid)?.revision,
    });
    let mut fields = solved.fields();
    crate::part::reference_texts(&pid, solved, &mut fields);
    for k in ["plane", "placement", "face", "origin", "x"] {
        if let Some(x) = fields.get(k) {
            v[k] = x.clone();
        }
    }
    for (id, e) in &solved.entities {
        if e.projected.is_some() {
            v["entities"][id.as_str()]["projected"] =
                fields["entities"][id.as_str()]["projected"].clone();
        }
    }
    // Every length in the unit too (#1637): an entity's `m` gets `value`,
    // an arc's `r_m` `r`, and `at` and the frame's `origin` theirs. Drawn
    // polylines stay metres, as render's are.
    crate::measure::with_units(&mut v, unit, &["at", "origin"]);
    Ok(v)
}

/// Points in model space that show where a sketch entity is: a point, a
/// curve's points, and a circle's four quadrant points.
pub fn entity_points(solved: &Solved, id: &Id) -> Vec<[f64; 3]> {
    let s = &solved.sketch;
    let m = |p: &Id| match s.entities.get(p).map(|e| &e.geometry) {
        Some(Geometry::Point { m }) => *m,
        _ => unreachable!("validated"),
    };
    let flat: Vec<[f64; 2]> = match s.entities.get(id).map(|e| &e.geometry) {
        None => Vec::new(),
        Some(Geometry::Point { m }) => vec![*m],
        Some(Geometry::Circle { center, r_m }) => {
            let c = m(center);
            vec![
                [c[0] + r_m, c[1]],
                [c[0], c[1] + r_m],
                [c[0] - r_m, c[1]],
                [c[0], c[1] - r_m],
            ]
        }
        Some(g) => g.points().into_iter().map(|(_, p)| m(p)).collect(),
    };
    flat.into_iter()
        .map(|[x, y]| {
            let p = solved
                .frame
                .apply_point(ryukei::geom::Point3::new(x, y, 0.0));
            [p.x, p.y, p.z]
        })
        .collect()
}

/// The sketches of `part` whose stored positions are current: they
/// rebuild as stored. Of these, what a write leaves stale it writes back
/// solved ([`keep_current`]).
pub fn current(session: &mut Session, part: &Id) -> Result<BTreeSet<Id>> {
    let p = session.project().part(part)?;
    if !p
        .features
        .values()
        .any(|f| matches!(f, Ok(Feature::Sketch(_))))
    {
        return Ok(BTreeSet::new());
    }
    let r = session.rebuilt(part)?;
    Ok(r.features
        .iter()
        .filter_map(|(id, o)| {
            let s = o.as_ref().ok()?.sketch()?;
            (!s.stale).then(|| id.clone())
        })
        .collect())
}

/// After a write to `part`: writes the sketches of `before`, current until
/// then, that the write left stale, with their solved positions, in the
/// same change. One that now fails is left as it was. Each is reported:
/// `{"feature", "ok"}`, with its error when it failed.
pub fn keep_current(session: &mut Session, part: &Id, before: &BTreeSet<Id>) -> Result<Vec<Value>> {
    if before.is_empty() {
        return Ok(Vec::new());
    }
    let r = session.rebuilt(part)?;
    let mut out = Vec::new();
    let mut writes = Vec::new();
    for (id, o) in r.features.iter().filter(|(id, _)| before.contains(id)) {
        match o.as_ref().map(|o| o.sketch()) {
            Ok(Some(s)) if s.stale => {
                writes.push((id.clone(), Feature::Sketch(s.sketch.clone())));
                out.push(json!({"feature": id, "ok": true}));
            }
            Ok(_) => {}
            Err(e) => out.push(json!({"feature": id, "ok": false, "error": e})),
        }
    }
    if !writes.is_empty() {
        let list = crate::part::order(session.project().part(part)?)?;
        let refs: Vec<(&Id, &Feature)> = writes.iter().map(|(id, f)| (id, f)).collect();
        crate::save::save(session, part, &refs, list)?;
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::files::Feature;
    use crate::expr::Env;

    fn id(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    #[test]
    fn the_solver_sees_ids_in_order() {
        let s = rectangle();
        let (solver, index) = Bridge::solver(&s).unwrap();
        assert_eq!(index.entities[0].as_str(), "l1");
        assert_eq!(index.entity(&Id::parse("p1", "entity").unwrap()), Some(5));
        assert_eq!(solver.entities.len(), 9);
        assert_eq!(
            solver.constraints[&2],
            ryusketch::Constraint::Length(0, 0.02)
        );
    }

    #[test]
    fn fixed_points_are_fixed_for_the_solver() {
        let s = rectangle();
        let fixed = [Id::parse("p1", "entity").unwrap()];
        let (solver, index) = Bridge::solver_fixing(&s, &fixed.iter().collect()).unwrap();
        let p1 = index.entity(&fixed[0]).unwrap();
        assert!(matches!(
            solver.entities[&p1],
            ryusketch::Entity::Point { fixed: true, .. }
        ));
    }

    /// The file's checks (`doc::Sketch::validate`) and the solver's
    /// (`Bridge::solver`) agree on every sketch: either both accept it, or
    /// both refuse it with the same error (ryucad 48). The sketches are
    /// the rectangle with one to three seeded faults: points moved to any
    /// number, lines re-pointed at any ID (a missing one, a constraint's,
    /// a line), circles and arcs on any IDs, and constraints of every type
    /// on any IDs with any value. Between them the refusals give every
    /// reason a file can meet, so no rule goes untested.
    #[test]
    fn a_texts_generated_id_is_t() {
        assert_eq!(prefix("text"), "t");
        let mut s = rectangle();
        let t = |n: &str| Id::parse(n, "entity").unwrap();
        assert_eq!(super::fresh(&s, prefix("text")), t("t1"));
        s.entities.insert(t("t4"), s.entities[&t("p1")].clone());
        assert_eq!(super::fresh(&s, prefix("text")), t("t5"));
    }

    #[test]
    fn the_files_checks_and_the_solvers_agree() {
        use crate::doc::sketch::Entity as DocEntity;
        use ryukei_testkit::Lcg;
        let ids = [
            "l1", "l2", "l3", "l4", "l5", "p1", "p2", "p3", "p4", "k1", "c1", "p9", "t1",
        ];
        let numbers = [
            0.0,
            0.01,
            -0.01,
            499.0,
            500.0,
            501.0,
            -600.0,
            f64::NAN,
            f64::INFINITY,
        ];
        let values = [
            "0 mm", "5 mm", "-1 mm", "999 m", "1001 m", "-2000 m", "30 deg", "400 deg", "-30 deg",
        ];
        let id = |s: &str| Id::parse(s, "entity").unwrap();
        let mut g = Lcg::new(48);
        // The high bits: an LCG's low bits repeat with a short period, so
        // an even `n` would tie one draw's parity to the next's.
        let mut pick = move |n: usize| ((g.next_u64() >> 33) % n as u64) as usize;
        let env = Env::new(&BTreeMap::new());
        let (mut accepted, mut refused) = (0, 0);
        let mut reasons = BTreeSet::new();
        for _ in 0..4000 {
            let mut s = rectangle();
            for _ in 0..1 + pick(3) {
                match pick(6) {
                    0 => {
                        let p = id(["p1", "p2", "p3", "p4"][pick(4)]);
                        let m = [numbers[pick(numbers.len())], numbers[pick(numbers.len())]];
                        s.entities.get_mut(&p).unwrap().geometry = Geometry::Point { m };
                    }
                    1 => {
                        let l = id(["l1", "l2", "l3", "l4", "l5"][pick(5)]);
                        let geometry = Geometry::Line {
                            start: id(ids[pick(ids.len())]),
                            end: id(ids[pick(ids.len())]),
                        };
                        s.entities.get_mut(&l).unwrap().geometry = geometry;
                    }
                    3 => {
                        let l = id(["l1", "l2", "l3", "l4", "l5"][pick(5)]);
                        let p = id(["p1", "p2", "p3", "p4"][pick(4)]);
                        let geometry = Geometry::Line {
                            start: p.clone(),
                            end: p,
                        };
                        s.entities.get_mut(&l).unwrap().geometry = geometry;
                    }
                    2 => {
                        let geometry = if pick(2) == 0 {
                            Geometry::Circle {
                                center: id(ids[pick(ids.len())]),
                                r_m: numbers[pick(numbers.len())],
                            }
                        } else {
                            Geometry::Arc {
                                center: id(ids[pick(ids.len())]),
                                start: id(ids[pick(ids.len())]),
                                end: id(ids[pick(ids.len())]),
                            }
                        };
                        let e = DocEntity {
                            geometry,
                            construction: false,
                            projected: None,
                        };
                        s.entities.insert(id("k1"), e);
                    }
                    4 => {
                        use crate::doc::sketch::{
                            DEFAULT_FONT, FontRef, Text, TextAlign, TextVAlign,
                        };
                        let texts = ["MERRY", "", "  ", "A\u{7}B", "two\nlines"];
                        let lengths = ["7 mm", "0 mm", "-1 mm", "2000 m"];
                        let q = |s: &str| crate::units::Quantity::parse(s, Unit::Mm).unwrap();
                        let text = texts[pick(texts.len())].to_owned();
                        let height = if pick(3) == 0 {
                            None
                        } else {
                            Some(q(lengths[pick(lengths.len())]))
                        };
                        let width = if pick(3) == 0 {
                            Some(q(lengths[pick(lengths.len())]))
                        } else {
                            None
                        };
                        let at = id(ids[pick(ids.len())]);
                        let t = Text {
                            text,
                            font: FontRef::Bundled(DEFAULT_FONT.to_owned()),
                            height,
                            at,
                            align: TextAlign::Start,
                            valign: TextVAlign::Baseline,
                            angle: None,
                            spacing: None,
                            line_spacing: None,
                            width,
                        };
                        let e = DocEntity {
                            geometry: Geometry::Text(Box::new(t)),
                            construction: false,
                            projected: None,
                        };
                        s.entities.insert(id("t1"), e);
                    }
                    _ => {
                        let ty = ConstraintType::ALL[pick(ConstraintType::ALL.len())];
                        let mut v = json!({"type": ty.as_str()});
                        for f in &ENTITY_FIELDS[..ty.arity()] {
                            v[*f] = json!(ids[pick(ids.len())]);
                        }
                        if ty.value().is_some() {
                            v["value"] = json!(values[pick(values.len())]);
                        }
                        // A value of the wrong dimension is refused while
                        // reading, before either check: skip it.
                        if let Ok(c) = constraint_from_json(&v, "/constraints/c9", Unit::Mm, &env) {
                            s.constraints
                                .insert(Id::parse("c9", "constraint").unwrap(), c);
                        }
                    }
                }
            }
            let file = s.validate();
            let solver = Bridge::solver(&s).map(|_| ());
            assert_eq!(file, solver, "{s:?}");
            match file {
                Ok(()) => accepted += 1,
                Err(e) => {
                    refused += 1;
                    let why = e.message.split_once(": ").map_or("no entity", |(_, w)| w);
                    reasons.insert(why.to_owned());
                }
            }
        }
        // Every reason but a non-finite value, which no file can hold: a
        // value is an expression, and expressions are finite.
        for why in [
            "no entity",
            "refers to an entity that isn't a point",
            "uses one point twice",
            "position is not finite",
            "position is outside the size box (±500 m)",
            "radius must be finite and not negative",
            "radius is larger than the size box allows (500 m)",
            "refers to entities of the wrong kind, or missing ones",
            "a distance, length or radius can't be negative",
            "value is longer than the size box allows (1000 m)",
            "text is empty or only spaces",
            "text holds a control character other than a line break",
            "text needs a height or a width",
            "height must be positive and within the size box (1000 m)",
            "names a text; constrain its anchor point instead",
        ] {
            assert!(
                reasons.contains(why),
                "no sketch was refused for {why:?}: {reasons:?}"
            );
        }
        assert!(
            accepted > 200 && refused > 200,
            "{accepted} accepted, {refused} refused"
        );
    }

    pub(crate) fn rectangle() -> Sketch {
        let v = crate::doc::fixtures::rectangle();
        let p = [(
            "width".to_owned(),
            crate::expr::Expr::parse("20 mm").unwrap(),
        )]
        .into();
        match Feature::from_json(&v, Unit::Mm, &Env::new(&p)).unwrap() {
            Feature::Sketch(s) => s,
            _ => unreachable!(),
        }
    }

    /// A sketch on xy of `ops`' adds (points `at` in millimetres, lines,
    /// arcs and circles as `sketch.edit` adds them), no constraints,
    /// solved.
    pub(crate) fn solve_ops(ops: Value) -> Solved {
        let mut entities = Map::new();
        for op in ops.as_array().unwrap() {
            let mut e = op.clone();
            let o = e.as_object_mut().unwrap();
            o.remove("op");
            let id = o.remove("id").unwrap();
            if let Some(at) = o.remove("at").filter(|a| a.is_array()) {
                let at: Vec<f64> = at
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_f64().unwrap() / 1000.0)
                    .collect();
                o.insert("m".into(), json!(at));
            }
            // A text's anchor stays a point's ID.
            if let Some(Value::String(p)) = op.get("at") {
                o.insert("at".into(), json!(p));
            }
            entities.insert(id.as_str().unwrap().to_owned(), e);
        }
        let v = json!({"format": 2, "kind": "ryucad.feature", "type": "sketch", "plane": "xy",
                       "entities": entities, "constraints": {}});
        let Feature::Sketch(s) =
            Feature::from_json(&v, Unit::Mm, &Env::new(&BTreeMap::new())).unwrap()
        else {
            unreachable!()
        };
        solve(&id("s"), &s).unwrap()
    }

    #[test]
    fn open_chains_come_with_their_walk_in_the_sketchs_ids() {
        // An L of two lines: a1-a2-a3, the second drawn back.
        let s = solve_ops(json!([
            {"op": "add", "id": "a1", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "a2", "type": "point", "at": [10, 0]},
            {"op": "add", "id": "a3", "type": "point", "at": [10, 5]},
            {"op": "add", "id": "l1", "type": "line", "start": "a1", "end": "a2"},
            {"op": "add", "id": "l2", "type": "line", "start": "a3", "end": "a2"}
        ]));
        let walk = s.report.paths[0].as_ref().unwrap();
        let ids: Vec<(&str, bool)> = walk.iter().map(|(e, r)| (e.as_str(), *r)).collect();
        assert!(
            ids == [("l1", false), ("l2", true)] || ids == [("l2", false), ("l1", true)],
            "{ids:?}"
        );
    }

    #[test]
    fn a_curve_on_a_point_never_there_is_not_found() {
        let env = Env::new(&BTreeMap::new());
        let line = json!({"op": "add", "type": "line", "id": "l9", "start": "p1", "end": "p99"});
        let e = apply(
            &mut rectangle(),
            &id("p"),
            &[line],
            Unit::Mm,
            &env,
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
        assert_eq!(e.details["pointer"], "/ops/0/end");
        assert_eq!(e.details["entity"], "p99");
        let circle = json!({"op": "add", "type": "circle", "center": "p9", "r": "3 mm"});
        let e = apply(
            &mut rectangle(),
            &id("p"),
            &[circle],
            Unit::Mm,
            &env,
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
        assert_eq!(e.details["pointer"], "/ops/0/center");
        // A point that was there and is removed is still has_dependents,
        // and so is one an earlier op added and a later one removed.
        let remove = json!({"op": "remove", "id": "p1"});
        let e = apply(
            &mut rectangle(),
            &id("p"),
            &[remove],
            Unit::Mm,
            &env,
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::HasDependents, "{e:?}");
        let ops = [
            json!({"op": "add", "type": "point", "id": "p50", "at": [0, 0]}),
            json!({"op": "add", "type": "line", "id": "l50", "start": "p50", "end": "p1"}),
            json!({"op": "remove", "id": "p50"}),
        ];
        let e = apply(
            &mut rectangle(),
            &id("p"),
            &ops,
            Unit::Mm,
            &env,
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::HasDependents, "{e:?}");
    }

    #[test]
    fn current_positions_are_used_as_stored() {
        let s = rectangle();
        let solved = solve(&id("s"), &s).unwrap();
        assert!(!solved.stale);
        assert_eq!(solved.sketch, s);
        assert_eq!(solved.report.state, State::Under);
        assert_eq!(solved.report.loops.len(), 1);
        assert_eq!(solved.report.loops[0][0].0.as_str(), "l1");
        let v = solved.report.to_json();
        assert_eq!(v["state"], "under");
        assert_eq!(v["loops"][0]["entities"], json!(["l1", "l2", "l3", "l4"]));
        assert_eq!(solve(&id("s"), &s).unwrap().hash, solved.hash);
    }

    #[test]
    fn stale_positions_are_solved_in_memory() {
        let mut s = rectangle();
        let d1 = Id::parse("d1", "constraint").unwrap();
        s.constraints.get_mut(&d1).unwrap().value =
            Some(crate::units::Quantity::parse("15 mm", Unit::Mm).unwrap());
        let solved = solve(&id("s"), &s).unwrap();
        assert!(solved.stale);
        let at = |name: &str| {
            let e = &solved.sketch.entities[&Id::parse(name, "entity").unwrap()];
            let crate::doc::sketch::Geometry::Point { m } = e.geometry else {
                panic!()
            };
            m
        };
        let (p1, p2) = (at("p1"), at("p2"));
        let width = ryukei::math::hypot(p2[0] - p1[0], p2[1] - p1[1]);
        assert!((width - 0.015).abs() < 1e-10, "{width}");
        // Solved positions are current: solving again changes nothing.
        let again = solve(&id("s"), &solved.sketch).unwrap();
        assert!(!again.stale);
        assert_eq!(again.hash, solved.hash);
    }

    #[test]
    fn conflicts_are_unsolved() {
        let mut s = rectangle();
        let d2 = Id::parse("d2", "constraint").unwrap();
        // The diagonal can't be shorter than the width.
        s.constraints.get_mut(&d2).unwrap().value =
            Some(crate::units::Quantity::parse("5 mm", Unit::Mm).unwrap());
        let e = solve(&id("s"), &s).unwrap_err();
        assert_eq!(e.code, Code::SketchUnsolved);
        assert_eq!(e.details["report"]["converged"], false);
    }

    use crate::testing::{call, fresh};

    /// Part `p` with an empty sketch `s` on xy.
    pub(crate) fn with_sketch() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s"}),
        )
        .unwrap();
        (dir, s)
    }

    /// Ops drawing a rough 20 × 10 rectangle, held square and sized.
    pub(crate) fn rectangle_ops() -> Value {
        json!([
            {"op": "add", "type": "point", "at": [0, 0]},
            {"op": "add", "type": "point", "at": [19, 1]},
            {"op": "add", "type": "point", "at": [21, 9]},
            {"op": "add", "type": "point", "at": [1, 11]},
            {"op": "add", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "type": "line", "start": "p4", "end": "p1"},
            {"op": "add", "type": "horizontal", "a": "l1"},
            {"op": "add", "type": "horizontal", "a": "l3"},
            {"op": "add", "type": "vertical", "a": "l2"},
            {"op": "add", "type": "vertical", "a": "l4"},
            {"op": "add", "type": "fix", "a": "p1"},
            {"op": "add", "id": "width", "type": "length", "a": "l1", "value": "20 mm"},
            {"op": "add", "type": "distance", "a": "p1", "b": "l3", "value": 10}
        ])
    }

    /// A point's position in a `feature.show`, which must be within the
    /// solver's tolerance of `want`.
    fn near(show: &Value, point: &str, want: [f64; 2]) {
        let m = &show["entities"][point]["m"];
        for k in 0..2 {
            let x = m[k].as_f64().unwrap();
            assert!(
                (x - want[k]).abs() < ryusketch::SOLVE_TOL,
                "{point}: {m} != {want:?}"
            );
        }
    }

    pub(crate) fn edit(s: &mut Session, ops: Value) -> Result<Value> {
        call(
            s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": ops}),
        )
    }

    #[test]
    fn a_batch_is_applied_and_solved_at_once() {
        let (_dir, mut s) = with_sketch();
        let r = edit(&mut s, rectangle_ops()).unwrap();
        assert_eq!(
            r["added"],
            json!([
                "p1", "p2", "p3", "p4", "l1", "l2", "l3", "l4", "c1", "c2", "c3", "c4", "c5",
                "width", "d1"
            ])
        );
        assert_eq!(r["changed"], true);
        assert_eq!(r["report"]["state"], "well");
        assert_eq!(
            r["report"]["loops"][0]["entities"],
            json!(["l1", "l2", "l3", "l4"])
        );
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        near(&show, "p3", [0.02, 0.01]);
        assert_eq!(
            show["constraints"]["d1"]["value"],
            json!({"value": "10 mm", "m": 0.01})
        );
        // What was written is current: it rebuilds as stored.
        let rb = call(&mut s, "rebuild", json!({})).unwrap();
        assert_eq!(rb["parts"][0]["features"][0]["sketch"]["stale"], false);
        // A dimension's value, and a curve made construction geometry.
        let r = edit(
            &mut s,
            json!([{"op": "set", "id": "width", "value": "30 mm"},
                   {"op": "set", "id": "l4", "construction": true}]),
        )
        .unwrap();
        assert_eq!(r["report"]["loops"], json!([]));
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        near(&show, "p2", [0.03, 0.0]);
        assert_eq!(show["entities"]["l4"]["construction"], true);
        // Removing a constraint frees what it held.
        let r = edit(&mut s, json!([{"op": "remove", "id": "d1"}])).unwrap();
        assert_eq!(
            (r["report"]["state"].as_str(), r["report"]["dof"].as_u64()),
            (Some("under"), Some(1))
        );
        assert_eq!(r["changed"], false);
        // A free point moves where it is put, as far as it can.
        let r = edit(&mut s, json!([{"op": "move", "id": "p3", "at": [30, 25]}])).unwrap();
        assert_eq!(r["changed"], true);
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        near(&show, "p4", [0.0, 0.025]);
    }

    /// A text added in one op: at a position (a new point), with every
    /// field, written with its defaults left out, and laid out by the
    /// write, so the font's and the layout's faults come back from it.
    #[test]
    fn a_text_is_added_in_one_op() {
        let (dir, mut s) = with_sketch();
        let file = |dir: &tempfile::TempDir| -> Value {
            serde_json::from_str(
                &std::fs::read_to_string(dir.path().join("parts/p/features/s.json")).unwrap(),
            )
            .unwrap()
        };
        let r = edit(
            &mut s,
            json!([{"op": "add", "type": "text", "text": "MERRY", "height": "7 mm",
                    "at": [10, 5], "align": "center", "valign": "middle",
                    "angle": "15 deg", "spacing": "0.5 mm"}]),
        )
        .unwrap();
        // The anchor is made first, then the text: t1, at p1.
        assert_eq!(r["added"], json!(["p1", "t1"]), "{r}");
        assert_eq!(
            file(&dir)["entities"]["t1"],
            json!({"type": "text", "text": "MERRY", "height": "7 mm", "at": "p1",
                   "align": "center", "valign": "middle", "angle": "15 deg",
                   "spacing": "0.5 mm"}),
            "the default font, start/baseline and zero angle are left out"
        );
        assert_eq!(file(&dir)["entities"]["p1"]["m"], json!([0.01, 0.005]));
        // At an existing point; a bundled face by name is written by its ID.
        let r = edit(
            &mut s,
            json!([{"op": "add", "type": "text", "id": "t9", "text": "R", "font": "Inter SemiBold",
                    "width": "5 mm", "at": "p1", "construction": true}]),
        )
        .unwrap();
        assert_eq!(r["added"], json!(["t9"]));
        assert_eq!(
            file(&dir)["entities"]["t9"]["font"],
            json!({"bundled": "inter-4.1-semibold"})
        );
        assert_eq!(file(&dir)["entities"]["t9"]["construction"], true);
        // Refused, each by its code, before anything is written.
        let before = std::fs::read(dir.path().join("parts/p/features/s.json")).unwrap();
        for (op, code) in [
            (
                json!({"op": "add", "type": "text", "text": "A", "at": "p1"}),
                Code::InvalidParam,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A", "height": 3, "at": "p1",
                    "r": 2}),
                Code::InvalidParam,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A", "height": 3}),
                Code::InvalidParam,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A", "height": 3, "at": "p1",
                    "font": "Comic Sans"}),
                Code::FontMissing,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A", "height": 3, "at": "p1",
                    "font": "fonts/absent.ttf"}),
                Code::FontMissing,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A\u{F0000}", "height": 3,
                    "at": "p1"}),
                Code::GlyphMissing,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A", "height": "3 deg",
                    "at": "p1"}),
                Code::UnitMismatch,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A", "height": 3, "at": "p1",
                    "align": "left"}),
                Code::InvalidParam,
            ),
            (
                json!({"op": "add", "type": "text", "text": "A", "height": 3,
                    "at": "p1", "projected": "p/b/f1"}),
                Code::InvalidParam,
            ),
        ] {
            let e = edit(&mut s, json!([op.clone()])).unwrap_err();
            assert_eq!(e.code, code, "{op}: {e}");
        }
        let e = edit(
            &mut s,
            json!([{"op": "add", "type": "text", "text": "A\u{F0000}", "height": 3, "at": "p1"}]),
        )
        .unwrap_err();
        assert_eq!(e.details["chars"], json!(["\u{F0000}"]), "{e:?}");
        assert_eq!(e.details["entity"], "t10");
        assert_eq!(
            std::fs::read(dir.path().join("parts/p/features/s.json")).unwrap(),
            before
        );
    }

    /// A text's fields are set by `set`, null putting one back to its
    /// default; `move` moves its anchor; `remove` leaves the anchor, and
    /// removing the anchor first is has_dependents.
    #[test]
    fn a_texts_fields_are_set_and_its_anchor_moved() {
        let (dir, mut s) = with_sketch();
        let file = |dir: &tempfile::TempDir| -> Value {
            serde_json::from_str(
                &std::fs::read_to_string(dir.path().join("parts/p/features/s.json")).unwrap(),
            )
            .unwrap()
        };
        edit(
            &mut s,
            json!([{"op": "add", "type": "text", "text": "AB", "height": 5, "at": [0, 0],
                    "width": 20}]),
        )
        .unwrap();
        edit(
            &mut s,
            json!([{"op": "set", "id": "t1", "text": "ABC", "height": "6 mm",
                    "width": null, "align": "end", "angle": "30 deg", "spacing": "-0.2 mm",
                    "line_spacing": "8 mm", "font": "inter-4.1-semibold"}]),
        )
        .unwrap();
        assert_eq!(
            file(&dir)["entities"]["t1"],
            json!({"type": "text", "text": "ABC", "height": "6 mm", "at": "p1",
                   "align": "end", "angle": "30 deg", "spacing": "-0.2 mm",
                   "line_spacing": "8 mm", "font": {"bundled": "inter-4.1-semibold"}})
        );
        edit(
            &mut s,
            json!([{"op": "set", "id": "t1", "font": null, "align": null}]),
        )
        .unwrap();
        let t = &file(&dir)["entities"]["t1"];
        assert!(t.get("font").is_none() && t.get("align").is_none(), "{t}");
        // A set that leaves the text with no size is refused.
        let e = edit(&mut s, json!([{"op": "set", "id": "t1", "height": null}])).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e}");
        // Text fields on a curve, and a radius on a text, are refused.
        edit(
            &mut s,
            json!([{"op": "add", "type": "point", "at": [9, 9]},
                   {"op": "add", "type": "circle", "center": "p2", "r": 1}]),
        )
        .unwrap();
        let e = edit(&mut s, json!([{"op": "set", "id": "ci1", "height": 3}])).unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/height", "{e}");
        let e = edit(&mut s, json!([{"op": "move", "id": "t1", "r": 3}])).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e}");
        // Moving the text moves its anchor, held there for the solve.
        edit(&mut s, json!([{"op": "move", "id": "t1", "at": [12, 3]}])).unwrap();
        assert_eq!(file(&dir)["entities"]["p1"]["m"], json!([0.012, 0.003]));
        // The anchor can't go while the text needs it.
        let e = edit(&mut s, json!([{"op": "remove", "id": "p1"}])).unwrap_err();
        assert_eq!(e.code, Code::HasDependents, "{e}");
        // Removing the text leaves its anchor.
        edit(&mut s, json!([{"op": "remove", "id": "t1"}])).unwrap();
        let f = file(&dir);
        assert!(f["entities"].get("t1").is_none());
        assert_eq!(f["entities"]["p1"]["type"], "point");
    }

    /// sketch.get reports a text's ink bounds (sketch and model frames),
    /// advance, cap height, lines and outlined glyphs; sketch.solve the
    /// same for a proposal. An `H` at the start of its baseline: its ink
    /// is its outline's extremes times height / cap, from the anchor.
    #[test]
    fn a_texts_bounds_are_reported() {
        use ryu_draw::font::outline::{Bundled, Font};
        let (_dir, mut s) = with_sketch();
        edit(
            &mut s,
            json!([{"op": "add", "type": "text", "text": "H", "height": "10 mm",
                    "at": [3, 4]}]),
        )
        .unwrap();
        let font = Font::from_bytes(Bundled::InterRegular.bytes()).unwrap();
        let h = font.glyph('H').unwrap();
        let k = 0.01 / font.cap_height();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for c in font.contours(h) {
            for r in &c.runs {
                for p in r.pieces() {
                    for q in p.points() {
                        for a in 0..2 {
                            lo[a] = lo[a].min(q[a]);
                            hi[a] = hi[a].max(q[a]);
                        }
                    }
                }
            }
        }
        let want = [
            [0.003 + k * lo[0], 0.004 + k * lo[1]],
            [0.003 + k * hi[0], 0.004 + k * hi[1]],
        ];
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        let t = &g["entities"]["t1"];
        for c in 0..2 {
            for a in 0..2 {
                let got = t["bounds"]["sketch"][c][a].as_f64().unwrap();
                assert!((got - want[c][a]).abs() <= 1e-15, "{t}");
            }
        }
        // The sketch is on xy at the origin: the model frame adds z = 0.
        assert_eq!(t["bounds"]["model"][0][2], 0.0);
        assert_eq!(t["bounds"]["model"][1][0], t["bounds"]["sketch"][1][0]);
        let adv = t["advance"].as_f64().unwrap();
        assert!((adv - k * font.advance(h)).abs() <= 1e-15, "{t}");
        assert_eq!(t["height"], 0.01);
        assert_eq!(
            (t["lines"].clone(), t["glyphs"].clone()),
            (json!(1), json!(1))
        );
        assert!(t.get("polyline").is_none(), "drawn in 55.C");
        // A proposal: twice the height, the same box twice as big about
        // the anchor.
        let dry = call(
            &mut s,
            "sketch.solve",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "set", "id": "t1", "height": "20 mm"}]}),
        )
        .unwrap();
        let x1 = dry["entities"]["t1"]["bounds"]["sketch"][1][0]
            .as_f64()
            .unwrap();
        assert!((x1 - (0.003 + 2.0 * k * hi[0])).abs() <= 1e-15, "{dry}");
        assert_eq!(dry["entities"]["t1"]["height"], 0.02);
    }

    #[test]
    fn refused_batches_write_nothing() {
        let (dir, mut s) = with_sketch();
        edit(&mut s, rectangle_ops()).unwrap();
        let path = dir.path().join("parts/p/features/s.json");
        let before = std::fs::read_to_string(&path).unwrap();
        for (ops, code, pointer) in [
            // Already held: redundant.
            (
                json!([{"op": "add", "type": "parallel", "a": "l1", "b": "l3"}]),
                Code::SketchOverconstrained,
                None,
            ),
            // Can't hold with the rest.
            (
                json!([{"op": "add", "type": "length", "a": "l2", "value": "11 mm"}]),
                Code::SketchUnsolved,
                None,
            ),
            (
                json!([{"op": "remove", "id": "p1"}]),
                Code::HasDependents,
                None,
            ),
            (
                json!([{"op": "remove", "id": "ghost"}]),
                Code::NotFound,
                Some("/ops/0/id"),
            ),
            (
                json!([{"op": "add", "id": "l1", "type": "point", "at": [0, 0]}]),
                Code::DuplicateId,
                Some("/ops/0/id"),
            ),
            (
                json!([{"op": "add", "type": "point", "at": [0]}]),
                Code::InvalidParam,
                Some("/ops/0/at"),
            ),
            (
                json!([{"op": "add", "type": "point", "at": [0, 0], "r": 1}]),
                Code::InvalidParam,
                Some("/ops/0/r"),
            ),
            (
                json!([{"op": "add", "type": "glue", "a": "l1"}]),
                Code::InvalidParam,
                Some("/ops/0/type"),
            ),
            (
                json!([{"op": "add", "type": "horizontal", "a": "p1"}]),
                Code::InvalidDocument,
                None,
            ),
            (
                json!([{"op": "set", "id": "l1", "value": "1 mm"}]),
                Code::InvalidParam,
                Some("/ops/0/value"),
            ),
            (
                json!([{"op": "set", "id": "width", "value": "1 deg"}]),
                Code::UnitMismatch,
                Some("/ops/0/value"),
            ),
            (
                json!([{"op": "move", "id": "l1", "at": [0, 0]}]),
                Code::InvalidParam,
                Some("/ops/0"),
            ),
            (
                json!([{"op": "explode"}]),
                Code::InvalidParam,
                Some("/ops/0/op"),
            ),
        ] {
            let e = edit(&mut s, ops.clone()).unwrap_err();
            assert_eq!(e.code, code, "{ops}: {e}");
            if let Some(p) = pointer {
                assert_eq!(e.details["pointer"], p, "{ops}");
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "{ops}");
        }
        // A field the file names, and a type nobody knows, say what to use.
        let e = edit(
            &mut s,
            json!([{"op": "add", "type": "circle", "center": "p1", "r_m": 0.01}]),
        )
        .unwrap_err();
        assert!(e.message.contains("a circle's radius is r"), "{e}");
        assert_eq!(
            e.details["accepts"],
            json!(["id", "type", "center", "r", "construction", "projected"])
        );
        let e = edit(&mut s, json!([{"op": "add", "type": "glue", "a": "l1"}])).unwrap_err();
        assert_eq!(e.details["entities"], json!(ENTITIES));
        assert!(e.message.contains("diameter"), "{e}");
        // The report says what is wrong.
        let e = edit(
            &mut s,
            json!([{"op": "add", "type": "parallel", "a": "l1", "b": "l3"}]),
        )
        .unwrap_err();
        assert_eq!(
            e.details["report"]["redundant"][0],
            json!(["c1", "c2", "c6"])
        );
        // It names the set and the one to drop (#1665): c6, which this
        // edit adds.
        assert!(
            e.message
                .contains("constraints c1, c2, c6 say the same thing; remove c6"),
            "{e}"
        );
        assert!(
            e.details["hint"]
                .as_str()
                .unwrap()
                .starts_with("leave out c6"),
            "{e}"
        );
        let e = call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": [], "expected_revision": "old"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sphere", "id": "b", "params": {"radius": 1}}),
        )
        .unwrap();
        let e = call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "b", "ops": []}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn solve_proposes_without_writing() {
        let (dir, mut s) = with_sketch();
        edit(&mut s, rectangle_ops()).unwrap();
        let path = dir.path().join("parts/p/features/s.json");
        let before = std::fs::read_to_string(&path).unwrap();
        let r = call(&mut s, "sketch.solve", json!({"part": "p", "sketch": "s"})).unwrap();
        assert_eq!(
            (r["report"]["state"].as_str(), r["changed"].as_bool()),
            (Some("well"), Some(false))
        );
        let r = call(
            &mut s,
            "sketch.solve",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "set", "id": "width", "value": "40 mm"}]}),
        )
        .unwrap();
        near(&r, "p2", [0.04, 0.0]);
        // Even an edit that would be refused gets its report.
        let r = call(
            &mut s,
            "sketch.solve",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "add", "type": "length", "a": "l2", "value": "11 mm"}]}),
        )
        .unwrap();
        assert_eq!(r["report"]["converged"], false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn an_edit_is_one_change_and_undoes_as_one() {
        use crate::live::Live;
        use crate::testing::call_live;
        let (_dir, mut s) = with_sketch();
        let mut live = Live::new();
        call_live(
            &mut s,
            &mut live,
            None,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": rectangle_ops()}),
        )
        .unwrap();
        let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
        let last = log["entries"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["method"], "sketch.edit");
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        assert_eq!(show["entities"], json!({}));
    }

    /// The name of the face of `body` (an `inspect` body) whose outward
    /// normal is `n`.
    pub(crate) fn face_along(body: &Value, n: [f64; 3]) -> String {
        body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let z = &f["surface"]["frame"]["z"];
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && (0..3).all(|k| (z[k].as_f64().unwrap() * sign - n[k]).abs() < 1e-12)
            })
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .expect("a face along n")
    }

    /// The name of the vertex of `body` at `p`, and of the edge from `a`
    /// to `b`.
    pub(crate) fn vertex_at(body: &Value, p: [f64; 3]) -> String {
        body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-9))
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .expect("a vertex at p")
    }

    pub(crate) fn edge_between(body: &Value, a: &str, b: &str) -> String {
        body["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
            .map(|e| e["name"].as_str().unwrap().to_owned())
            .expect("an edge from a to b")
    }

    /// Part `p` with a 20 × 10 × 5 mm box `b`, and its body in `inspect`.
    pub(crate) fn with_box() -> (tempfile::TempDir, Session, Value) {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b", "params": {"x": 20, "y": 10, "z": 5}}),
        )
        .unwrap();
        let body = call(&mut s, "inspect", json!({"part": "p", "feature": "b"})).unwrap()["bodies"]
            [0]
        .clone();
        (dir, s, body)
    }

    fn three(v: &Value) -> [f64; 3] {
        [0, 1, 2].map(|k| v[k].as_f64().unwrap())
    }

    fn close(v: &Value, want: [f64; 3]) {
        for k in 0..3 {
            assert!(
                (v[k].as_f64().unwrap() - want[k]).abs() < 1e-15,
                "{v} != {want:?}"
            );
        }
    }

    #[test]
    fn get_says_how_a_sketch_is_drawn() {
        let (_dir, mut s) = with_sketch();
        let mut ops = rectangle_ops().as_array().unwrap().clone();
        ops.push(json!({"op": "add", "type": "point", "at": [10, 5]}));
        ops.push(json!({"op": "add", "type": "circle", "center": "p5", "r": 3}));
        ops.push(json!({"op": "add", "type": "radius", "a": "ci1", "value": "3 mm"}));
        edit(&mut s, json!(ops)).unwrap();
        let get = |s: &mut Session, q: &str| {
            call(
                s,
                "sketch.get",
                json!({"part": "p", "sketch": "s", "quality": q}),
            )
            .unwrap()
        };
        let g = get(&mut s, "normal");
        assert_eq!(g["quality"], "normal");
        // A line is its two ends; a circle is 24 pieces at normal quality,
        // 8 when coarse.
        // Solved, so within the solver's tolerance of the corners.
        let l1 = &g["entities"]["l1"]["polyline"];
        assert_eq!(l1.as_array().unwrap().len(), 2);
        for (p, want) in l1.as_array().unwrap().iter().zip([[0.0, 0.0], [0.02, 0.0]]) {
            for k in 0..2 {
                assert!(
                    (p[k].as_f64().unwrap() - want[k]).abs() < ryusketch::SOLVE_TOL,
                    "{l1}"
                );
            }
            assert_eq!(p[2], 0.0);
        }
        assert_eq!(
            g["entities"]["ci1"]["polyline"].as_array().unwrap().len(),
            25
        );
        assert!(g["entities"]["p1"].get("polyline").is_none());
        assert_eq!(g["entities"]["l1"]["state"], "well");
        assert_eq!(g["entities"]["p5"]["state"], "under");
        assert_eq!(g["constraints"]["width"]["label"]["text"], "20 mm");
        assert_eq!(g["constraints"]["d1"]["label"]["text"], "10 mm");
        assert_eq!(g["constraints"]["d2"]["label"]["text"], "3 mm");
        assert!(g["constraints"]["c1"].get("label").is_none());
        let coarse = get(&mut s, "coarse");
        assert_eq!(
            coarse["entities"]["ci1"]["polyline"]
                .as_array()
                .unwrap()
                .len(),
            9
        );
        let e = call(
            &mut s,
            "sketch.get",
            json!({"part": "p", "sketch": "s", "quality": "best"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn a_sketch_on_an_origin_plane_at_an_offset() {
        // #1641: an origin plane at an offset, written as the placement
        // it makes, so the file's format doesn't change.
        let (_dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        for (id, plane, off, origin, z) in [
            ("a", "xy", json!("10 mm"), [0.0, 0.0, 0.01], [0.0, 0.0, 1.0]),
            ("b", "yz", json!(-4), [-0.004, 0.0, 0.0], [1.0, 0.0, 0.0]),
            (
                "c",
                "zx",
                json!("2.5 mm"),
                [0.0, 0.0025, 0.0],
                [0.0, 1.0, 0.0],
            ),
        ] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "p", "type": "sketch", "id": id, "plane": plane, "offset": off}),
            )
            .unwrap();
            let v = call(&mut s, "sketch.get", json!({"part": "p", "sketch": id})).unwrap();
            close(&v["frame"]["origin"], origin);
            close(&v["frame"]["z"], z);
            let show = call(&mut s, "feature.show", json!({"part": "p", "id": id})).unwrap();
            assert!(
                show.get("placement").is_some() && show.get("plane").is_none(),
                "{show}"
            );
        }
        // An offset goes with an origin plane only.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "d", "offset": "1 mm"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Usage, "{e:?}");
    }

    #[test]
    fn a_sketch_on_a_side_face_answers_its_frame_and_a_missed_hole_names_it() {
        // #1944: on a face, which way the sketch's x and y run is the
        // face's. feature.add answers the frame, and a hole whose point
        // misses says where it fell and which way the axes run.
        let (_dir, mut s, body) = with_box();
        let side = format!("p/b/{}", face_along(&body, [-1.0, 0.0, 0.0]));
        let added = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s", "face": side}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        for k in ["origin", "x", "y", "z"] {
            close(&added["frame"][k], three(&g["frame"][k]));
        }
        assert_eq!(
            added["frame"]["origin_value"], g["frame"]["origin_value"],
            "{added}"
        );
        close(&added["frame"]["z"], [-1.0, 0.0, 0.0]);
        // A point well off the face: the hole through it cuts nothing.
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "add", "id": "p1", "type": "point", "at": [100, 100]}]}),
        )
        .unwrap();
        // Refused (design 1685), the skipped point saying where it fell.
        let hole = json!({"part": "p", "type": "hole", "id": "h", "sketch": "s",
                          "diameter": 2, "depth": "through_all", "targets": ["b"]});
        let e = call(&mut s, "feature.add", hole.clone()).unwrap_err();
        assert_eq!(e.code, Code::OperationNoEffect, "{e}");
        let skipped = &e.details["skipped"][0];
        assert_eq!(skipped["point"], "p1", "{e}");
        assert!(
            skipped["hint"].is_string() && skipped["frame"].is_object(),
            "{e}"
        );
        // Said on purpose, written with the warning.
        let mut hole = hole;
        hole["allow_no_effect"] = json!(true);
        let h = call(&mut s, "feature.add", hole).unwrap();
        let w = h["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["code"] == "feature_no_effect")
            .unwrap_or_else(|| panic!("{h}"))
            .clone();
        assert_eq!(
            (&w["sketch"], &w["point"]),
            (&json!("s"), &json!("p1")),
            "{w}"
        );
        // p1 at (100, 100) mm in the sketch's frame, in the part's.
        let (o, x, y) = (
            three(&g["frame"]["origin"]),
            three(&g["frame"]["x"]),
            three(&g["frame"]["y"]),
        );
        close(
            &w["at_m"],
            [0, 1, 2].map(|k| o[k] + 0.1 * x[k] + 0.1 * y[k]),
        );
        close(&w["frame"]["x"], three(&g["frame"]["x"]));
        let hint = w["hint"].as_str().unwrap();
        assert!(
            hint.contains("sketch s's x runs") && hint.contains("p1"),
            "{hint}"
        );
        // Lengths in the unit too, as every answer has them (#1637).
        assert!(w.get("at").is_some(), "{w}");
    }

    #[test]
    fn a_sketch_sits_on_a_face() {
        let (_dir, mut s, body) = with_box();
        let top = format!("p/b/{}", face_along(&body, [0.0, 0.0, 1.0]));
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s", "face": top}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        close(&g["frame"]["origin"], [0.0, 0.0, 0.005]);
        close(&g["frame"]["z"], [0.0, 0.0, 1.0]);
        close(&g["frame"]["x"], [1.0, 0.0, 0.0]);
        assert_eq!(g["face"], top);
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        assert_eq!(show["face"], top);
        // A corner for its origin, and the edge along y from it for x.
        let corner = vertex_at(&body, [0.02, 0.0, 0.005]);
        let far = vertex_at(&body, [0.02, 0.01, 0.005]);
        let edge = edge_between(&body, &corner, &far);
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "s", "face_origin": format!("p/b/{corner}"),
                   "face_x": format!("p/b/{edge}")}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        close(&g["frame"]["origin"], [0.02, 0.0, 0.005]);
        let x = g["frame"]["x"][1].as_f64().unwrap();
        assert!(x.abs() == 1.0, "{}", g["frame"]);
        // Back to the defaults.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "s", "face_origin": "", "face_x": ""}),
        )
        .unwrap();
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        assert!(show.get("origin").is_none() && show.get("x").is_none());
    }

    #[test]
    fn a_sketch_on_a_face_may_sit_at_its_centre() {
        let (_dir, mut s, body) = with_box();
        let top = format!("p/b/{}", face_along(&body, [0.0, 0.0, 1.0]));
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s", "face": top,
                   "face_origin": "centre"}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        close(&g["frame"]["origin"], [0.01, 0.005, 0.005]);
        close(&g["frame"]["x"], [1.0, 0.0, 0.0]);
        // The file says what was meant, and an edit of x keeps it.
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        assert_eq!(show["origin"], "centre", "{show}");
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "s", "face_x": ""}),
        )
        .unwrap();
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        assert_eq!(show["origin"], "centre", "{show}");
        // The box grows; the origin follows the face's centre.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "b", "params": {"x": 30, "z": 7}}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        close(&g["frame"]["origin"], [0.015, 0.005, 0.007]);
        // `center` reads the same, and "" is the projected part origin again.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "s", "face_origin": ""}),
        )
        .unwrap();
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        assert!(show.get("origin").is_none(), "{show}");
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "s", "face_origin": "center"}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        close(&g["frame"]["origin"], [0.015, 0.005, 0.007]);
        // Only on a face.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "t", "plane": "xy",
                   "face_origin": "centre"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Usage);
    }

    #[test]
    fn a_ring_face_centres_on_its_bore() {
        // The top of the box with a bore through its middle: a face with an
        // inner loop, whose box (and so its centre) is the outer loop's.
        let (_dir, mut s, _body) = with_box();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": "bore",
                   "params": {"radius": 2, "height": 5},
                   "placement": {"origin": [10, 5, 0]},
                   "operation": "cut", "targets": ["b"]}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s",
                   "face": "query:face normal=+z z=max one", "face_origin": "centre"}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        close(&g["frame"]["origin"], [0.01, 0.005, 0.005]);
        let faces = call(
            &mut s,
            "inspect",
            json!({"part": "p", "faces": "type=cylinder radius=2mm"}),
        )
        .unwrap();
        assert_eq!(faces["count"], 1, "{faces}");
    }

    #[test]
    fn a_body_on_a_face_follows_it() {
        let (_dir, mut s, body) = with_box();
        let top = format!("p/b/{}", face_along(&body, [0.0, 0.0, 1.0]));
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s", "face": top}),
        )
        .unwrap();
        edit(&mut s, rectangle_ops()).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "extrude", "id": "e", "sketch": "s",
                   "extent": {"length": 3}}),
        )
        .unwrap();
        let bounds = |s: &mut Session| {
            call(s, "inspect", json!({"part": "p", "feature": "e"})).unwrap()["bodies"][0]["bounds"]
                .clone()
        };
        let z = |b: &Value, k: &str| b[k][2].as_f64().unwrap();
        let b = bounds(&mut s);
        assert!(
            (z(&b, "min") - 0.005).abs() < 1e-12 && (z(&b, "max") - 0.008).abs() < 1e-12,
            "{b}"
        );
        // The box grows; the sketch, still current, rides on its top.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "b", "params": {"z": 7}}),
        )
        .unwrap();
        let rb = call(&mut s, "rebuild", json!({})).unwrap();
        assert_eq!(rb["parts"][0]["features"][1]["sketch"]["stale"], false);
        let b = bounds(&mut s);
        assert!((z(&b, "min") - 0.007).abs() < 1e-12, "{b}");
        // What a sketch sits on can't be deleted, or moved after it.
        let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "b"})).unwrap_err();
        assert_eq!(e.code, Code::HasDependents);
        let e = call(
            &mut s,
            "feature.move",
            json!({"part": "p", "id": "b", "after": "s"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ReferenceForward);
    }

    #[test]
    fn faces_that_wont_do() {
        let (dir, mut s, body) = with_box();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": "c",
                   "params": {"radius": 2, "height": 4}}),
        )
        .unwrap();
        let cyl = call(&mut s, "inspect", json!({"part": "p", "feature": "c"})).unwrap()["bodies"]
            [0]
        .clone();
        let side = cyl["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["surface"]["type"] == "cylinder")
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        let top = face_along(&body, [0.0, 0.0, 1.0]);
        let corner = vertex_at(&body, [0.0, 0.0, 0.005]);
        let ghost = "0123456789abcdef0123456789abcdef";
        for (fields, code) in [
            (
                json!({"face": format!("p/c/{side}")}),
                Code::ReferenceWrongKind,
            ),
            (
                json!({"face": format!("p/b/{corner}")}),
                Code::ReferenceWrongKind,
            ),
            (
                json!({"face": format!("p/b/{top}"), "face_origin": format!("p/b/{top}")}),
                Code::ReferenceWrongKind,
            ),
            (
                json!({"face": format!("p/b/{ghost}")}),
                Code::ReferenceUnresolved,
            ),
            (json!({"face": format!("p/z/{top}")}), Code::NotFound),
            (json!({"face": format!("q/b/{top}")}), Code::InvalidParam),
            (
                json!({"face": format!("p/b/{top}"), "plane": "xy"}),
                Code::Usage,
            ),
            (json!({"face_x": format!("p/b/{corner}")}), Code::Usage),
        ] {
            let mut f = fields.clone();
            f["part"] = json!("p");
            f["type"] = json!("sketch");
            let e = call(&mut s, "feature.add", f).unwrap_err();
            assert_eq!(e.code, code, "{fields}: {e}");
        }
        // Before what it sits on.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "face": format!("p/b/{top}"), "first": true}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ReferenceForward);
        // A name that goes away behind ryucad's back fails at rebuild.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s", "face": format!("p/b/{top}")}),
        )
        .unwrap();
        let path = dir.path().join("parts/p/features/s.json");
        let text = std::fs::read_to_string(&path).unwrap().replace(&top, ghost);
        std::fs::write(&path, text).unwrap();
        let e = call(&mut s, "rebuild", json!({})).unwrap_err();
        let f = &e.details["parts"][0]["features"][2];
        assert_eq!(f["error"]["code"], "reference_unresolved", "{f}");
        assert_eq!(f["error"]["details"]["role"], "plane");
        assert_eq!(f["error"]["details"]["reference"], format!("p/b/{ghost}"));
    }

    /// Where a point of a `sketch.get` sits in the sketch's frame.
    fn m(g: &Value, p: &str) -> [f64; 2] {
        let m = &g["entities"][p]["m"];
        [m[0].as_f64().unwrap(), m[1].as_f64().unwrap()]
    }

    fn near2(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-15 && (a[1] - b[1]).abs() < 1e-15
    }

    #[test]
    fn projections_put_entities_where_edges_are() {
        let (_dir, mut s, body) = with_box();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": "c",
                   "placement": {"origin": [40, 0, 0]}, "params": {"radius": 2, "height": 4}}),
        )
        .unwrap();
        let cyl = call(&mut s, "inspect", json!({"part": "p", "feature": "c"})).unwrap()["bodies"]
            [0]
        .clone();
        let rim = cyl["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["curve"]["type"] == "circle" && e["curve"]["frame"]["origin"][2] == 0.004)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s"}),
        )
        .unwrap();
        // The top's front edge and far corner, dropped onto xy.
        let (a, b) = (
            vertex_at(&body, [0.0, 0.0, 0.005]),
            vertex_at(&body, [0.02, 0.0, 0.005]),
        );
        let front = edge_between(&body, &a, &b);
        let far = vertex_at(&body, [0.02, 0.01, 0.005]);
        let r = edit(
            &mut s,
            json!([
                {"op": "add", "id": "l1", "type": "line", "projected": format!("p/b/{front}")},
                {"op": "add", "id": "corner", "type": "point", "projected": format!("p/b/{far}")},
                {"op": "add", "id": "ci1", "type": "circle", "projected": format!("p/c/{rim}")}
            ]),
        )
        .unwrap();
        assert_eq!(r["added"], json!(["p1", "p2", "l1", "corner", "p3", "ci1"]));
        // Nothing projected can move.
        assert_eq!(
            (r["report"]["state"].as_str(), r["report"]["dof"].as_u64()),
            (Some("well"), Some(0))
        );
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        let ends = [m(&g, "p1"), m(&g, "p2")];
        assert!(ends.iter().any(|e| near2(*e, [0.0, 0.0])), "{ends:?}");
        assert!(ends.iter().any(|e| near2(*e, [0.02, 0.0])), "{ends:?}");
        assert!(near2(m(&g, "corner"), [0.02, 0.01]));
        assert!(near2(m(&g, "p3"), [0.04, 0.0]));
        assert_eq!(g["entities"]["ci1"]["r_m"], 0.002);
        assert_eq!(g["entities"]["l1"]["projected"], format!("p/b/{front}"));
        let show = call(&mut s, "feature.show", json!({"part": "p", "id": "s"})).unwrap();
        assert_eq!(
            show["entities"]["corner"]["projected"],
            format!("p/b/{far}")
        );
        // Fixed where projected: a dimension can't move them.
        let e = edit(
            &mut s,
            json!([{"op": "add", "type": "length", "a": "l1", "value": "30 mm"}]),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::SketchUnsolved);
        // The box grows: the projection follows, and the sketch is written
        // solved in the same change.
        let r = call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "b", "params": {"x": 25}}),
        )
        .unwrap();
        assert_eq!(r["sketches"], json!([{"feature": "s", "ok": true}]));
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        assert!(
            near2(m(&g, "corner"), [0.025, 0.01]),
            "{}",
            g["entities"]["corner"]
        );
        assert_eq!(g["stale"], false);
        assert_eq!(r["revision"], g["revision"]);
    }

    #[test]
    fn writes_keep_projecting_sketches_current() {
        use crate::live::Live;
        use crate::testing::call_live;
        let (dir, mut s) = with_sketch();
        let mut live = Live::new();
        edit(&mut s, rectangle_ops()).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "extrude", "id": "e", "sketch": "s",
                   "extent": {"length": 5}}),
        )
        .unwrap();
        let body = call(&mut s, "inspect", json!({"part": "p", "feature": "e"})).unwrap()["bodies"]
            [0]
        .clone();
        let far = vertex_at(&body, [0.02, 0.01, 0.005]);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "t", "plane": "zx"}),
        )
        .unwrap();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "t", "ops": [
                {"op": "add", "id": "k", "type": "point", "projected": format!("p/e/{far}")}
            ]}),
        )
        .unwrap();
        // Widening s moves e's corner, so t is written too, in one change.
        let r = call_live(
            &mut s,
            &mut live,
            None,
            "sketch.edit",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "set", "id": "width", "value": "30 mm"}]}),
        )
        .unwrap();
        assert_eq!(r["sketches"], json!([{"feature": "t", "ok": true}]));
        let rb = call(&mut s, "rebuild", json!({})).unwrap();
        assert!(rb.get("warnings").is_none(), "{rb}");
        let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
        let last = log["entries"].as_array().unwrap().last().unwrap().clone();
        let files: Vec<&str> = last["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            files,
            ["parts/p/features/s.json", "parts/p/features/t.json"]
        );
        // Undo restores both.
        let t = dir.path().join("parts/p/features/t.json");
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "t"})).unwrap();
        assert_eq!(g["stale"], false);
        let k = &g["entities"]["k"]["m"];
        // On zx, the part's x is the sketch's y: the corner is back at 20 mm.
        assert!((k[1].as_f64().unwrap() - 0.02).abs() < 1e-9, "{k}");
        assert!(std::fs::read_to_string(&t).unwrap().contains("projected"));
        // Behind ryucad's back, nothing is written: rebuild warns instead.
        let sp = dir.path().join("parts/p/features/s.json");
        let text = std::fs::read_to_string(&sp)
            .unwrap()
            .replace("\"value\": \"20 mm\"", "\"value\": \"25 mm\"");
        std::fs::write(&sp, text).unwrap();
        let before = std::fs::read_to_string(&t).unwrap();
        let rb = call(&mut s, "rebuild", json!({})).unwrap();
        assert_eq!(rb["warnings"].as_array().unwrap().len(), 2, "{rb}");
        assert_eq!(std::fs::read_to_string(&t).unwrap(), before);
    }

    #[test]
    fn an_arc_projects_counterclockwise() {
        let (_dir, mut s) = with_sketch();
        // A half disc above the x axis, extruded.
        edit(
            &mut s,
            json!([
                {"op": "add", "type": "point", "at": [0, 0]},
                {"op": "add", "type": "point", "at": [20, 0]},
                {"op": "add", "type": "point", "at": [10, 0]},
                {"op": "add", "type": "line", "start": "p1", "end": "p2"},
                {"op": "add", "type": "arc", "center": "p3", "start": "p2", "end": "p1"}
            ]),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "extrude", "id": "e", "sketch": "s",
                   "extent": {"length": 5}}),
        )
        .unwrap();
        let body = call(&mut s, "inspect", json!({"part": "p", "feature": "e"})).unwrap()["bodies"]
            [0]
        .clone();
        let top = body["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["curve"]["type"] == "circle" && e["curve"]["frame"]["origin"][2] == 0.005)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "t"}),
        )
        .unwrap();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "t", "ops": [
                {"op": "add", "type": "arc", "projected": format!("p/e/{top}")}
            ]}),
        )
        .unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "t"})).unwrap();
        let a = &g["entities"]["a1"];
        let at = |f: &str| m(&g, a[f].as_str().unwrap());
        assert!(near2(at("center"), [0.01, 0.0]), "{g}");
        assert!(near2(at("start"), [0.02, 0.0]), "{g}");
        assert!(near2(at("end"), [0.0, 0.0]), "{g}");
    }

    #[test]
    fn projections_that_wont_do() {
        let (_dir, mut s, body) = with_box();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": "c",
                   "params": {"radius": 2, "height": 4}}),
        )
        .unwrap();
        let cyl = call(&mut s, "inspect", json!({"part": "p", "feature": "c"})).unwrap()["bodies"]
            [0]
        .clone();
        let rim = cyl["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["curve"]["type"] == "circle")
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s", "plane": "zx"}),
        )
        .unwrap();
        let (a, b, up) = (
            vertex_at(&body, [0.0, 0.0, 0.0]),
            vertex_at(&body, [0.02, 0.0, 0.0]),
            vertex_at(&body, [0.0, 0.0, 0.005]),
        );
        let bottom = edge_between(&body, &a, &b);
        let rising = edge_between(&body, &a, &up);
        let top = face_along(&body, [0.0, 0.0, 1.0]);
        let rect = |ty: &str, r: String| json!([{"op": "add", "type": ty, "projected": r}]);
        for (ops, code) in [
            (
                rect("circle", format!("p/c/{rim}")),
                Code::ProjectionUnsupported,
            ),
            (rect("line", format!("p/c/{rim}")), Code::ReferenceWrongKind),
            (
                rect("circle", format!("p/b/{bottom}")),
                Code::ReferenceWrongKind,
            ),
            (
                rect("point", format!("p/b/{bottom}")),
                Code::ReferenceWrongKind,
            ),
            (rect("line", format!("p/b/{top}")), Code::ReferenceWrongKind),
            (
                rect("line", format!("p/s/{bottom}")),
                Code::ReferenceForward,
            ),
            (
                json!([{"op": "add", "type": "horizontal", "a": "l1", "projected": format!("p/b/{a}")}]),
                Code::InvalidParam,
            ),
        ] {
            let e = edit(&mut s, ops.clone()).unwrap_err();
            assert_eq!(e.code, code, "{ops}: {e}");
        }
        // On xy, the rising edge projects to a point.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "s", "plane": "xy"}),
        )
        .unwrap();
        let e = edit(&mut s, rect("line", format!("p/b/{rising}"))).unwrap_err();
        assert_eq!(e.code, Code::ProjectionUnsupported, "{e}");
        assert_eq!(e.details["role"], "entities.l1");
    }

    #[test]
    fn get_gives_geometry_in_both_frames_and_states() {
        let (_dir, mut s) = with_sketch();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "s", "plane": "zx"}),
        )
        .unwrap();
        let mut ops = rectangle_ops();
        ops.as_array_mut().unwrap().pop();
        edit(&mut s, ops).unwrap();
        let g = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"})).unwrap();
        assert_eq!(g["plane"], "zx");
        assert_eq!(g["frame"]["z"], json!([0.0, 1.0, 0.0]));
        assert_eq!(g["stale"], false);
        // p2 is 20 mm along the sketch's x, which is the part's z.
        let at = &g["entities"]["p2"]["at"];
        for (k, want) in [0.0, 0.0, 0.02].into_iter().enumerate() {
            assert!(
                (at[k].as_f64().unwrap() - want).abs() < ryusketch::SOLVE_TOL,
                "{at}"
            );
        }
        assert_eq!(g["entities"]["p1"]["state"], "well");
        assert_eq!(g["entities"]["p3"]["state"], "under");
        assert_eq!(g["entities"]["l2"]["state"], "under");
        assert_eq!(g["entities"]["l1"]["state"], "well");
        assert_eq!(
            g["constraints"]["width"]["value"],
            json!({"value": "20 mm", "m": 0.02})
        );
        assert_eq!(g["constraints"]["width"]["state"], "ok");
        assert_eq!(g["report"]["dof"], 1);
    }
}
