//! Solving an assembly's mates. Once its instances are placed at their
//! stored poses, the assembly's mates and instance patterns are settled
//! together: every connector is resolved in the models its instances
//! place ([`crate::connector`]), the instances become rigid bodies for
//! `ryumate` (fixed ones fixed), pattern copies become its copies, and
//! the solve gives each instance its pose.
//!
//! Poses that already hold come back with the same bits and the assembly
//! is rebuilt from them as stored. Otherwise it is *stale*: rebuilt from
//! poses solved in memory, with an `assembly_stale` warning, until a write
//! (or `doctor`'s repair) stores them. A component whose mates can't all
//! hold keeps its stored poses, and its mates fail with
//! `assembly_unsolved`, naming the conflicting mates.
//!
//! A subassembly was settled in its own rebuild, so it enters as one
//! rigid body whatever its own mates leave free inside it.

use crate::assembly::{Placed, placed_at, pose_rigid};
use crate::connector::{Found, Scope, doc_pose, pose, resolve};
use crate::doc::files::Feature;
use crate::doc::id::{CopyKey, Id};
use crate::doc::mate::{Direction, Form, InstancePattern, Mate, PatternForm};
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::rebuild::Output;
use core::f64::consts::TAU;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a mate rebuilds to: its state in the solve, and both connectors'
/// frames in the assembly as solved.
#[derive(Clone, Debug)]
pub struct Mated {
    pub state: ryumate::MateState,
    pub a: ryumate::Pose,
    pub b: ryumate::Pose,
    pub hash: String,
    /// Its free values where the solve left it, and the stops they rest
    /// on; `None` for a mate whose form has none (fastened, ball).
    pub values: Option<ryumate::MateValues>,
}

/// One copy an instance pattern places: its key, the seed it copies,
/// and the seed's part placed where the copy is.
#[derive(Clone, Debug)]
pub struct Copy {
    /// Its key: an index, or the point that drives it (design 521).
    pub key: CopyKey,
    /// ryumate's index for it in this solve.
    pub solver: [u32; 2],
    pub seed: Id,
    pub placed: Arc<Placed>,
}

/// What an instance pattern rebuilds to: its copies, in order (by copy,
/// then seed), and a hash of them.
#[derive(Clone, Debug)]
pub struct Copies {
    pub copies: Vec<Copy>,
    pub hash: String,
}

impl Mated {
    /// How a rebuild report gives it: its state and both connectors'
    /// frames in the assembly, as poses.
    pub fn to_json(&self, unit: crate::units::Unit) -> Value {
        let mut v = json!({
            "state": mate_state(self.state),
            "frames": {"a": doc_pose(&self.a).to_json(), "b": doc_pose(&self.b).to_json()},
        });
        if let Some(m) = &self.values {
            put_values(&mut v, m, unit);
        }
        v
    }
}

impl Copies {
    /// How a rebuild report gives them, for pattern `id`: each copy's
    /// path step, seed and pose.
    pub fn to_json(&self, id: &Id) -> Value {
        json!(
            self.copies
                .iter()
                .map(|c| json!({
                    "copy": Id::copy(id, &c.key),
                    "seed": c.seed,
                    "pose": crate::assembly::rigid_pose(&c.placed.pose).to_json(),
                }))
                .collect::<Vec<_>>()
        )
    }
}

/// What an assembly's solve found: ryumate's report, with bodies and mates
/// by the instances' and mates' IDs, and whether the stored poses held.
#[derive(Clone, Debug)]
pub struct Solve {
    pub report: ryumate::Report,
    /// The instance each body is, by its index.
    pub instances: Vec<Id>,
    /// The mate each of ryumate's mates is, by its index.
    pub mates: Vec<Id>,
    /// The instance pattern each of ryumate's patterns is, by its index
    /// (what a sweep needs to move a seed's copies). Not in `to_json`.
    pub patterns: Vec<Id>,
    /// Each pattern's copies by key with ryumate's index, by its index
    /// (what a sweep needs to find a copy). Not in `to_json`.
    pub keys: Vec<Vec<(CopyKey, [u32; 2])>>,
    /// The instances solved off their stored poses.
    pub moved: Vec<Id>,
    /// What was solved, with each body where the rebuild placed it: what
    /// a preview of a drag solves again, in part ([`component_request`]).
    pub asm: ryumate::Assembly,
    /// Whether some mates held only from a second start
    /// (`ryumate::solve_starting_anew`, #2748).
    pub anew: bool,
}

impl Solve {
    /// Whether the assembly was rebuilt from poses solved in memory.
    pub fn stale(&self) -> bool {
        !self.moved.is_empty()
    }

    pub fn state_str(&self) -> &'static str {
        match self.report.state {
            ryumate::State::Under => "under",
            ryumate::State::Well => "well",
            ryumate::State::Over => "over",
        }
    }

    /// Each mate's values and stops by its ID, as `assembly.solve` gives
    /// them (never part of [`Solve::to_json`], whose bytes the golden
    /// hashes).
    pub fn values_json(&self, unit: crate::units::Unit) -> Value {
        let mut out = serde_json::Map::new();
        for (m, vals) in &self.report.values {
            let mut v = json!({});
            put_values(&mut v, vals, unit);
            out.insert(self.mates[*m as usize].to_string(), v);
        }
        Value::Object(out)
    }

    fn mate_ids(&self, sets: &[Vec<u32>]) -> Vec<Vec<&Id>> {
        sets.iter()
            .map(|s| s.iter().map(|m| &self.mates[*m as usize]).collect())
            .collect()
    }

    /// How a rebuild report gives it: whether it held and was stale, its
    /// state and freedom, each instance's state, freedom and free motions,
    /// each mate's state, and the redundant and conflicting sets.
    pub fn to_json(&self) -> Value {
        let r = &self.report;
        let instances: serde_json::Map<String, Value> = r
            .bodies
            .iter()
            .map(|(b, rep)| (self.instances[*b as usize].to_string(), body_json(rep)))
            .collect();
        let mates: serde_json::Map<String, Value> = r
            .mates
            .iter()
            .map(|(m, s)| (self.mates[*m as usize].to_string(), json!(mate_state(*s))))
            .collect();
        json!({
            "converged": r.converged,
            "stale": self.stale(),
            "moved": self.moved,
            "state": self.state_str(),
            "dof": r.dof,
            "instances": instances,
            "mates": mates,
            "redundant": self.mate_ids(&r.redundant),
            "conflicting": self.mate_ids(&r.conflicting),
        })
    }

    /// The report of instance `id`, if it took part.
    pub fn instance(&self, id: &Id) -> Option<&ryumate::BodyReport> {
        let k = self.instances.iter().position(|i| i == id)?;
        self.report.bodies.get(&(k as u32))
    }

    /// Mate `id`'s stops as the solve had them, when it has any.
    pub fn limits(&self, id: &Id) -> Option<ryumate::Limits> {
        let k = self.mates.iter().position(|m| m == id)?;
        self.asm
            .mates
            .get(&(k as u32))
            .map(|m| m.limits)
            .filter(|l| !l.is_none())
    }
}

/// An instance's state and freedom, as reports give it.
pub fn body_json(rep: &ryumate::BodyReport) -> Value {
    let state = match rep.state {
        ryumate::BodyState::Well => "well",
        ryumate::BodyState::Under => "under",
        ryumate::BodyState::Over => "over",
        ryumate::BodyState::Failing => "failing",
    };
    let f = &rep.freedom;
    json!({
        "state": state,
        "dof": f.dof,
        "free": {
            "translate": f.translations,
            "rotate": f.rotations.iter()
                .map(|a| json!({"axis": a.direction, "through_m": a.through}))
                .collect::<Vec<_>>(),
        },
    })
}

pub fn mate_state(s: ryumate::MateState) -> &'static str {
    match s {
        ryumate::MateState::Well => "well",
        ryumate::MateState::Redundant => "redundant",
        ryumate::MateState::Conflicting => "conflicting",
        ryumate::MateState::Failing => "failing",
    }
}

/// `assembly_stale`: assembly `part` was rebuilt from poses solved in
/// memory.
pub fn stale_warning(part: &Id, moved: &[Id]) -> Value {
    json!({
        "code": "assembly_stale",
        "part": part,
        "instances": moved,
        "message": format!(
            "assembly {part}: its stored poses don't satisfy its mates; rebuilt from poses \
             solved in memory (run `ryucad doctor` to write them)"
        ),
    })
}

/// `mate_failing`: mate `mate` of assembly `part` fails with `error`, so
/// the assembly's instances are where a solve without it put them.
/// `after` ends the message: what the answer read from those poses.
pub fn failing_warning(part: &Id, mate: &Id, error: &Error, after: &str) -> Value {
    json!({
        "code": "mate_failing",
        "part": part,
        "feature": mate,
        "error": error,
        "message": format!(
            "assembly {part}: mate {mate} fails ({}), so its instances are where a solve \
             without it put them{after}",
            error.message
        ),
    })
}

/// The mates of assembly `p`, as `r` rebuilt it, that fail, with their
/// errors, in list order: those whose connectors or values were refused
/// before the solve as well as those it couldn't make hold.
pub fn failing(p: &Part, r: &crate::rebuild::PartResult) -> Vec<(Id, Error)> {
    r.features
        .iter()
        .filter_map(|(fid, res)| {
            let e = res.as_ref().err()?;
            let mate = matches!(p.features.get(fid), Some(Ok(f)) if f.mate().is_some());
            mate.then(|| (fid.clone(), e.clone()))
        })
        .collect()
}

/// [`failing_warning`] for each failing mate of each assembly of `parts`,
/// in order (issue #155). A part that isn't an assembly, isn't there or
/// doesn't rebuild says nothing.
pub fn failing_warnings(
    session: &mut crate::session::Session,
    parts: &[Id],
    after: &str,
) -> Vec<Value> {
    // Said once, at the batch's end (plan 31.C).
    if session.defers_solves() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for a in parts {
        let Ok(p) = session.project().part(a) else {
            continue;
        };
        if crate::part::part_kind(p) != crate::doc::files::PartKind::Assembly {
            continue;
        }
        let p = p.clone();
        let Ok(r) = session.rebuilt(a) else {
            continue;
        };
        for (m, e) in failing(&p, r) {
            out.push(failing_warning(a, &m, &e, after));
        }
    }
    out
}

/// A mate's measured values as reports give them, `{angle_deg,
/// distance}` (the distance as a quantity in `unit`), and the stops they
/// rest on, `{angle: "min" | "max", distance: …}` (empty when none).
pub fn values_json(m: &ryumate::MateValues, unit: crate::units::Unit) -> (Value, Value) {
    let stop = |s: ryumate::Stop| match s {
        ryumate::Stop::Min => "min",
        ryumate::Stop::Max => "max",
    };
    let (mut value, mut limit) = (json!({}), json!({}));
    if let Some(a) = m.angle {
        value["angle_deg"] = json!(a.value * (180.0 / core::f64::consts::PI));
        if let Some(s) = a.at {
            limit["angle"] = json!(stop(s));
        }
    }
    if let Some(d) = m.distance {
        value["distance"] = json!(format!("{} {}", d.value / unit.factor(), unit.as_str()));
        if let Some(s) = d.at {
            limit["distance"] = json!(stop(s));
        }
    }
    (value, limit)
}

/// A mate's stops as reports give them, in radians and meters:
/// `{angle_rad: {min, max}, distance_m: {min, max}}`, a missing bound
/// `null`, a value with no range left out.
pub fn limits_json(l: &ryumate::Limits) -> Value {
    let range = |r: &ryumate::Range| json!({"min": r.min, "max": r.max});
    let mut v = json!({});
    if let Some(a) = &l.angle {
        v["angle_rad"] = range(a);
    }
    if let Some(d) = &l.distance {
        v["distance_m"] = range(d);
    }
    v
}

/// `segments + 1` points on the arc of `radius` about `origin` in the
/// plane of unit `x` and `y`, from angle `from` to `to` (radians, from
/// `x` towards `y`): a mate's angular stops as the app draws them.
pub fn arc(
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    radius: f64,
    from: f64,
    to: f64,
    segments: usize,
) -> Vec<[f64; 3]> {
    let n = segments.max(1);
    (0..=n)
        .map(|k| {
            let a = if k == n {
                to
            } else {
                from + (to - from) * (k as f64 / n as f64)
            };
            let (s, c) = (ryukei::math::sin(a), ryukei::math::cos(a));
            [0, 1, 2].map(|i| origin[i] + radius * (c * x[i] + s * y[i]))
        })
        .collect()
}

/// `value` and, when it rests on a stop, `limit` written into `v`.
fn put_values(v: &mut Value, m: &ryumate::MateValues, unit: crate::units::Unit) {
    let (value, limit) = values_json(m, unit);
    v["value"] = value;
    if limit.as_object().is_some_and(|o| !o.is_empty()) {
        v["limit"] = limit;
    }
}

/// What `assembly.solve` gives as `solve`: [`Solve::to_json`], with each
/// mate of `p` (rebuilt as `r`) that failed before the solve, which the
/// solve never saw, listed as `failing`, and every failing mate's error
/// under `errors` (issue #155).
fn solve_json(
    s: &Solve,
    p: &Part,
    r: &crate::rebuild::PartResult,
    unit: crate::units::Unit,
) -> Value {
    let mut v = s.to_json();
    v["values"] = s.values_json(unit);
    let failing = failing(p, r);
    if failing.is_empty() {
        return v;
    }
    let mut errors = serde_json::Map::new();
    for (m, e) in failing {
        if v["mates"].get(m.as_str()).is_none() {
            v["mates"][m.as_str()] = json!(mate_state(ryumate::MateState::Failing));
        }
        errors.insert(m.to_string(), json!(e));
    }
    v["errors"] = Value::Object(errors);
    v
}

fn hash_pose(h: &mut blake3::Hasher, p: &ryumate::Pose) {
    for x in p.rotation.iter().flatten().chain(&p.origin) {
        h.update(&x.to_bits().to_le_bytes());
    }
}

/// The solver's kind for a mate.
fn kind(m: &Mate) -> ryumate::Kind {
    let angle = m.angle.as_ref().map(|q| q.radians());
    let distance = m.distance.as_ref().map(|q| q.meters());
    match m.form {
        Form::Fastened => ryumate::Kind::Fastened,
        Form::Revolute => ryumate::Kind::Revolute { angle },
        Form::Slider => ryumate::Kind::Slider { distance },
        Form::Cylindrical => ryumate::Kind::Cylindrical { angle, distance },
        Form::Planar => ryumate::Kind::Planar {
            angle,
            distance: distance.unwrap_or(0.0),
        },
        Form::Ball => ryumate::Kind::Ball,
    }
}

/// A pattern as far as it resolved: the solver's pattern (seeds by body
/// index), and the seeds by ID.
struct Resolved {
    pattern: ryumate::Pattern,
    seeds: Vec<Id>,
    /// Each copy's key, with ryumate's index for it.
    copies: Vec<(CopyKey, [u32; 2])>,
}

/// The assembly's instances and patterns as connectors are resolved in
/// them.
struct In<'a> {
    features: &'a BTreeMap<Id, Result<Output>>,
    patterns: &'a BTreeMap<Id, Result<Resolved>>,
}

impl Scope for In<'_> {
    fn instance(&self, id: &Id) -> Option<core::result::Result<&Placed, &Error>> {
        match self.features.get(id)? {
            Ok(o) => o.instance().map(Ok),
            Err(e) => Some(Err(e)),
        }
    }

    fn places(&self, pattern: &Id, seed: &Id, key: &CopyKey) -> Option<Result<bool>> {
        Some(match self.patterns.get(pattern)? {
            Ok(r) => Ok(r.seeds.contains(seed) && r.copies.iter().any(|(k, _)| k == key)),
            Err(e) => Err(e.clone()),
        })
    }
}

/// The solver's direction for one of a pattern's, with its role.
fn direction(
    owner: &Id,
    role: &str,
    d: &Direction,
    scope: &In,
    body: &dyn Fn(&Id) -> u32,
) -> Result<ryumate::Direction> {
    match d {
        Direction::Origin(a) => Ok(ryumate::Direction::World(a.vector())),
        Direction::Connector(c) => {
            let f = resolve(owner, role, c, scope)?;
            if f.copy.is_some() {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("{owner}: its {role} is on a pattern's copy; put it on an instance"),
                )
                .with("feature", owner)
                .with("role", role));
            }
            frame_ok(owner, role, &f.frame)?;
            Ok(ryumate::Direction::Connector(ryumate::Connector {
                on: ryumate::On::Body(body(&f.instance)),
                frame: f.frame,
            }))
        }
    }
}

/// Resolves pattern `id`: its seeds, which must be instances listed
/// before it that rebuilt, and its directions or axis.
fn pattern(
    part: &Part,
    id: &Id,
    p: &InstancePattern,
    scope: &In,
    body: &dyn Fn(&Id) -> u32,
) -> Result<Resolved> {
    for seed in &p.instances {
        let o = crate::graph::input(part, id, seed, scope.features)?;
        if o.instance().is_none() {
            return Err(Error::new(
                Code::ReferenceWrongKind,
                format!("{id} copies {seed}, which isn't an instance"),
            )
            .with("feature", id)
            .with("seed", seed));
        }
    }
    pattern_values(id, p)?;
    let spacing = |w: &crate::doc::mate::Way| {
        let s = w.spacing.meters();
        if w.reverse { -s } else { s }
    };
    if p.form.driven() {
        let r = crate::places::resolve(id, p, scope)?;
        for (key, m) in &r.places {
            frame_ok(id, &format!("on ({})", key.text()), m)?;
        }
        let copies = r
            .places
            .iter()
            .enumerate()
            .map(|(k, (key, _))| (key.clone(), [k as u32 + 1, 0]))
            .collect();
        return Ok(Resolved {
            pattern: ryumate::Pattern {
                seeds: p.instances.iter().map(body).collect(),
                motion: ryumate::Motion::Places {
                    body: body(&r.carrier),
                    places: r.places.into_iter().map(|(_, m)| m).collect(),
                },
            },
            seeds: p.instances.clone(),
            copies,
        });
    }
    let motion = match &p.form {
        PatternForm::Linear { first, second } => ryumate::Motion::Linear {
            direction: direction(id, "direction", &first.direction, scope, body)?,
            spacing: spacing(first),
            second: match second {
                Some(w) => Some((
                    direction(id, "direction2", &w.direction, scope, body)?,
                    spacing(w),
                )),
                None => None,
            },
        },
        PatternForm::Circular { axis, count, angle } => {
            let n = count.number();
            let a = angle.radians();
            let whole = a >= TAU - ryukei::tol::ANGULAR_RESOLUTION;
            let step = match (whole, n > 1.0) {
                (true, _) => TAU / n,
                (false, true) => a / (n - 1.0),
                (false, false) => 0.0,
            };
            ryumate::Motion::Circular {
                axis: direction(id, "axis", axis, scope, body)?,
                step,
            }
        }
        PatternForm::Feature { .. } | PatternForm::Points { .. } => {
            unreachable!("returned above")
        }
    };
    Ok(Resolved {
        pattern: ryumate::Pattern {
            seeds: p.instances.iter().map(body).collect(),
            motion,
        },
        seeds: p.instances.clone(),
        copies: p
            .copies()
            .into_iter()
            .map(|i| (CopyKey::Index(i), i))
            .collect(),
    })
}

/// The solver's connector for a resolved one.
fn on(
    f: &Found,
    body: &dyn Fn(&Id) -> u32,
    pattern: &dyn Fn(&Id) -> u32,
    index: &dyn Fn(&Id, &CopyKey) -> [u32; 2],
) -> ryumate::Connector {
    let on = match &f.copy {
        None => ryumate::On::Body(body(&f.instance)),
        Some((p, key)) => ryumate::On::Copy {
            pattern: pattern(p),
            seed: body(&f.instance),
            index: index(p, key),
        },
    };
    ryumate::Connector { on, frame: f.frame }
}

/// The `reference_followed` warnings of feature `id` of assembly `asm`:
/// each connector of a mate or an instance pattern whose face or edge a
/// later feature of its part split, followed to a piece (design 447),
/// resolved in `result` as a write checks connectors.
pub(crate) fn followed(
    asm: &Id,
    id: &Id,
    f: &Feature,
    result: &crate::rebuild::PartResult,
) -> Vec<serde_json::Value> {
    followed_in(asm, id, f, &Rebuilt(result))
}

fn followed_in(asm: &Id, id: &Id, f: &Feature, scope: &dyn Scope) -> Vec<serde_json::Value> {
    f.connectors()
        .into_iter()
        .filter_map(|(role, c)| {
            let found = crate::connector::resolve(id, role, c, scope).ok()?;
            let t = found.followed?;
            let text = c.text();
            let prefix = text.rsplit_once('/').map_or("", |(p, _)| p);
            Some(crate::reference::followed_warning(
                asm,
                id,
                role,
                &format!("{asm}/{text}"),
                &format!("{asm}/{prefix}"),
                &t,
            ))
        })
        .collect()
}

/// An assembly's rebuild, as connectors are resolved in it when a write
/// checks them.
struct Rebuilt<'a>(&'a crate::rebuild::PartResult);

impl Scope for Rebuilt<'_> {
    fn instance(&self, id: &Id) -> Option<core::result::Result<&Placed, &Error>> {
        match self
            .0
            .features
            .iter()
            .find(|(f, _)| f == id)
            .map(|(_, r)| r)?
        {
            Ok(o) => o.instance().map(Ok),
            Err(e) => Some(Err(e)),
        }
    }

    fn places(&self, pattern: &Id, seed: &Id, key: &CopyKey) -> Option<Result<bool>> {
        match self
            .0
            .features
            .iter()
            .find(|(f, _)| f == pattern)
            .map(|(_, r)| r)?
        {
            Ok(o) => {
                let c = o.copies()?;
                Some(Ok(c
                    .copies
                    .iter()
                    .any(|c| c.key == *key && c.seed == *seed)))
            }
            Err(e) => Some(Err(e.clone())),
        }
    }
}

/// A revolute or cylindrical mate's frames made to point the same way
/// where one is a cylindrical or conical face's (#770): such an axis has
/// no way of its own, so where its z points against the other's at the
/// poses the instances hold now, it is turned over about its x, as
/// `offset.flip` turns a frame. A connector flipped by its offset, or one
/// on a pattern's copy, is taken as it is, as is a mate with an axis
/// (ryucad 43.A): its turned frames' z isn't the face's axis.
fn agree(
    m: &Mate,
    asm: &ryumate::Assembly,
    body_of: &impl Fn(&Id) -> u32,
    a: &mut Found,
    b: &mut Found,
) {
    if !matches!(m.form, Form::Revolute | Form::Cylindrical)
        || m.axis.is_some()
        || m.a.offset.flip
        || m.b.offset.flip
        || a.copy.is_some()
        || b.copy.is_some()
        || !(a.axial || b.axial)
    {
        return;
    }
    let z = |f: &Found| {
        asm.bodies[&body_of(&f.instance)]
            .pose
            .then_after(&f.frame)
            .axis(2)
    };
    let (za, zb) = (z(a), z(b));
    if za[0] * zb[0] + za[1] * zb[1] + za[2] * zb[2] >= 0.0 {
        return;
    }
    let over = crate::doc::mate::Offset {
        flip: true,
        ..crate::doc::mate::Offset::NONE
    };
    let turned = if b.axial { b } else { a };
    turned.frame = crate::connector::offset(&turned.frame, &over);
}

/// Refuses a connector `role` of feature `id` whose frame `ryumate` can't
/// take: its origin, in its instance's coordinates (offsets and the
/// occurrences a path goes through included), past the size box.
fn frame_ok(id: &Id, role: &str, frame: &ryumate::Pose) -> Result<()> {
    let half = ryukei::tol::SIZE_BOX_HALF;
    if frame.origin.iter().all(|x| x.abs() <= half) {
        return Ok(());
    }
    Err(Error::new(
        Code::InvalidParam,
        format!("{id}: its {role} lies outside the size box (±{half} m) of its instance"),
    )
    .with("feature", id)
    .with("param", role)
    .with("origin_m", frame.origin.to_vec()))
}

/// Refuses length `param` of feature `id`, `v` meters, that the solver
/// can't drive: not finite or past [`ryumate::MAX_LENGTH`].
fn length_ok(id: &Id, param: &str, v: f64) -> Result<()> {
    if v.is_finite() && v.abs() <= ryumate::MAX_LENGTH {
        return Ok(());
    }
    Err(Error::new(
        Code::InvalidParam,
        format!(
            "{id}: its {param} must be finite and at most {} m",
            ryumate::MAX_LENGTH
        ),
    )
    .with("feature", id)
    .with("param", param))
}

/// Refuses angle `param` of feature `id` that isn't finite.
fn angle_ok(id: &Id, param: &str, a: f64) -> Result<()> {
    if a.is_finite() {
        return Ok(());
    }
    Err(Error::new(
        Code::InvalidParam,
        format!("{id}: its {param} isn't finite"),
    )
    .with("feature", id)
    .with("param", param))
}

/// The solver's limits for a mate: radians and meters.
pub fn limits(m: &Mate) -> ryumate::Limits {
    let range = |r: &Option<crate::doc::mate::Range>, si: fn(&crate::units::Quantity) -> f64| {
        r.as_ref().map(|r| ryumate::Range {
            min: r.min.as_ref().map(si),
            max: r.max.as_ref().map(si),
        })
    };
    match &m.limits {
        None => ryumate::Limits::NONE,
        Some(l) => ryumate::Limits {
            angle: range(&l.angle, crate::units::Quantity::radians),
            distance: range(&l.distance, crate::units::Quantity::meters),
        },
    }
}

/// Refuses mate `id`'s limit bounds the solver can't take: a distance
/// bound past `ryumate::MAX_LENGTH`, an angle bound that isn't finite.
fn limit_values(id: &Id, m: &Mate) -> Result<()> {
    let l = limits(m);
    for r in l.distance.iter() {
        for (k, b) in [("min", r.min), ("max", r.max)] {
            if let Some(b) = b {
                length_ok(id, &format!("limits.distance.{k}"), b)?;
            }
        }
    }
    for r in l.angle.iter() {
        for (k, b) in [("min", r.min), ("max", r.max)] {
            if let Some(b) = b {
                angle_ok(id, &format!("limits.angle.{k}"), b)?;
            }
        }
    }
    Ok(())
}

/// `mate_out_of_limits` when mate `id`'s driven angle or distance lies
/// outside its own limits (an angle read about its range), if it does.
pub fn out_of_limits(id: &Id, m: &Mate) -> Option<Error> {
    let l = limits(m);
    let doc = m.limits.as_ref()?;
    let found = |param: &str,
                 driven: Option<&crate::units::Quantity>,
                 r: Option<ryumate::Range>,
                 text: Option<&crate::doc::mate::Range>,
                 angle: bool|
     -> Option<Error> {
        let (q, r, text) = (driven?, r?, text?);
        let v = if angle {
            ryumate::unwrap_angle(q.radians(), &r)
        } else {
            q.meters()
        };
        let tol = if angle {
            ryusketch::ANGLE_TOL
        } else {
            ryusketch::SOLVE_TOL
        };
        let stop = r.past(v, tol)?;
        let (name, bound) = match stop {
            ryumate::Stop::Min => ("min", text.min.as_ref()?),
            ryumate::Stop::Max => ("max", text.max.as_ref()?),
        };
        Some(
            Error::new(
                Code::MateOutOfLimits,
                format!(
                    "{id}: its {param} {} is past its {name} {}",
                    q.text(),
                    bound.text()
                ),
            )
            .with("feature", id)
            .with("param", param)
            .with("value", q.text())
            .with("limit", name)
            .with("bound", bound.text()),
        )
    };
    found("angle", m.angle.as_ref(), l.angle, doc.angle.as_ref(), true).or_else(|| {
        found(
            "distance",
            m.distance.as_ref(),
            l.distance,
            doc.distance.as_ref(),
            false,
        )
    })
}

/// Refuses mate `id`'s values the solver can't take, as `ryumate`'s
/// validation would: its distance and angle.
fn mate_values(id: &Id, m: &Mate) -> Result<()> {
    if let Some(d) = &m.distance {
        length_ok(id, "distance", d.meters())?;
    }
    if let Some(a) = &m.angle {
        angle_ok(id, "angle", a.radians())?;
    }
    Ok(())
}

/// Refuses instance pattern `id`'s values the solver can't take: its
/// spacings and angle.
fn pattern_values(id: &Id, p: &InstancePattern) -> Result<()> {
    match &p.form {
        PatternForm::Linear { first, second } => {
            length_ok(id, "spacing", first.spacing.meters())?;
            if let Some(w) = second {
                length_ok(id, "spacing2", w.spacing.meters())?;
            }
        }
        PatternForm::Circular { angle, .. } => angle_ok(id, "angle", angle.radians())?,
        PatternForm::Feature { .. } | PatternForm::Points { .. } => {}
    }
    Ok(())
}

/// The error for feature `id` when the solve would put `what` (an
/// instance, or a copy of a pattern's seed) where it can't be placed,
/// which `e` says: outside the size box.
fn outside(id: &Id, what: String, e: &Error) -> Error {
    Error::new(
        Code::InvalidParam,
        format!("{id}: the solve would put {what} where it can't be placed: {e}"),
    )
    .with("feature", id)
}

/// Refuses mate or instance pattern `f`, which a write would make feature
/// `id` of assembly `part` with the list `order`, unless what it names
/// comes before it and its connectors resolve in the assembly as it
/// rebuilds now; an instance pattern's seeds must be instances. What the
/// solve makes of it only rebuild tells.
pub fn check(
    session: &mut crate::session::Session,
    part: &Id,
    order: &[Id],
    id: &Id,
    f: &Feature,
) -> Result<()> {
    let p = session.project().part(part)?.clone();
    crate::graph::check_order(&p, order, id, f)?;
    if let Some(x) = f.instance_pattern() {
        for seed in &x.instances {
            if !matches!(p.features.get(seed), Some(Ok(Feature::Instance(_)))) {
                return Err(Error::new(
                    Code::ReferenceWrongKind,
                    format!("{id} copies {seed}, which isn't an instance"),
                )
                .with("feature", id)
                .with("seed", seed));
            }
        }
    }
    if let Some(m) = f.mate() {
        mate_values(id, m)?;
        limit_values(id, m)?;
        if let Some(e) = out_of_limits(id, m) {
            return Err(e);
        }
    }
    if let Some(x) = f.instance_pattern() {
        pattern_values(id, x)?;
    }
    // A following pattern reads the places of the parts the assembly
    // places, which key its rebuild only once it has one: check it in the
    // assembly as it will be, so those places are current.
    let r = match f.instance_pattern() {
        Some(x) if x.form.driven() => {
            let mut q = p.clone();
            q.features.insert(id.clone(), Ok(f.clone()));
            session.rebuilt_as(q)?
        }
        _ => session.rebuilt(part)?.clone(),
    };
    let scope = Rebuilt(&r);
    let mut on = Vec::new();
    for (role, c) in f.connectors() {
        let found = resolve(id, role, c, &scope)?;
        frame_ok(id, role, &found.frame)?;
        on.push((found.instance.clone(), found.copy.clone()));
        if f.instance_pattern().is_some() && found.copy.is_some() {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{id}: its {role} is on a pattern's copy; put it on an instance"),
            )
            .with("feature", id)
            .with("role", role));
        }
    }
    if let Some(x) = f.instance_pattern()
        && x.form.driven()
    {
        crate::places::resolve(id, x, &scope)?;
    }
    if f.mate().is_some() && on[0] == on[1] {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{id}: both its connectors are on {}; a mate joins two instances",
                on[0].0
            ),
        )
        .with("feature", id)
        .with("param", "b"));
    }
    Ok(())
}

/// [`check`], and what the connectors follow ([`followed`]). In a batch
/// adding to one assembly ([`crate::growing`]) a mate is checked in the
/// instances as placed, with no solve of the mates before it: a connector's
/// frame is its instance's own, wherever the mates put it, and a solve
/// never fails an instance (#1931). What
/// that can't find sound is checked as alone, so a refusal is the same.
pub(crate) fn checked(
    session: &mut crate::session::Session,
    part: &Id,
    order: &[Id],
    id: &Id,
    f: &Feature,
) -> Result<Vec<Value>> {
    if let Some(found) = in_place(session, part, order, id, f) {
        #[cfg(test)]
        crate::growing::testing::CHECKED.set(crate::growing::testing::CHECKED.get() + 1);
        return Ok(found);
    }
    check(session, part, order, id, f)?;
    let out = followed(part, id, f, session.rebuilt(part)?);
    if f.mate().is_some() && session.growing(part).is_some_and(|g| g.scope.is_none()) {
        let r = session.rebuilt(part)?.clone();
        let p = session.project().part(part)?;
        let scope = crate::growing::InPlace::of(&r, |id| p.features.get(id)?.as_ref().ok());
        if let Some(g) = session.growing(part) {
            g.scope = scope;
        }
    }
    Ok(out)
}

/// What mate `f`'s connectors follow, if it passes [`check`] in the
/// instances a batch keeps as placed: `None` for whatever needs the
/// assembly rebuilt to say.
fn in_place(
    session: &mut crate::session::Session,
    part: &Id,
    order: &[Id],
    id: &Id,
    f: &Feature,
) -> Option<Vec<Value>> {
    let m = f.mate()?;
    if m.a.copy.is_some() || m.b.copy.is_some() {
        return None;
    }
    session.growing(part)?.scope.as_ref()?;
    crate::graph::check_order(session.project().part(part).ok()?, order, id, f).ok()?;
    mate_values(id, m).ok()?;
    limit_values(id, m).ok()?;
    if out_of_limits(id, m).is_some() {
        return None;
    }
    // Its instances placed, those the batch added since the last mate too.
    for root in [&m.a.root, &m.b.root] {
        if session.growing(part)?.scope.as_ref()?.has(root) {
            continue;
        }
        let p = session.project().part(part).ok()?;
        let i = p.features.get(root)?.as_ref().ok()?.instance()?.clone();
        let at = (i.part.clone(), i.rev.clone());
        let known = session.growing(part)?.scope.as_ref()?.model(&at).cloned();
        let model = match known {
            Some(m) => m,
            None => session.model(&at.0, &at.1).ok()?,
        };
        let children = [(at.clone(), Ok(Arc::clone(&model)))].into();
        let placed = crate::assembly::place(root, &i, &children).ok()?;
        let s = session.growing(part)?.scope.as_mut()?;
        s.keep_model(at, model);
        s.put(root, placed);
    }
    let s = session.growing(part)?.scope.as_ref()?;
    for (role, c) in f.connectors() {
        let found = resolve(id, role, c, s).ok()?;
        frame_ok(id, role, &found.frame).ok()?;
    }
    (m.a.root != m.b.root).then(|| followed_in(part, id, f, s))
}

/// Settles assembly `part`'s mates and instance patterns over the
/// instances already placed in `features` (each listed feature's result
/// by ID), in place: instances get their solved poses, mates and patterns
/// their results. Returns the solve, if the assembly has anything to
/// solve.
pub fn settle(part: &Part, features: &mut BTreeMap<Id, Result<Output>>) -> Option<Arc<Solve>> {
    let order = part.order();
    let listed = |pick: fn(&Feature) -> bool| -> Vec<Id> {
        order
            .iter()
            .filter(|id| {
                part.features
                    .get(*id)
                    .and_then(|f| f.as_ref().ok())
                    .is_some_and(pick)
            })
            .cloned()
            .collect()
    };
    let instances: Vec<Id> = listed(|f| f.instance().is_some())
        .into_iter()
        .filter(|id| matches!(features.get(id), Some(Ok(o)) if o.instance().is_some()))
        .collect();
    let mate_ids = listed(|f| f.mate().is_some());
    let pattern_ids = listed(|f| f.instance_pattern().is_some());
    if mate_ids.is_empty() && pattern_ids.is_empty() {
        return None;
    }
    let body_of = |id: &Id| -> u32 {
        instances
            .iter()
            .position(|i| i == id)
            .expect("a resolved connector is on an instance that placed") as u32
    };
    let pattern_of = |id: &Id| -> u32 {
        pattern_ids
            .iter()
            .position(|i| i == id)
            .expect("a resolved copy is of a listed pattern") as u32
    };
    let feature = |id: &Id| part.features[id].as_ref().expect("listed as loaded");
    // Patterns first: mates may name their copies.
    let mut patterns: BTreeMap<Id, Result<Resolved>> = BTreeMap::new();
    for id in &pattern_ids {
        let p = feature(id).instance_pattern().expect("a pattern");
        let scope = In {
            features,
            patterns: &patterns,
        };
        let r = pattern(part, id, p, &scope, &body_of);
        patterns.insert(id.clone(), r);
    }
    let mut asm = ryumate::Assembly::default();
    for (k, id) in instances.iter().enumerate() {
        let p = features[id]
            .as_ref()
            .ok()
            .and_then(|o| o.instance())
            .expect("placed");
        asm.bodies.insert(
            k as u32,
            ryumate::Body {
                pose: pose(&p.pose),
                fixed: p.fixed,
            },
        );
    }
    for (id, r) in &patterns {
        if let Ok(r) = r {
            asm.patterns.insert(pattern_of(id), r.pattern.clone());
        }
    }
    // Mates whose connectors resolve, by index, with what they resolved
    // to; the rest fail now.
    let index_of = |p: &Id, k: &CopyKey| -> [u32; 2] {
        patterns[p]
            .as_ref()
            .ok()
            .and_then(|r| r.copies.iter().find(|(x, _)| x == k))
            .map(|(_, i)| *i)
            .expect("a resolved copy is placed")
    };
    let mut mated: BTreeMap<Id, Result<(u32, [Found; 2])>> = BTreeMap::new();
    let mut solved_mates: Vec<Id> = Vec::new();
    {
        let scope = In {
            features,
            patterns: &patterns,
        };
        for id in &mate_ids {
            let m = feature(id).mate().expect("a mate");
            let r = (|| -> Result<(u32, [Found; 2])> {
                // What it names comes before it; what it is, resolving says.
                crate::graph::check_order(part, order, id, feature(id))?;
                mate_values(id, m)?;
                limit_values(id, m)?;
                let mut a = resolve(id, "a", &m.a, &scope)?;
                let mut b = resolve(id, "b", &m.b, &scope)?;
                frame_ok(id, "a", &a.frame)?;
                frame_ok(id, "b", &b.frame)?;
                agree(m, &asm, &body_of, &mut a, &mut b);
                // The mate's axis brought onto z in both frames (ryucad 43.A).
                if let Some(axis) = m.axis {
                    a.frame = crate::connector::onto_axis(&a.frame, axis);
                    b.frame = crate::connector::onto_axis(&b.frame, axis);
                }
                let k = solved_mates.len() as u32;
                Ok((k, [a, b]))
            })();
            if let Ok((_, [a, b])) = &r {
                asm.mates.insert(
                    solved_mates.len() as u32,
                    ryumate::Mate {
                        kind: kind(m),
                        a: on(a, &body_of, &pattern_of, &index_of),
                        b: on(b, &body_of, &pattern_of, &index_of),
                        limits: limits(m),
                    },
                );
                solved_mates.push(id.clone());
            }
            mated.insert(id.clone(), r);
        }
    }
    let mut solved = match ryumate::solve_starting_anew(&asm) {
        Ok(s) => s,
        Err(e) => {
            // Every value a file or a path sets was checked above, feature
            // by feature, so a refusal is ryucad's fault. What the solve
            // would have settled fails with it; the rest keeps its own
            // error.
            let refused = |id: &Id| {
                Error::new(
                    Code::Internal,
                    format!("{id}: the solver refused the assembly: {e}"),
                )
                .with("feature", id)
            };
            for (id, r) in mated {
                let out: Result<Output> = r.and_then(|_| Err(refused(&id)));
                features.insert(id, out);
            }
            for (id, r) in patterns {
                let out: Result<Output> = r.and_then(|_| Err(refused(&id)));
                features.insert(id, out);
            }
            return None;
        }
    };
    // Instances: solved poses, but where their mates fail, as stored. One
    // the solve would put where it can't be placed stays as stored and
    // fails, with its mates.
    let mut moved = Vec::new();
    let mut unplaced: BTreeMap<u32, Error> = BTreeMap::new();
    let mut at = asm.clone();
    for (k, id) in instances.iter().enumerate() {
        let k = k as u32;
        let failing = solved.report.bodies[&k].state == ryumate::BodyState::Failing;
        let new = solved.poses[&k];
        if failing || new == asm.bodies[&k].pose {
            continue;
        }
        let rigid = match pose_rigid(&doc_pose(&new)) {
            Ok(r) => r,
            Err(e) => {
                solved.report.bodies.get_mut(&k).expect("a body").state =
                    ryumate::BodyState::Failing;
                solved.report.converged = false;
                unplaced.insert(k, e);
                continue;
            }
        };
        let old = features[id]
            .as_ref()
            .ok()
            .and_then(|o| o.instance())
            .expect("placed");
        let p = placed_at(old, rigid);
        // The solver's own frames from here: the pose as a file would
        // hold it.
        at.bodies.get_mut(&k).expect("a body").pose = pose(&p.pose);
        features.insert(id.clone(), Ok(Output::Instance(Arc::new(p))));
        moved.push(id.clone());
    }
    let report = &solved.report;
    // Every copy a pattern places or a mate names, where the bodies now
    // are, in one call.
    let mut wanted: Vec<(u32, u32, [u32; 2])> = Vec::new();
    for (id, r) in &patterns {
        if let Ok(r) = r {
            let k = pattern_of(id);
            for (_, index) in &r.copies {
                for seed in &r.seeds {
                    wanted.push((k, body_of(seed), *index));
                }
            }
        }
    }
    for m in asm.mates.values() {
        for c in [&m.a, &m.b] {
            if let ryumate::On::Copy {
                pattern,
                seed,
                index,
            } = c.on
            {
                wanted.push((pattern, seed, index));
            }
        }
    }
    wanted.sort_unstable();
    wanted.dedup();
    let copy_at: BTreeMap<(u32, u32, [u32; 2]), ryumate::Pose> = wanted
        .iter()
        .copied()
        .zip(ryumate::copy_poses(&at, &wanted))
        .collect();
    // What a mate's connector is on, by name, if the solve put it where it
    // can't be placed.
    let unplaceable = |c: &ryumate::Connector| -> Option<(String, Error)> {
        match c.on {
            ryumate::On::Body(b) => unplaced
                .get(&b)
                .map(|e| (instances[b as usize].to_string(), e.clone())),
            ryumate::On::Copy {
                pattern,
                seed,
                index,
            } => {
                if let Some(e) = unplaced.get(&seed) {
                    return Some((instances[seed as usize].to_string(), e.clone()));
                }
                pose_rigid(&doc_pose(&copy_at[&(pattern, seed, index)]))
                    .err()
                    .map(|e| {
                        (
                            format!(
                                "copy {index:?} of {} in {}",
                                instances[seed as usize], pattern_ids[pattern as usize]
                            ),
                            e,
                        )
                    })
            }
        }
    };
    // Mates: their state, and their frames where the bodies now are.
    let frame_at = |c: &ryumate::Connector| -> ryumate::Pose {
        match c.on {
            ryumate::On::Body(b) => at.bodies[&b].pose.then_after(&c.frame),
            ryumate::On::Copy {
                pattern,
                seed,
                index,
            } => copy_at[&(pattern, seed, index)].then_after(&c.frame),
        }
    };
    let conflicting = |m: u32| -> Vec<Vec<&Id>> {
        report
            .conflicting
            .iter()
            .filter(|s| s.contains(&m))
            .map(|s| s.iter().map(|x| &solved_mates[*x as usize]).collect())
            .collect()
    };
    for (id, r) in mated {
        let out = r.map(|(k, _)| {
            let state = report.mates[&k];
            let m = &asm.mates[&k];
            let off = unplaceable(&m.a).or_else(|| unplaceable(&m.b));
            (k, state, off, frame_at(&m.a), frame_at(&m.b))
        });
        let out = match out {
            Err(e) => Err(e),
            Ok((_, _, Some((what, e)), _, _)) => {
                Err(outside(&id, what.clone(), &e).with("unplaced", what))
            }
            Ok((k, ryumate::MateState::Conflicting | ryumate::MateState::Failing, _, _, _)) => {
                let sets = conflicting(k);
                let msg = if sets.is_empty() {
                    format!("{id}: the solver couldn't make it hold with the mates beside it")
                } else {
                    format!("{id} can't hold together with the mates it conflicts with")
                };
                Err(Error::new(Code::AssemblyUnsolved, msg)
                    .with("feature", &id)
                    .with("part", &part.id)
                    .with("conflicting", sets))
            }
            Ok((k, state, None, a, b)) => {
                let values = report.values.get(&k).copied();
                let mut h = blake3::Hasher::new();
                h.update(mate_state(state).as_bytes());
                hash_pose(&mut h, &a);
                hash_pose(&mut h, &b);
                // A mate with limits hashes the stops its values rest on;
                // one without hashes as it always has.
                let doc = feature(&id).mate().expect("a mate");
                if doc.limits.is_some() {
                    let stop = |x: Option<ryumate::Measured>| format!("{:?}", x.and_then(|x| x.at));
                    let v = values.unwrap_or_default();
                    h.update(format!("limits {} {}", stop(v.angle), stop(v.distance)).as_bytes());
                }
                Ok(Output::Mate(Arc::new(Mated {
                    state,
                    a,
                    b,
                    values,
                    hash: h.finalize().to_hex()[..32].to_owned(),
                })))
            }
        };
        features.insert(id, out);
    }
    let keys: Vec<Vec<(CopyKey, [u32; 2])>> = pattern_ids
        .iter()
        .map(|id| {
            patterns[id]
                .as_ref()
                .map(|r| r.copies.clone())
                .unwrap_or_default()
        })
        .collect();
    // Patterns: their copies where the seeds now are; a copy that can't be
    // placed there fails its pattern, naming it.
    for (id, r) in patterns {
        let out = r.and_then(|r| {
            let k = pattern_of(&id);
            let mut copies = Vec::new();
            let mut h = blake3::Hasher::new();
            for (key, index) in &r.copies {
                for seed in &r.seeds {
                    let p = copy_at[&(k, body_of(seed), *index)];
                    let seed_placed = features[seed]
                        .as_ref()
                        .ok()
                        .and_then(|o| o.instance())
                        .expect("a seed placed");
                    let rigid = pose_rigid(&doc_pose(&p)).map_err(|e| {
                        outside(&id, format!("copy {} of {seed}", key.hash_text()), &e)
                            .with("copy", key.to_json())
                            .with("seed", seed)
                    })?;
                    let placed = placed_at(seed_placed, rigid);
                    // Unchanged bits for indices.
                    h.update(format!("{} {seed} {}\n", key.hash_text(), placed.hash).as_bytes());
                    copies.push(Copy {
                        key: key.clone(),
                        solver: *index,
                        seed: seed.clone(),
                        placed: Arc::new(placed),
                    });
                }
            }
            Ok(Output::Copies(Arc::new(Copies {
                copies,
                hash: h.finalize().to_hex()[..32].to_owned(),
            })))
        });
        features.insert(id, out);
    }
    Some(Arc::new(Solve {
        report: solved.report,
        instances,
        mates: solved_mates,
        patterns: pattern_ids.clone(),
        keys,
        moved,
        asm: at,
        anew: solved.anew,
    }))
}

/// An assembly solved after moves: its rebuild as proposed, whether the
/// moved instances could be held where they were put, and the moves.
pub struct Moved {
    pub result: crate::rebuild::PartResult,
    pub held: bool,
    pub moves: Vec<(Id, crate::doc::assembly::Pose)>,
}

impl Moved {
    /// Whether the mates hold.
    pub fn converged(&self) -> bool {
        self.result
            .solve
            .as_ref()
            .is_none_or(|s| s.report.converged)
    }

    /// The pose each instance of `p` (the assembly as it is) takes: a
    /// moved one held where it was put, the rest where the solve put them.
    pub fn poses(&self, p: &Part) -> BTreeMap<Id, crate::doc::assembly::Pose> {
        let mut out = BTreeMap::new();
        for (id, r) in &self.result.features {
            let Some(placed) = r.as_ref().ok().and_then(|o| o.instance()) else {
                continue;
            };
            let held = self
                .held
                .then(|| self.moves.iter().find(|(m, _)| m == id))
                .flatten();
            // An instance placed where its file says keeps the file's pose
            // to the bit: read again, a pose needn't come back the same.
            let stored = match p.features.get(id) {
                Some(Ok(Feature::Instance(i))) => Some(i.pose),
                _ => None,
            };
            let pose = match (held, stored) {
                (Some((_, pose)), _) => *pose,
                (None, Some(s)) if pose_rigid(&s).is_ok_and(|r| r == placed.pose) => s,
                (None, _) => doc_pose(&pose(&placed.pose)),
            };
            if stored.is_some() {
                out.insert(id.clone(), pose);
            }
        }
        out
    }

    /// The instances of `p` whose files change, with their new features:
    /// each moved one, and each the solve moved, as stored (`fixed` as
    /// it was).
    pub fn writes(&self, p: &Part) -> Vec<(Id, Feature)> {
        let poses = self.poses(p);
        p.order()
            .iter()
            .filter_map(|id| {
                let Some(Ok(Feature::Instance(i))) = p.features.get(id) else {
                    return None;
                };
                let moved = self.moves.iter().any(|(m, _)| m == id);
                let pose = *poses.get(id)?;
                (moved || pose != i.pose).then(|| {
                    let mut i = i.clone();
                    i.pose = pose;
                    (id.clone(), Feature::Instance(i))
                })
            })
            .collect()
    }
}

/// Assembly `part` solved with `moves` applied: first with each moved
/// instance held where it was put (fixed), as `sketch.edit` holds what it
/// moves, then, if its mates can't hold that way, with them free from
/// there. A hold that takes a second start doesn't count: what moves then
/// goes where it always went, free. Writes nothing. A move that leaves mates unable to hold that
/// held before is `assembly_overconstrained`.
pub fn after_moves(
    session: &mut crate::session::Session,
    part: &Id,
    moves: &[(Id, crate::doc::assembly::Pose)],
) -> Result<Moved> {
    let p = session.project().part(part)?.clone();
    let before = session
        .rebuilt(part)?
        .solve
        .as_ref()
        .is_none_or(|s| s.report.converged);
    let proposed = |held: bool| -> Result<Part> {
        let mut q = p.clone();
        for (id, pose) in moves {
            let Some(Ok(Feature::Instance(i))) = q.features.get_mut(id) else {
                return Err(Error::new(
                    Code::ReferenceWrongKind,
                    format!("{id} isn't an instance of {part}"),
                )
                .with("feature", id));
            };
            i.pose = *pose;
            i.fixed |= held;
        }
        Ok(q)
    };
    let held = Moved {
        result: session.rebuilt_as(proposed(true)?)?,
        held: true,
        moves: moves.to_vec(),
    };
    let anew = held.result.solve.as_ref().is_some_and(|s| s.anew);
    if held.converged() && !anew {
        return Ok(held);
    }
    let free = Moved {
        result: session.rebuilt_as(proposed(false)?)?,
        held: false,
        moves: moves.to_vec(),
    };
    if !free.converged() && before {
        let conflicting = free
            .result
            .solve
            .as_ref()
            .map(|s| json!(s.mate_ids(&s.report.conflicting)))
            .unwrap_or(json!([]));
        return Err(Error::new(
            Code::AssemblyOverconstrained,
            format!("moved that way, {part}'s mates can't all hold"),
        )
        .with("part", part)
        .with("conflicting", conflicting));
    }
    Ok(free)
}

/// What a capture session that defers its solves (a batch's, plan 31.C)
/// noted instead of solving: the parts whose writes would have solved
/// the assemblies they reach, and the assemblies whose instance or mate
/// writes would have been judged for overconstraint, and the features
/// whose writes would have been judged for having no effect (#1944).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Deferred {
    pub parts: std::collections::BTreeSet<Id>,
    pub assembled: std::collections::BTreeSet<Id>,
    pub judge: Vec<Judge>,
}

/// A feature a batch's op wrote, to be refused at the batch's end if it
/// changes nothing then (design 1685): its part, its id, and the op
/// (`usize::MAX` until the batch stamps it).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Judge {
    pub part: Id,
    pub feature: Id,
    pub op: usize,
}

/// The assemblies a write to `part` may leave stale: `part` itself if it
/// is one, then every assembly that places it at `working`, at any depth,
/// nearest first.
pub(crate) fn reached(project: &crate::doc::project::Project, part: &Id) -> Vec<Id> {
    let assembly = |id: &Id| {
        project
            .parts
            .get(id)
            .is_some_and(|p| crate::part::part_kind(p) == crate::doc::files::PartKind::Assembly)
    };
    // Who places each part at `working`, in one pass over the parts, each
    // part's placers in the parts' order as the walk below meets them
    // (issue #235: a pass per step up took about 10 ms at 10,000 parts).
    let mut placers: std::collections::BTreeMap<&Id, Vec<&Id>> = std::collections::BTreeMap::new();
    for (id, p) in &project.parts {
        let mut placed = std::collections::BTreeSet::new();
        for f in p.features.values() {
            if let Ok(Feature::Instance(i)) = f
                && i.rev == crate::doc::assembly::Rev::Working
                && placed.insert(&i.part)
            {
                placers.entry(&i.part).or_default().push(id);
            }
        }
    }
    let mut out: Vec<Id> = Vec::new();
    if assembly(part) {
        out.push(part.clone());
    }
    let mut todo = vec![part.clone()];
    while let Some(child) = todo.pop() {
        for id in placers.get(&child).into_iter().flatten() {
            if !out.contains(id) {
                out.push((*id).clone());
                todo.push((*id).clone());
            }
        }
    }
    out
}

/// Of the assemblies a write to `part` may reach, those whose stored
/// poses hold now (or that have nothing to solve): the ones
/// [`keep_current`] keeps so.
pub fn current(session: &mut crate::session::Session, part: &Id) -> Result<Vec<Id>> {
    // A batch solves once, at its end (plan 31.C): note the part.
    if session.note_deferred(part, false) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for a in reached(session.project(), part) {
        // With nothing to solve, its poses are as stored.
        let held = session
            .rebuilt(&a)?
            .solve
            .as_ref()
            .is_none_or(|s| s.report.converged && !s.stale());
        if held {
            out.push(a);
        }
    }
    Ok(out)
}

/// After a write: writes the solved poses of each assembly of `before`,
/// current until then, that the write left stale, in the same change.
/// One whose mates now fail is left as it was. Each is reported:
/// `{"part", "ok", "moved"}`, with its error when it failed.
pub fn keep_current(session: &mut crate::session::Session, before: &[Id]) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for a in before {
        if !session.project().parts.contains_key(a) {
            continue;
        }
        let r = session.rebuilt(a)?;
        let Some(solve) = &r.solve else {
            continue;
        };
        if !solve.report.converged {
            let error = r
                .features
                .iter()
                .find_map(|(_, f)| {
                    f.as_ref()
                        .err()
                        .filter(|e| e.code == Code::AssemblyUnsolved)
                })
                .cloned();
            out.push(json!({"part": a, "ok": false, "error": error}));
            continue;
        }
        if !solve.stale() {
            continue;
        }
        // Only a stale assembly's result is copied out of the session: the
        // root's places every occurrence (100,000 at design 192's
        // benchmark), and every edit asks after it.
        let r = r.clone();
        let p = session.project().part(a)?.clone();
        let moved = Moved {
            result: r,
            held: false,
            moves: Vec::new(),
        };
        let writes = moved.writes(&p);
        let refs: Vec<(&Id, &Feature)> = writes.iter().map(|(id, f)| (id, f)).collect();
        crate::save::save(session, a, &refs, crate::part::order(&p)?)?;
        let ids: Vec<&Id> = writes.iter().map(|(id, _)| id).collect();
        out.push(json!({"part": a, "ok": true, "moved": ids}));
    }
    Ok(out)
}

/// `assembly_overconstrained` for assembly `id` as `r` solves it, when
/// its mates can't all hold: what a batch's end says (plan 31.C).
pub(crate) fn overconstrained(id: &Id, r: &crate::rebuild::PartResult) -> Option<Error> {
    let s = r.solve.as_ref()?;
    (!s.report.converged).then(|| {
        Error::new(
            Code::AssemblyOverconstrained,
            format!("the batch would leave {id}'s mates unable to all hold"),
        )
        .with("part", id)
        .with("conflicting", s.mate_ids(&s.report.conflicting))
    })
}

/// Refuses a write that would leave assembly `proposed`'s mates unable to
/// all hold, where they hold now: `assembly_overconstrained`, with the
/// conflicting mates. One that fails already is left to fail.
pub fn refuse_overconstrained(session: &mut crate::session::Session, proposed: Part) -> Result<()> {
    // Judged once, at the batch's end (plan 31.C).
    if session.note_deferred(&proposed.id, true) {
        return Ok(());
    }
    let id = proposed.id.clone();
    let holds =
        |r: &crate::rebuild::PartResult| r.solve.as_ref().is_none_or(|s| s.report.converged);
    if !holds(session.rebuilt(&id)?) {
        return Ok(());
    }
    let r = session.rebuilt_as(proposed)?;
    match &r.solve {
        Some(s) if !s.report.converged => Err(Error::new(
            Code::AssemblyOverconstrained,
            format!("that would leave {id}'s mates unable to all hold"),
        )
        .with("part", &id)
        .with("conflicting", s.mate_ids(&s.report.conflicting))),
        _ => Ok(()),
    }
}

/// `assembly.solve`: assembly `part` solved as it is, or with `moves`
/// (instances and how each moves) held where they are put for a first
/// solve, writing nothing: each instance's pose, whether the moves were
/// held, and the solve's report. With `component`, only what the moved
/// instances' mates reach ([`component_request`]).
pub fn solve_request(
    session: &mut crate::session::Session,
    part: &str,
    moves: Vec<(String, crate::assembly::Move)>,
    component: bool,
) -> Result<Value> {
    let pid = crate::part::part_id(part)?;
    let unit = session.project().manifest.default_unit;
    let p = session.project().part(&pid)?.clone();
    if crate::part::part_kind(&p) != crate::doc::files::PartKind::Assembly {
        return Err(Error::new(
            Code::WrongPartKind,
            format!("{pid} is a part, not an assembly"),
        )
        .with("part", &pid));
    }
    let mut at = Vec::new();
    for (i, how) in moves {
        let iid = crate::part::feature_id(&i)?;
        let inst = crate::assembly::movable(&p, &iid)?;
        at.push((iid, crate::assembly::move_pose(&inst, how, unit, &p.env)?));
    }
    if component {
        if at.is_empty() {
            return Err(Error::new(
                Code::InvalidParam,
                "component solves what moved instances reach: name a move",
            )
            .with("pointer", "/component"));
        }
        if let Some(v) = component_request(session, &p, &at)? {
            return Ok(v);
        }
    }
    let solved = if at.is_empty() {
        Moved {
            result: session.rebuilt(&pid)?.clone(),
            held: false,
            moves: Vec::new(),
        }
    } else {
        after_moves(session, &pid, &at)?
    };
    let poses: serde_json::Map<String, Value> = solved
        .poses(&p)
        .into_iter()
        .map(|(id, pose)| {
            let moved = match p.features.get(&id) {
                Some(Ok(Feature::Instance(i))) => i.pose != pose,
                _ => false,
            };
            (
                id.to_string(),
                json!({"pose": pose.to_json(), "moved": moved}),
            )
        })
        .collect();
    let mut v = json!({"part": pid, "revision": p.revision, "converged": solved.converged(),
                       "instances": poses});
    if !at.is_empty() {
        v["held"] = json!(solved.held);
    }
    if let Some(s) = &solved.result.solve {
        v["solve"] = solve_json(s, &p, &solved.result, unit);
    }
    Ok(v)
}

/// `assembly.solve` with `component`: the moved instances placed where
/// `moves` put them in what the assembly's last solve settled
/// ([`Solve::asm`]), and only what their mates reach solved again
/// (`ryumate::Assembly::component`), held where they were put and, if that
/// can't hold, free from there; no rebuild. Moves whose instances lie in
/// different components solve each of them. The answer is
/// [`solve_request`]'s for those instances alone (the fixed ones they
/// reach left out), with `component: true`. `None` when the assembly has
/// nothing settled to start from (no mates, or a moved instance that
/// didn't place): the whole request answers then.
fn component_request(
    session: &mut crate::session::Session,
    p: &Part,
    moves: &[(Id, crate::doc::assembly::Pose)],
) -> Result<Option<Value>> {
    let r = session.rebuilt(&p.id)?.clone();
    let Some(s) = r.solve.as_deref() else {
        return Ok(None);
    };
    let mut roots = Vec::new();
    let mut asm = s.asm.clone();
    for (id, pose) in moves {
        let Some(k) = s.instances.iter().position(|i| i == id) else {
            return Ok(None);
        };
        let k = k as u32;
        asm.bodies.get_mut(&k).expect("a body").pose = crate::connector::pose(&pose_rigid(pose)?);
        roots.push(k);
    }
    let solve = |held: bool| -> Result<ryumate::Solved> {
        let mut a = asm.clone();
        for k in &roots {
            a.bodies.get_mut(k).expect("a body").fixed |= held;
        }
        let a = a.component(&roots);
        // Held, from where they are only, as `after_moves` has it.
        let solved = if held {
            ryumate::solve(&a)
        } else {
            ryumate::solve_starting_anew(&a)
        };
        solved.map_err(|e| {
            Error::new(
                Code::Internal,
                format!("{}: the solver refused a component: {e}", p.id),
            )
        })
    };
    let mut held = true;
    let mut solved = solve(true)?;
    if !solved.report.converged {
        held = false;
        solved = solve(false)?;
    }
    let sub = Solve {
        report: solved.report.clone(),
        instances: s.instances.clone(),
        mates: s.mates.clone(),
        patterns: s.patterns.clone(),
        keys: s.keys.clone(),
        moved: Vec::new(),
        asm: asm.component(&roots),
        anew: solved.anew,
    };
    if !solved.report.converged && s.report.converged {
        return Err(Error::new(
            Code::AssemblyOverconstrained,
            format!("moved that way, {}'s mates can't all hold", p.id),
        )
        .with("part", &p.id)
        .with("conflicting", sub.mate_ids(&solved.report.conflicting)));
    }
    let mut instances = serde_json::Map::new();
    for (k, new) in &solved.poses {
        let body = &sub.asm.bodies[k];
        if body.fixed && !roots.contains(k) {
            continue;
        }
        let id = &s.instances[*k as usize];
        let Some(Ok(Feature::Instance(stored))) = p.features.get(id) else {
            continue;
        };
        let moved = moves.iter().find(|(m, _)| m == id);
        // As [`Moved::poses`]: a held move where it was put, one that
        // didn't move as its file says when the rebuild placed it there.
        let pose = match moved {
            Some((_, pose)) if held => *pose,
            _ if *new == s.asm.bodies[k].pose
                && pose_rigid(&stored.pose).is_ok_and(|r| crate::connector::pose(&r) == *new) =>
            {
                stored.pose
            }
            _ => doc_pose(new),
        };
        instances.insert(
            id.to_string(),
            json!({"pose": pose.to_json(), "moved": pose != stored.pose}),
        );
    }
    Ok(Some(json!({
        "part": p.id,
        "revision": p.revision,
        "converged": solved.report.converged,
        "held": held,
        "component": true,
        "instances": instances,
        "solve": solve_json(&sub, p, &r, session.project().manifest.default_unit),
    })))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::assembly::tests::{id, place_in, project};
    use crate::doc::files::PartFile;
    use crate::doc::project::{feature_path, part_path, write_json};
    use crate::session::Session;
    use crate::sketch::tests::face_along;
    use crate::testing::call;
    use serde_json::Value;
    use std::path::Path;

    #[test]
    fn a_limited_mate_reports_its_limits_and_an_unlimited_one_does_not() {
        let (_dir, mut s) = hinged();
        let built = |s: &mut Session| {
            let v = call(s, "rebuild", json!({"part": "frame"})).unwrap();
            v["parts"][0]["features"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["id"] == "m1")
                .unwrap()
                .clone()
        };
        assert!(built(&mut s)["mate"].get("limits").is_none());
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1",
                   "limits": {"angle": {"min": "-6 deg", "max": "6 deg"}}}),
        )
        .unwrap();
        let m = built(&mut s);
        let six = 6f64.to_radians();
        let lim = &m["mate"]["limits"];
        assert!(
            (lim["angle_rad"]["min"].as_f64().unwrap() + six).abs() < 1e-15,
            "{m}"
        );
        assert!(
            (lim["angle_rad"]["max"].as_f64().unwrap() - six).abs() < 1e-15,
            "{m}"
        );
        assert!(lim.get("distance_m").is_none(), "{m}");
        // One-sided: the other bound is null.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "limits": {"angle": {"min": ""}}}),
        )
        .unwrap();
        assert_eq!(
            built(&mut s)["mate"]["limits"]["angle_rad"]["min"],
            Value::Null
        );
    }

    #[test]
    fn an_arc_runs_from_one_angle_to_the_other_about_z() {
        let pts = arc(
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            2.0,
            0.0,
            core::f64::consts::FRAC_PI_2,
            4,
        );
        assert_eq!(pts.len(), 5);
        assert_eq!(pts[0], [3.0, 0.0, 0.0]);
        assert!((pts[4][0] - 1.0).abs() < 1e-15 && (pts[4][1] - 2.0).abs() < 1e-15);
    }

    #[test]
    fn a_limited_hinge_settles_at_its_stop() {
        let (dir, mut s) = hinged();
        // A whole turn free, then stopped at ±6°: wherever the hinge sat,
        // the settled angle is within.
        let m1 = feature_path(dir.path(), &id("frame"), &id("m1"));
        let mut v = crate::doc::canonical::parse(&std::fs::read_to_string(&m1).unwrap()).unwrap();
        v["format"] = json!(crate::doc::mate::LIMITS_FORMAT);
        v["limits"] = json!({"angle": {"min": "-6 deg", "max": "6 deg"}});
        write_json(&m1, &v).unwrap();
        s.refresh().unwrap();
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        let solve = r.solve.as_ref().unwrap();
        assert!(solve.report.converged);
        let crate::rebuild::Output::Mate(m) = r.output(&id("m1")).unwrap() else {
            panic!()
        };
        let a = m.values.unwrap().angle.unwrap();
        assert!(a.value.abs() <= 6f64.to_radians() + 1e-11, "{a:?}");
        // A mate without limits still reports its value, unstopped; its
        // hash is unchanged (Step 4's golden run proves it).
        let (_d2, mut plain) = hinged();
        let rp = plain.rebuilt(&id("frame")).unwrap().clone();
        let crate::rebuild::Output::Mate(p) = rp.output(&id("m1")).unwrap() else {
            panic!()
        };
        assert_eq!(p.values.unwrap().angle.unwrap().at, None);
    }

    #[test]
    fn a_driven_value_outside_its_limits_is_found() {
        use crate::doc::files::Feature;
        let (_dir, s) = hinged();
        let p = s.project().part(&id("frame")).unwrap().clone();
        let Some(Ok(Feature::Mate(m))) = p.features.get(&id("m1")) else {
            panic!()
        };
        let mut m = (**m).clone();
        let q = |t: &str| {
            crate::units::Quantity::from_json_as(
                &json!(t),
                crate::units::Field::Angle,
                &crate::expr::no_parameters,
            )
            .unwrap()
        };
        m.angle = Some(q("20 deg"));
        m.limits = Some(crate::doc::mate::Limits {
            angle: Some(crate::doc::mate::Range {
                min: Some(q("-6 deg")),
                max: Some(q("6 deg")),
            }),
            distance: None,
        });
        let e = out_of_limits(&id("m1"), &m).unwrap();
        assert_eq!(e.code, Code::MateOutOfLimits);
        assert_eq!(e.details["limit"], "max");
        m.angle = Some(q("-366 deg"));
        // -366° reads as -6° about the range's middle: within.
        assert!(out_of_limits(&id("m1"), &m).is_none());
    }

    #[test]
    fn an_assemblys_occurrences_are_counted_without_gathering_them() {
        let (dir, mut s) = hinged();
        add_in(
            dir.path(),
            "frame",
            "ring",
            "instance_pattern",
            json!({"form": "circular", "instances": ["pin"], "axis": "z", "count": 4,
                   "angle": "360 deg"}),
        );
        s.refresh().unwrap();
        let r = s.rebuilt(&id("frame")).unwrap();
        let gathered = crate::assembly::Model::of_assembly(r).occurrences.len();
        assert_eq!(gathered, 5, "the base, the pin and three copies");
        assert_eq!(crate::assembly::Model::count_of_assembly(r), gathered);
    }

    #[test]
    fn a_write_reaches_every_assembly_placing_its_part_nearest_first() {
        use crate::testing::fresh;
        let (_dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "a"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "a", "type": "box", "id": "x", "params": {"x": 1, "y": 2, "z": 3}}),
        )
        .unwrap();
        for (asm, places) in [
            ("s1", vec!["a"]),
            ("s2", vec!["a"]),
            ("top", vec!["s1", "s2"]),
        ] {
            call(
                &mut s,
                "part.create",
                json!({"part": asm, "kind": "assembly"}),
            )
            .unwrap();
            for (n, of) in places.into_iter().enumerate() {
                call(
                    &mut s,
                    "feature.add",
                    json!({"part": asm, "type": "instance", "id": format!("i{n}"), "of": of}),
                )
                .unwrap();
            }
        }
        let ids = |v: Vec<Id>| v.iter().map(|i| i.to_string()).collect::<Vec<_>>();
        let part = |p: &str| Id::parse(p, "part").unwrap();
        assert_eq!(ids(reached(s.project(), &part("a"))), ["s1", "s2", "top"]);
        assert_eq!(ids(reached(s.project(), &part("s2"))), ["s2", "top"]);
        assert_eq!(ids(reached(s.project(), &part("top"))), ["top"]);
    }

    /// Writes feature `fid` (`v`, an assembly feature's fields) into
    /// assembly `asm`, listed last.
    pub(crate) fn add_in(root: &Path, asm: &str, fid: &str, ty: &str, mut v: Value) {
        v["format"] = json!(4);
        v["kind"] = json!("ryucad.feature");
        v["type"] = json!(ty);
        write_json(&feature_path(root, &id(asm), &id(fid)), &v).unwrap();
        let p = part_path(root, &id(asm));
        let mut list = PartFile::from_json(
            &crate::doc::canonical::parse(&std::fs::read_to_string(&p).unwrap()).unwrap(),
        )
        .unwrap();
        list.features.push(id(fid));
        write_json(&p, &list.to_json()).unwrap();
    }

    /// The name of the planar face of `part`'s solid `solid` facing `n`.
    pub(crate) fn face(s: &mut Session, part: &str, solid: &str, n: [f64; 3]) -> String {
        let body = call(s, "inspect", json!({"part": part, "feature": solid})).unwrap()["bodies"]
            [0]
        .clone();
        face_along(&body, n)
    }

    /// `frame` with the plate fixed at the origin and the bolt 50 mm off,
    /// and a revolute standing the bolt's foot on the plate's top, 20 mm
    /// along and 10 mm across.
    pub(crate) fn hinged() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = project();
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        let r = dir.path();
        place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
        let base = feature_path(r, &id("frame"), &id("base"));
        let mut v = crate::doc::canonical::parse(&std::fs::read_to_string(&base).unwrap()).unwrap();
        v["fixed"] = json!(true);
        write_json(&base, &v).unwrap();
        place_in(
            r,
            "frame",
            "pin",
            "bolt",
            json!("working"),
            [0.05, 0.0, 0.0],
        );
        add_in(
            r,
            "frame",
            "m1",
            "mate",
            json!({"form": "revolute",
                   "a": {"instance": ["base"], "at": {"feature": "slab", "name": top},
                         "offset": {"origin": ["20 mm", "10 mm", "0 mm"]}},
                   "b": {"instance": ["pin"], "at": {"feature": "shank", "name": foot},
                         "offset": {"flip": true}}}),
        );
        s.refresh().unwrap();
        (dir, s)
    }

    fn occurrence_origin(s: &mut Session, asm: &str, path: &str) -> [f64; 3] {
        let r = s.rebuilt(&id(asm)).unwrap().clone();
        let m = crate::assembly::Model::of_assembly(&r);
        let o = m
            .occurrences
            .iter()
            .find(|o| crate::assembly::path_text(&o.path) == path)
            .unwrap_or_else(|| panic!("no occurrence {path}"));
        let t = o.pose.translation_part();
        [t.x, t.y, t.z]
    }

    /// Occurrence `path` of `asm` is at `want`.
    pub(crate) fn near_pose(s: &mut Session, asm: &str, path: &str, want: [f64; 3]) {
        near(occurrence_origin(s, asm, path), want);
    }

    fn near(a: [f64; 3], b: [f64; 3]) {
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 1e-9, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn a_connector_at_a_datum_takes_its_frame() {
        let (_dir, mut s) = project();
        // The bolt's datum plane 4 mm up its own z.
        call(
            &mut s,
            "feature.add",
            json!({"part": "bolt", "type": "plane", "id": "d", "by": "offset", "from": "xy",
                   "distance": 4}),
        )
        .unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        for (i, of, fixed) in [("base", "plate", true), ("pin", "bolt", false)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "pair", "type": "instance", "id": i, "of": of, "fixed": fixed}),
            )
            .unwrap();
        }
        // `pair/pin/d`: the last step is a datum of the part `pin` places.
        let m = call(
            &mut s,
            "feature.add",
            json!({"part": "pair", "type": "mate", "id": "m", "form": "fastened",
                   "a": "pair/base", "b": "pair/pin/d"}),
        )
        .unwrap();
        assert_eq!(m["feature"]["b"]["text"], "pair/pin/d", "{m}");
        let f = s.project().part(&id("pair")).unwrap().features[&id("m")]
            .clone()
            .unwrap();
        let crate::doc::files::Feature::Mate(mate) = f else {
            panic!("a mate")
        };
        assert_eq!(mate.b.at, crate::doc::mate::At::Datum(id("d")));
        assert_eq!(mate.b.rest, Vec::<Id>::new());
        // The datum's frame on the base's origin: the bolt 4 mm down.
        near_pose(&mut s, "pair", "pin", [0.0, 0.0, -0.004]);
        // A last step that isn't a datum stays an instance's, which
        // doesn't resolve.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "pair", "type": "mate", "form": "fastened",
                   "a": "pair/base", "b": "pair/pin/nope"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e}");
    }

    #[test]
    fn a_connector_at_a_coordinate_system_takes_its_frame() {
        let (_dir, mut s) = project();
        // The bolt's system 4 mm up its z and turned a quarter about it.
        call(
            &mut s,
            "feature.add",
            json!({"part": "bolt", "type": "coordinate_system", "id": "cs", "by": "offset",
                   "from": "world", "translate": ["0 mm", "0 mm", "4 mm"],
                   "rotate": [{"about": "z", "angle": "90 deg"}]}),
        )
        .unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        for (i, of, fixed) in [("base", "plate", true), ("pin", "bolt", false)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "pair", "type": "instance", "id": i, "of": of, "fixed": fixed}),
            )
            .unwrap();
        }
        call(
            &mut s,
            "feature.add",
            json!({"part": "pair", "type": "mate", "id": "m", "form": "fastened",
                   "a": "pair/base", "b": "pair/pin/cs"}),
        )
        .unwrap();
        // The system's frame on the base's origin: the bolt 4 mm down and
        // turned back a quarter, its x along the world's -y.
        near_pose(&mut s, "pair", "pin", [0.0, 0.0, -0.004]);
        let r = s.rebuilt(&id("pair")).unwrap().clone();
        let m = crate::assembly::Model::of_assembly(&r);
        let o = m
            .occurrences
            .iter()
            .find(|o| crate::assembly::path_text(&o.path) == "pin")
            .unwrap();
        let x = o
            .pose
            .apply_vector(ryukei::geom::Vector3::new(1.0, 0.0, 0.0));
        near([x.x, x.y, x.z], [0.0, -1.0, 0.0]);
    }

    #[test]
    fn a_slider_along_x_moves_its_body_along_the_connectors_x() {
        let (_dir, mut s) = project();
        // The base turned a quarter about z: its x is the world's y.
        for (i, of, fixed, x) in [
            ("base", "plate", true, [0, 1, 0]),
            ("pin", "bolt", false, [1, 0, 0]),
        ] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": i, "of": of, "fixed": fixed,
                       "placement": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": x}}),
            )
            .unwrap();
        }
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m", "form": "slider",
                   "a": "frame/base", "b": "frame/pin", "axis": "x", "distance": "12 mm"}),
        )
        .unwrap();
        near_pose(&mut s, "frame", "pin", [0.0, 0.012, 0.0]);
        // Along y it goes the base's y: the world's -x.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m", "axis": "y"}),
        )
        .unwrap();
        near_pose(&mut s, "frame", "pin", [-0.012, 0.0, 0.0]);
        // The report's frames are the turned ones: a's z along the base's y.
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        let crate::rebuild::Output::Mate(m) = r.output(&id("m")).unwrap() else {
            panic!("a mate")
        };
        near(m.a.axis(2), [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_connector_at_a_subassemblys_own_frame() {
        let (dir, mut s) = project();
        call(
            &mut s,
            "part.create",
            json!({"part": "stage", "kind": "assembly"}),
        )
        .unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "machine", "kind": "assembly"}),
        )
        .unwrap();
        place_in(
            dir.path(),
            "stage",
            "r",
            "plate",
            json!("working"),
            [0.0, 0.0, 0.0],
        );
        place_in(
            dir.path(),
            "machine",
            "yl",
            "stage",
            json!("working"),
            [0.3, 0.0, 0.0],
        );
        s.refresh().unwrap();
        for (i, of, fixed) in [
            ("machine", "machine", true),
            ("car", "bolt", false),
            ("cap", "bolt", false),
        ] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": i, "of": of, "fixed": fixed}),
            )
            .unwrap();
        }
        // A nested subassembly's frame: 300 mm along x, then 10 mm up.
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m1", "form": "fastened",
                   "a": "frame/machine/yl", "a_offset": {"origin": ["0 mm", "0 mm", "10 mm"]},
                   "b": "frame/car"}),
        )
        .unwrap();
        near_pose(&mut s, "frame", "car", [0.3, 0.0, 0.01]);
        // A top-level subassembly's frame: its own origin.
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m2", "form": "fastened",
                   "a": "frame/machine", "a_offset": {"origin": ["0 mm", "5 mm", "0 mm"]},
                   "b": "frame/cap"}),
        )
        .unwrap();
        near_pose(&mut s, "frame", "cap", [0.0, 0.005, 0.0]);
        // An entity under a path ending at an assembly is refused, saying why.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "form": "fastened",
                   "a": "frame/machine/yl/slab/0123456789abcdef0123456789abcdef",
                   "b": "frame/cap"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e}");
        assert!(e.message.contains("an assembly"), "{e}");
    }

    #[test]
    fn mates_move_instances_and_report_their_freedom() {
        let (_dir, mut s) = hinged();
        near(
            occurrence_origin(&mut s, "frame", "pin"),
            [0.02, 0.01, 0.005],
        );
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        let solve = r.solve.as_ref().expect("a solve");
        assert!(solve.report.converged);
        assert_eq!(solve.moved, [id("pin")]);
        let w = r.warnings(&id("frame"));
        assert_eq!(w[0]["code"], "assembly_stale");
        assert_eq!(w[0]["instances"], json!(["pin"]));
        let v = solve.to_json();
        assert_eq!(v["state"], "under");
        assert_eq!(v["dof"], 1);
        assert_eq!(v["mates"]["m1"], "well");
        assert_eq!(v["instances"]["base"]["dof"], 0);
        let pin = &v["instances"]["pin"];
        assert_eq!((&pin["state"], &pin["dof"]), (&json!("under"), &json!(1)));
        assert_eq!(pin["free"]["rotate"][0]["axis"], json!([0.0, 0.0, 1.0]));
        let through = &pin["free"]["rotate"][0]["through_m"];
        assert!((through[0].as_f64().unwrap() - 0.02).abs() < 1e-9);
        // The rebuild report says so too.
        let rep = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        let part = &rep["parts"][0];
        assert_eq!(part["solve"]["stale"], true);
        let m1 = part["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "m1")
            .unwrap();
        assert_eq!(m1["mate"]["state"], "well");
        let pin = part["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "pin")
            .unwrap();
        assert_eq!(pin["instance"]["solve"]["dof"], 1);
    }

    /// #770: a revolute between a hole's bore (its frame down the drill)
    /// and a bolt's side (its frame up) leaves the bolt upright.
    #[test]
    fn a_revolute_on_a_holes_bore_keeps_the_part_upright() {
        let (_dir, mut s) = project();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "sketch", "id": "top",
                   "placement": {"origin": [0, 0, 5]}}),
        )
        .unwrap();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "plate", "sketch": "top", "ops": [
                {"op": "add", "id": "p1", "type": "point", "at": [20, 10]},
                {"op": "add", "type": "fix", "a": "p1"}]}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "hole", "id": "h", "sketch": "top",
                   "points": ["p1"], "diameter": 6, "depth": "through_all"}),
        )
        .unwrap();
        let cylinder = |s: &mut Session, part: &str, solid: &str| -> (String, f64) {
            let body =
                call(s, "inspect", json!({"part": part, "feature": solid})).unwrap()["bodies"][0]
                    .clone();
            let f = body["faces"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["surface"]["type"] == "cylinder")
                .unwrap_or_else(|| panic!("no cylindrical face in {body}"))
                .clone();
            (
                f["name"].as_str().unwrap().to_owned(),
                f["surface"]["frame"]["z"][2].as_f64().unwrap(),
            )
        };
        // The plate as the hole leaves it (its solid is still slab's).
        let (bore, bore_z) = cylinder(&mut s, "plate", "h");
        let (side, side_z) = cylinder(&mut s, "bolt", "shank");
        // The case #770 turned over: frames pointing opposite ways.
        assert!(bore_z < 0.0 && side_z > 0.0, "{bore_z} {side_z}");
        for (i, of, fixed) in [("base", "plate", true), ("pin", "bolt", false)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": i, "of": of, "fixed": fixed}),
            )
            .unwrap();
        }
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m1", "form": "revolute",
                   "a": format!("frame/base/slab/{bore}"),
                   "b": format!("frame/pin/shank/{side}")}),
        )
        .unwrap();
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        let m = crate::assembly::Model::of_assembly(&r);
        let pin = m
            .occurrences
            .iter()
            .find(|o| crate::assembly::path_text(&o.path) == "pin")
            .expect("the pin");
        let z = pin
            .pose
            .apply_vector(ryukei::geom::Vector3::new(0.0, 0.0, 1.0));
        assert!(z.z > 0.5, "the bolt was turned over: its z is {z:?}");
        let t = pin.pose.translation_part();
        assert!(
            (t.x - 0.02).abs() < 1e-9 && (t.y - 0.01).abs() < 1e-9,
            "{t:?}"
        );
    }

    /// #2514: a cylindrical face's connector is the foot of its part's
    /// origin on its axis, wherever the face starts; the offsets the mate
    /// help and the skill give, or the end circles, bring the ends
    /// together. The issue's bore (from x = -30 mm, 6 mm off in y) and
    /// shaft (from x = -40 mm).
    #[test]
    fn a_cylinders_connector_is_level_with_its_parts_origin() {
        let (_dir, mut s) = project();
        let mut faces = Vec::new();
        for (part, solid, r, start, y) in
            [("bored", "tube", 6, -30, 6), ("shaft", "rod", 5, -40, 0)]
        {
            call(&mut s, "part.create", json!({"part": part})).unwrap();
            call(
                &mut s,
                "feature.add",
                json!({"part": part, "type": "cylinder", "id": solid,
                       "params": {"radius": r, "height": 30},
                       "placement": {"origin": [start, y, 0], "z": [1, 0, 0], "x": [0, 0, 1]}}),
            )
            .unwrap();
            let v = call(&mut s, "inspect", json!({"part": part, "feature": solid})).unwrap();
            let body = &v["bodies"][0];
            let side = body["faces"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["surface"]["type"] == "cylinder")
                .unwrap()["name"]
                .as_str()
                .unwrap()
                .to_owned();
            let end = body["edges"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| {
                    let x = e["curve"]["frame"]["origin"][0].as_f64();
                    e["curve"]["type"] == "circle"
                        && x.is_some_and(|x| (x - f64::from(start) * 1e-3).abs() < 1e-9)
                })
                .unwrap_or_else(|| panic!("no circle at the start in {body}"))["name"]
                .as_str()
                .unwrap()
                .to_owned();
            faces.push((side, end));
        }
        for (i, of, fixed) in [("base", "bored", true), ("pin", "shaft", false)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": i, "of": of, "fixed": fixed}),
            )
            .unwrap();
        }
        let at = |z: &str| json!({"origin": ["0 mm", "0 mm", z]});
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m1", "form": "revolute",
                   "a": format!("frame/base/tube/{}", faces[0].0),
                   "b": format!("frame/pin/rod/{}", faces[1].0)}),
        )
        .unwrap();
        near(occurrence_origin(&mut s, "frame", "pin"), [0.0, 0.006, 0.0]);
        let rep = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        let m1 = rep["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "m1")
            .unwrap();
        for c in ["a", "b"] {
            let o = &m1["mate"]["frames"][c]["origin_m"];
            near([0, 1, 2].map(|k| o[k].as_f64().unwrap()), [0.0, 0.006, 0.0]);
        }
        // The ends brought together by the offsets.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1",
                   "a_offset": at("-30 mm"), "b_offset": at("-40 mm")}),
        )
        .unwrap();
        near(
            occurrence_origin(&mut s, "frame", "pin"),
            [0.01, 0.006, 0.0],
        );
        // And by the circles there, with no offset.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "a_offset": {}, "b_offset": {},
                   "a": format!("frame/base/tube/{}", faces[0].1),
                   "b": format!("frame/pin/rod/{}", faces[1].1)}),
        )
        .unwrap();
        near(
            occurrence_origin(&mut s, "frame", "pin"),
            [0.01, 0.006, 0.0],
        );
    }

    /// `project`'s empty assembly with a fixed `base`, a `rod` and a `far`
    /// in it, all at the origin.
    fn rods() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = project();
        for i in ["base", "rod", "far"] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": i, "of": "plate",
                       "fixed": i == "base"}),
            )
            .unwrap();
        }
        (dir, s)
    }

    /// A ball mate between points along x of two instances of `rods`.
    fn ball(id: &str, a: (&str, &str), b: (&str, &str)) -> Value {
        let at = |x: &str| json!({"origin": [x, "0 mm", "0 mm"]});
        json!({"part": "frame", "type": "mate", "id": id, "form": "ball",
               "a": format!("frame/{}", a.0), "a_offset": at(a.1),
               "b": format!("frame/{}", b.0), "b_offset": at(b.1)})
    }

    #[test]
    fn a_mate_half_a_turn_from_holding_is_taken_in_either_order() {
        // The rod's 100 mm along -x is to meet the base's along x.
        let first = ball("m1", ("base", "0 mm"), ("rod", "0 mm"));
        let second = ball("m2", ("base", "100 mm"), ("rod", "-100 mm"));
        let check = |s: &mut Session| {
            let r = s.rebuilt(&id("frame")).unwrap();
            let solve = r.solve.as_ref().unwrap();
            assert!(solve.report.converged && !solve.stale(), "{solve:?}");
        };
        for order in [[&first, &second], [&second, &first]] {
            let (_dir, mut s) = rods();
            for m in order {
                call(&mut s, "feature.add", m.clone()).unwrap();
                check(&mut s);
            }
        }
        // One that can't hold with the first is refused as it was.
        let (_dir, mut s) = rods();
        call(&mut s, "feature.add", first).unwrap();
        let far = ball("m2", ("base", "110 mm"), ("rod", "-100 mm"));
        let e = call(&mut s, "feature.add", far).unwrap_err();
        assert_eq!(e.code, Code::AssemblyOverconstrained);
        assert_eq!(e.details["conflicting"], json!([["m1", "m2"]]));
    }

    #[test]
    fn a_move_that_could_hold_only_by_a_half_turn_solves_free_as_before() {
        let (_dir, mut s) = rods();
        for m in [
            ball("m1", ("base", "0 mm"), ("rod", "0 mm")),
            ball("m2", ("rod", "100 mm"), ("far", "100 mm")),
        ] {
            call(&mut s, "feature.add", m).unwrap();
        }
        for component in [false, true] {
            // `far`'s point goes to -100 mm: the rod reaches it only
            // turned half round.
            let v = call(
                &mut s,
                "assembly.solve",
                json!({"part": "frame", "component": component,
                       "moves": [{"instance": "far", "translate": ["-200 mm", "0 mm", "0 mm"]}]}),
            )
            .unwrap();
            assert_eq!(
                (&v["converged"], &v["held"]),
                (&json!(true), &json!(false)),
                "{component}: {v}"
            );
        }
    }

    /// The rod's mates are a little over a tolerance apart, so it settles
    /// with both just within theirs: that holds, and the part moved stays
    /// where it was put.
    #[test]
    fn a_move_held_just_within_tolerance_is_held() {
        for over in ["12", "14", "16", "18"] {
            let (_dir, mut s) = rods();
            for m in [
                ball("m1", ("far", "0 mm"), ("rod", "0 mm")),
                ball(
                    "m2",
                    ("far", "100 mm"),
                    ("rod", &format!("100.000000{over} mm")),
                ),
            ] {
                call(&mut s, "feature.add", m).unwrap();
            }
            for component in [false, true] {
                let v = call(
                    &mut s,
                    "assembly.solve",
                    json!({"part": "frame", "component": component,
                           "moves": [{"instance": "far", "translate": ["10 mm", "20 mm", "30 mm"]}]}),
                )
                .unwrap();
                assert_eq!(
                    (&v["converged"], &v["held"]),
                    (&json!(true), &json!(true)),
                    "{over} {component}: {v}"
                );
            }
        }
    }

    #[test]
    fn solved_poses_written_back_hold_as_stored() {
        let (dir, mut s) = hinged();
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        let before = crate::assembly::Model::of_assembly(&r).hash;
        // Store the pin where the solve put it.
        let p = r
            .features
            .iter()
            .find(|(f, _)| f.as_str() == "pin")
            .and_then(|(_, o)| o.as_ref().ok()?.instance())
            .unwrap()
            .clone();
        let path = feature_path(dir.path(), &id("frame"), &id("pin"));
        let mut v = crate::doc::canonical::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["pose"] = crate::assembly::rigid_pose(&p.pose).to_json();
        write_json(&path, &v).unwrap();
        s.refresh().unwrap();
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        assert!(!r.solve.as_ref().unwrap().stale());
        assert!(r.warnings(&id("frame")).is_empty());
        assert_eq!(crate::assembly::Model::of_assembly(&r).hash, before);
    }

    #[test]
    fn mates_that_cant_hold_leave_their_instances_where_they_were() {
        let (dir, mut s) = hinged();
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        // The same foot on the same face 5 mm further along.
        add_in(
            dir.path(),
            "frame",
            "m2",
            "mate",
            json!({"form": "revolute",
                   "a": {"instance": ["base"], "at": {"feature": "slab", "name": top},
                         "offset": {"origin": ["25 mm", "10 mm", "0 mm"]}},
                   "b": {"instance": ["pin"], "at": {"feature": "shank", "name": foot},
                         "offset": {"flip": true}}}),
        );
        s.refresh().unwrap();
        near(occurrence_origin(&mut s, "frame", "pin"), [0.05, 0.0, 0.0]);
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        for m in ["m1", "m2"] {
            let e = r
                .features
                .iter()
                .find(|(f, _)| f.as_str() == m)
                .unwrap()
                .1
                .as_ref()
                .unwrap_err();
            assert_eq!(e.code, Code::AssemblyUnsolved);
            assert_eq!(e.details["conflicting"], json!([["m1", "m2"]]));
        }
        assert_eq!(
            r.solve.as_ref().unwrap().to_json()["instances"]["pin"]["state"],
            "failing"
        );
    }

    #[test]
    fn connectors_that_dont_resolve_fail_their_mate_alone() {
        let (dir, mut s) = hinged();
        // A name the plate doesn't have, and an instance the assembly
        // doesn't list.
        add_in(
            dir.path(),
            "frame",
            "m2",
            "mate",
            json!({"form": "ball",
                   "a": {"instance": ["base"], "at": {"feature": "slab", "name": "0123456789abcdef0123456789abcdef"}},
                   "b": {"instance": ["pin"], "at": "origin"}}),
        );
        add_in(
            dir.path(),
            "frame",
            "m3",
            "mate",
            json!({"form": "ball",
                   "a": {"instance": ["base"], "at": "origin"},
                   "b": {"instance": ["nut"], "at": "origin"}}),
        );
        s.refresh().unwrap();
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        let err = |m: &str| {
            r.features
                .iter()
                .find(|(f, _)| f.as_str() == m)
                .unwrap()
                .1
                .as_ref()
                .unwrap_err()
                .clone()
        };
        let e = err("m2");
        assert_eq!(e.code, Code::ReferenceUnresolved);
        assert_eq!(
            (&e.details["role"], &e.details["part"]),
            (&json!("a"), &json!("plate"))
        );
        assert_eq!(err("m3").code, Code::NotFound);
        // The hinge still holds the pin.
        near(
            occurrence_origin(&mut s, "frame", "pin"),
            [0.02, 0.01, 0.005],
        );
    }

    /// [`hinged`] with a second mate, `m2`, on a face name the plate
    /// doesn't have: it fails while `m1` still holds the pin.
    pub(crate) fn hinged_with_failing_mate() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = hinged();
        add_in(
            dir.path(),
            "frame",
            "m2",
            "mate",
            json!({"form": "ball",
                   "a": {"instance": ["base"], "at": {"feature": "slab", "name": "0123456789abcdef0123456789abcdef"}},
                   "b": {"instance": ["pin"], "at": "origin"}}),
        );
        s.refresh().unwrap();
        (dir, s)
    }

    /// The `mate_failing` warnings in answer `v`, as `<assembly>/<mate>`.
    fn failing_in(v: &Value) -> Vec<String> {
        v["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["code"] == "mate_failing")
            .map(|w| {
                format!(
                    "{}/{}",
                    w["part"].as_str().unwrap(),
                    w["feature"].as_str().unwrap()
                )
            })
            .collect()
    }

    #[test]
    fn a_failing_mate_is_reported_wherever_its_assembly_is() {
        // Issue #155.
        let (_dir, mut s) = hinged_with_failing_mate();
        // assembly.solve lists it as failing, with its error.
        let v = call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
        assert_eq!(v["solve"]["mates"]["m1"], "well", "{v}");
        assert_eq!(v["solve"]["mates"]["m2"], "failing", "{v}");
        assert_eq!(
            v["solve"]["errors"]["m2"]["code"], "reference_unresolved",
            "{v}"
        );
        assert!(v["solve"]["errors"].get("m1").is_none(), "{v}");
        // So does a preview of a drag.
        let turn = json!({"part": "frame", "component": true,
                          "moves": [{"instance": "pin", "axis": [0, 0, 1], "angle": "90 deg"}]});
        let v = call(&mut s, "assembly.solve", turn).unwrap();
        assert_eq!(v["solve"]["mates"]["m2"], "failing", "{v}");
        // The tree and interference warn of it, interference saying where
        // its poses come from.
        let v = call(&mut s, "assembly.tree", json!({"part": "frame"})).unwrap();
        assert_eq!(failing_in(&v), ["frame/m2"], "{v}");
        let v = call(&mut s, "interference", json!({"part": "frame"})).unwrap();
        assert_eq!(failing_in(&v), ["frame/m2"], "{v}");
        let msg = v["warnings"][0]["message"].as_str().unwrap();
        assert!(msg.contains("m2") && msg.contains("interference"), "{msg}");
        // Driving the assembly warns too.
        let v = call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "angle": "30 deg"}),
        )
        .unwrap();
        assert_eq!(failing_in(&v), ["frame/m2"], "{v}");
        // With nothing failing, nothing warns.
        call(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "m2"}),
        )
        .unwrap();
        let v = call(&mut s, "assembly.tree", json!({"part": "frame"})).unwrap();
        assert!(v.get("warnings").is_none(), "{v}");
        let v = call(&mut s, "interference", json!({"part": "frame"})).unwrap();
        assert!(v.get("warnings").is_none(), "{v}");
        let v = call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "angle": "40 deg"}),
        )
        .unwrap();
        assert!(v.get("warnings").is_none(), "{v}");
        let v = call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
        assert!(v["solve"].get("errors").is_none(), "{v}");
    }

    #[test]
    fn the_edit_that_breaks_a_mate_warns_of_it() {
        // Issue #155: the slot grown into a skim over the plate's whole
        // top takes away the face m1 stands on. (A slot across the top
        // only splits it, both pieces on its plane, and m1 follows the
        // first: design 447.)
        let (_dir, mut s) = hinged();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "box", "id": "slot",
                   "params": {"x": 4, "y": 4, "z": 10}, "operation": "cut", "targets": ["slab"],
                   "placement": {"origin": [70, -2, -1]}}),
        )
        .unwrap();
        assert!(result_of(&mut s, "frame", "m1").is_ok());
        let v = call(
            &mut s,
            "feature.edit",
            json!({"part": "plate", "id": "slot", "params": {"x": 200, "y": 200, "z": 2},
                   "placement": {"origin": [-50, -50, 4], "z": [0, 0, 1], "x": [1, 0, 0]}}),
        )
        .unwrap();
        assert!(result_of(&mut s, "frame", "m1").is_err());
        assert_eq!(failing_in(&v), ["frame/m1"], "{v}");
    }

    /// Feature `fid`'s result in `asm`'s rebuild.
    fn result_of(s: &mut Session, asm: &str, fid: &str) -> Result<Output> {
        let r = s.rebuilt(&id(asm)).unwrap().clone();
        r.features
            .iter()
            .find(|(f, _)| f.as_str() == fid)
            .unwrap_or_else(|| panic!("no feature {fid}"))
            .1
            .clone()
    }

    /// Feature `fid` of `asm` failed with `code`, its details holding
    /// `want`'s keys.
    fn fails_with(s: &mut Session, asm: &str, fid: &str, code: Code, want: Value) {
        let e = result_of(s, asm, fid).expect_err(fid);
        assert_eq!(e.code, code, "{fid}: {e:?}");
        assert_eq!(e.details["feature"], fid, "{e:?}");
        for (k, v) in want.as_object().unwrap() {
            assert_eq!(&e.details[k], v, "{fid}'s {k}: {e:?}");
        }
    }

    /// Mate `fid` of `asm` built, in state `state`.
    fn mate_is(s: &mut Session, asm: &str, fid: &str, state: ryumate::MateState) {
        match result_of(s, asm, fid) {
            Ok(Output::Mate(m)) => assert_eq!(m.state, state, "{fid}"),
            other => panic!("{fid}: {other:?}"),
        }
    }

    #[test]
    fn a_value_the_solver_cant_take_fails_its_own_feature_alone() {
        let (dir, mut s) = hinged();
        let r = dir.path();
        // A connector offset past the size box, a distance past the
        // longest a mate drives, and a pattern spaced past it.
        add_in(
            r,
            "frame",
            "far",
            "mate",
            json!({"form": "planar",
                   "a": {"instance": ["base"], "at": "origin",
                         "offset": {"origin": ["600000 mm", "0 mm", "0 mm"]}},
                   "b": {"instance": ["pin"], "at": "origin"}}),
        );
        add_in(
            r,
            "frame",
            "long",
            "mate",
            json!({"form": "planar", "distance": "2000 m",
                   "a": {"instance": ["base"], "at": "origin"},
                   "b": {"instance": ["pin"], "at": "origin"}}),
        );
        add_in(
            r,
            "frame",
            "row",
            "instance_pattern",
            json!({"form": "linear", "instances": ["pin"], "direction": "x",
                   "spacing": "2000 m", "count": 2}),
        );
        s.refresh().unwrap();
        fails_with(
            &mut s,
            "frame",
            "far",
            Code::InvalidParam,
            json!({"param": "a"}),
        );
        fails_with(
            &mut s,
            "frame",
            "long",
            Code::InvalidParam,
            json!({"param": "distance"}),
        );
        fails_with(
            &mut s,
            "frame",
            "row",
            Code::InvalidParam,
            json!({"param": "spacing"}),
        );
        // The rest solves as before.
        mate_is(&mut s, "frame", "m1", ryumate::MateState::Well);
        near_pose(&mut s, "frame", "pin", [0.02, 0.01, 0.005]);
    }

    #[test]
    fn copies_and_instances_the_solve_puts_past_the_size_box_fail() {
        let (dir, mut s) = hinged();
        let r = dir.path();
        // Copies 200 m apart along x: the fourth would be 600 m out.
        add_in(
            r,
            "frame",
            "row",
            "instance_pattern",
            json!({"form": "linear", "instances": ["pin"], "direction": "x",
                   "spacing": "200000 mm", "count": 4}),
        );
        s.refresh().unwrap();
        fails_with(
            &mut s,
            "frame",
            "row",
            Code::InvalidParam,
            json!({"copy": [3, 0], "seed": "pin"}),
        );
        mate_is(&mut s, "frame", "m1", ryumate::MateState::Well);
        // A mate on a copy that can be placed is fine; one on a copy that
        // can't fails, naming it.
        add_in(
            r,
            "frame",
            "ring",
            "instance_pattern",
            json!({"form": "linear", "instances": ["base"], "direction": "x",
                   "spacing": "200000 mm", "count": 4}),
        );
        place_in(r, "frame", "cap", "bolt", json!("working"), [0.0, 0.0, 0.1]);
        add_in(
            r,
            "frame",
            "m2",
            "mate",
            json!({"form": "fastened",
                   "a": {"instance": ["ring:3", "base"], "at": "origin"},
                   "b": {"instance": ["cap"], "at": "origin"}}),
        );
        s.refresh().unwrap();
        let e = result_of(&mut s, "frame", "m2").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert_eq!(
            e.details["unplaced"], "copy [3, 0] of base in ring",
            "{e:?}"
        );
        near_pose(&mut s, "frame", "cap", [0.0, 0.0, 0.1]);
        // A fastened mate that puts the pin 900 m out, with frames each
        // inside the box: the pin stays where it was, failing, and so does
        // its mate.
        let m1 = feature_path(r, &id("frame"), &id("m1"));
        let mut v = crate::doc::canonical::parse(&std::fs::read_to_string(&m1).unwrap()).unwrap();
        v["form"] = json!("fastened");
        v["a"] = json!({"instance": ["base"], "at": "origin",
                        "offset": {"origin": ["450 m", "0 m", "0 m"]}});
        v["b"] = json!({"instance": ["pin"], "at": "origin",
                        "offset": {"origin": ["-450 m", "0 m", "0 m"]}});
        write_json(&m1, &v).unwrap();
        s.refresh().unwrap();
        let e = result_of(&mut s, "frame", "m1").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert_eq!(e.details["unplaced"], "pin", "{e:?}");
        near_pose(&mut s, "frame", "pin", [0.05, 0.0, 0.0]);
        let built = s.rebuilt(&id("frame")).unwrap().clone();
        let solve = built.solve.as_ref().expect("a solve");
        assert!(!solve.report.converged);
        assert!(!solve.moved.contains(&id("pin")));
        assert_eq!(solve.to_json()["instances"]["pin"]["state"], "failing");
    }

    #[test]
    fn patterns_place_copies_that_mates_can_name() {
        let (dir, mut s) = hinged();
        let r = dir.path();
        // Four pins round the plate's z axis, a quarter turn apart.
        add_in(
            r,
            "frame",
            "ring",
            "instance_pattern",
            json!({"form": "circular", "instances": ["pin"], "axis": "z", "count": 4,
                   "angle": "360 deg"}),
        );
        place_in(r, "frame", "cap", "bolt", json!("working"), [0.0, 0.0, 0.1]);
        // Turned a little off the copy, as an agent might leave it.
        let cap = feature_path(r, &id("frame"), &id("cap"));
        let mut v = crate::doc::canonical::parse(&std::fs::read_to_string(&cap).unwrap()).unwrap();
        v["pose"]["x"] = json!([-0.9, 0.1, 0.0]);
        write_json(&cap, &v).unwrap();
        // A cap fastened 20 mm up on copy 2: half a turn round, it is at
        // (-20, -10) mm.
        add_in(
            r,
            "frame",
            "m2",
            "mate",
            json!({"form": "fastened",
                   "a": {"instance": ["ring:2", "pin"], "at": "origin",
                         "offset": {"origin": ["0 mm", "0 mm", "20 mm"]}},
                   "b": {"instance": ["cap"], "at": "origin"}}),
        );
        s.refresh().unwrap();
        near(
            occurrence_origin(&mut s, "frame", "ring:1/pin"),
            [-0.01, 0.02, 0.005],
        );
        near(
            occurrence_origin(&mut s, "frame", "ring:2/pin"),
            [-0.02, -0.01, 0.005],
        );
        near(
            occurrence_origin(&mut s, "frame", "cap"),
            [-0.02, -0.01, 0.025],
        );
        let rep = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        let ring = rep["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "ring")
            .unwrap()
            .clone();
        assert_eq!(ring["copies"].as_array().unwrap().len(), 3);
        assert_eq!(ring["copies"][0]["copy"], "ring:1");
        // A copy the pattern doesn't place.
        let m2 = feature_path(r, &id("frame"), &id("m2"));
        let mut v = crate::doc::canonical::parse(&std::fs::read_to_string(&m2).unwrap()).unwrap();
        v["a"]["instance"] = json!(["ring:7", "pin"]);
        write_json(&m2, &v).unwrap();
        s.refresh().unwrap();
        let r = s.rebuilt(&id("frame")).unwrap().clone();
        let e = r
            .features
            .iter()
            .find(|(f, _)| f.as_str() == "m2")
            .unwrap()
            .1
            .as_ref()
            .unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        // An instance a mate names can't be deleted.
        let e = call(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "pin"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::HasDependents);
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::tests::{face, near_pose};
    use crate::assembly::tests::project;
    use crate::error::Code;
    use crate::testing::call;
    use serde_json::json;

    #[test]
    fn limits_are_written_edited_and_cleared() {
        let (dir, mut s) = super::tests::hinged();
        let read = |dir: &std::path::Path| {
            crate::doc::canonical::parse(
                &std::fs::read_to_string(crate::doc::project::feature_path(
                    dir,
                    &crate::assembly::tests::id("frame"),
                    &crate::assembly::tests::id("m1"),
                ))
                .unwrap(),
            )
            .unwrap()
        };
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1",
             "limits": {"angle": {"min": "-6 deg", "max": "6 deg"}}}),
        )
        .unwrap();
        let v = read(dir.path());
        assert_eq!(v["format"], crate::doc::mate::LIMITS_FORMAT);
        assert_eq!(
            v["limits"],
            json!({"angle": {"min": "-6 deg", "max": "6 deg"}})
        );
        // One bound changed, one cleared.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1",
             "limits": {"angle": {"max": "8 deg", "min": ""}}}),
        )
        .unwrap();
        assert_eq!(
            read(dir.path())["limits"],
            json!({"angle": {"max": "8 deg"}})
        );
        // A driven angle past the stop is refused, naming it.
        let e = call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "angle": "20 deg"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::MateOutOfLimits);
        assert_eq!(e.details["limit"], "max");
        // Within, it writes.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "angle": "5 deg"}),
        )
        .unwrap();
        // A ball takes no angle limit: the form change drops it.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "form": "ball"}),
        )
        .unwrap();
        let v = read(dir.path());
        assert!(v.get("limits").is_none(), "{v}");
        assert_eq!(v["format"], 4);
        // A limit the form doesn't have is refused with its pointer.
        let e = call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "form": "revolute",
             "limits": {"distance": {"max": "1 mm"}}}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["pointer"], "/limits/distance");
        // Clearing the last range removes limits.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "form": "revolute",
             "limits": {"angle": {"min": "-1 deg"}}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "limits": {"angle": ""}}),
        )
        .unwrap();
        assert!(read(dir.path()).get("limits").is_none());
    }

    #[test]
    fn reports_give_each_mates_value_and_stop() {
        let (_dir, mut s) = super::tests::hinged();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1",
                   "limits": {"angle": {"min": "-6 deg", "max": "6 deg"}}}),
        )
        .unwrap();
        let solved = call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
        let v = &solved["solve"]["values"]["m1"];
        let deg = v["value"]["angle_deg"].as_f64().unwrap();
        assert!(deg.abs() <= 6.0 + 1e-9, "{v}");
        let tree = call(&mut s, "assembly.tree", json!({"part": "frame"})).unwrap();
        let m1 = tree["mates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "m1")
            .unwrap();
        assert_eq!(m1["form"], "revolute");
        assert_eq!(m1["state"], "well");
        assert_eq!(m1["value"], v["value"]);
        let built = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        let f = built["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "m1")
            .unwrap();
        assert_eq!(f["mate"]["value"], v["value"]);
    }

    #[test]
    fn a_mates_axis_is_added_edited_and_cleared() {
        let (_dir, mut s) = project();
        for (i, of, fixed) in [("base", "plate", true), ("pin", "bolt", false)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": i, "of": of, "fixed": fixed}),
            )
            .unwrap();
        }
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m", "form": "slider",
                   "a": "frame/base", "b": "frame/pin", "axis": "x", "distance": "7 mm"}),
        )
        .unwrap();
        assert_eq!(v["feature"]["axis"], "x", "{v}");
        let edit = |s: &mut crate::session::Session, f: serde_json::Value| {
            let mut f = f;
            f["part"] = json!("frame");
            f["id"] = json!("m");
            call(s, "feature.edit", f)
        };
        // z clears it, as does "".
        let v = edit(&mut s, json!({"axis": "z"})).unwrap();
        assert!(v["feature"].get("axis").is_none(), "{v}");
        edit(&mut s, json!({"axis": "y"})).unwrap();
        let v = edit(&mut s, json!({"axis": ""})).unwrap();
        assert!(v["feature"].get("axis").is_none(), "{v}");
        // A form with no axis drops it; given one, it is refused.
        edit(&mut s, json!({"axis": "y"})).unwrap();
        let v = edit(&mut s, json!({"form": "fastened"})).unwrap();
        assert!(v["feature"].get("axis").is_none(), "{v}");
        let e = edit(&mut s, json!({"axis": "x"})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e}");
    }

    #[test]
    fn mates_and_patterns_are_added_and_edited_through_the_protocol() {
        let (_dir, mut s) = project();
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        for (inst, of, fixed) in [("base", "plate", true), ("pin", "bolt", false)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": inst, "of": of,
                       "fixed": fixed}),
            )
            .unwrap();
        }
        let a = format!("frame/base/slab/{top}");
        let b = format!("frame/pin/shank/{foot}");
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m1", "form": "cylindrical",
                   "a": a, "b": b, "a_offset": {"origin": ["20 mm", "10 mm", "0 mm"]},
                   "b_offset": {"flip": true}, "distance": "3 mm"}),
        )
        .unwrap();
        assert_eq!(v["feature"]["a"]["text"], a);
        assert_eq!(v["feature"]["distance"]["m"], 0.003);
        near_pose(&mut s, "frame", "pin", [0.02, 0.01, 0.008]);
        // A new form keeps only what it takes; a connector given again
        // keeps its offset.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "form": "revolute", "a": a, "angle": "30 deg"}),
        )
        .unwrap();
        let show = call(&mut s, "feature.show", json!({"part": "frame", "id": "m1"})).unwrap();
        assert_eq!(show["form"], "revolute");
        assert!(show.get("distance").is_none());
        assert_eq!(
            show["a"]["offset"]["origin"],
            json!(["20 mm", "10 mm", "0 mm"])
        );
        near_pose(&mut s, "frame", "pin", [0.02, 0.01, 0.005]);
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "angle": "", "a_offset": {}}),
        )
        .unwrap();
        let show = call(&mut s, "feature.show", json!({"part": "frame", "id": "m1"})).unwrap();
        assert!(show.get("angle").is_none() && show["a"].get("offset").is_none());
        // A pattern of the pin round the plate's z axis.
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance_pattern", "id": "ring",
                   "instances": ["pin"], "axis": "z", "count": 3, "angle": "360 deg"}),
        )
        .unwrap();
        let show = call(
            &mut s,
            "feature.show",
            json!({"part": "frame", "id": "ring"}),
        )
        .unwrap();
        assert_eq!(show["form"], "circular");
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "ring", "count": 4, "skip": [2]}),
        )
        .unwrap();
        let r = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        let ring = r["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "ring")
            .unwrap()
            .clone();
        let copies: Vec<&str> = ring["copies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["copy"].as_str().unwrap())
            .collect();
        assert_eq!(copies, ["ring:1", "ring:3"]);
    }

    #[test]
    fn mate_writes_refuse_what_cant_resolve() {
        let (_dir, mut s) = project();
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "base", "of": "plate"}),
        )
        .unwrap();
        let add = |s: &mut crate::session::Session, v: serde_json::Value| {
            let mut req = json!({"part": "frame", "type": "mate", "form": "ball"});
            for (k, x) in v.as_object().unwrap() {
                req[k] = x.clone();
            }
            call(s, "feature.add", req)
        };
        let good = format!("frame/base/slab/{top}");
        for (v, code) in [
            (json!({"a": good, "b": "frame/nut"}), Code::NotFound),
            (json!({"a": good}), Code::InvalidParam),
            (json!({"a": good, "b": "plate/slab"}), Code::InvalidParam),
            (
                json!({"a": "frame/base/slab/0123456789abcdef0123456789abcdef", "b": "frame/base"}),
                Code::ReferenceUnresolved,
            ),
            (
                json!({"a": good, "b": "frame/base", "angle": "3 deg"}),
                Code::InvalidDocument,
            ),
            (
                json!({"a": good, "b": "frame/base", "form": "weld"}),
                Code::InvalidParam,
            ),
        ] {
            let e = add(&mut s, v.clone()).unwrap_err();
            assert_eq!(e.code, code, "{v}: {e:?}");
        }
        // A mate in a part is the wrong kind of feature there.
        let here = format!("plate/base/slab/{top}");
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "mate", "form": "ball", "a": here, "b": "plate/base"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::WrongPartKind);
        // A mate of an instance with itself says nothing.
        let e = add(&mut s, json!({"a": good, "b": "frame/base"})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "pin", "of": "bolt"}),
        )
        .unwrap();
        assert!(add(&mut s, json!({"a": good, "b": "frame/pin"})).is_ok());
        // Values the solver can't take are refused when written.
        for (v, param) in [
            (
                json!({"a": good, "b": "frame/pin",
                       "a_offset": {"origin": ["600000 mm", "0 mm", "0 mm"]}}),
                "a",
            ),
            (
                json!({"a": good, "b": "frame/pin", "form": "planar", "distance": "2000 m"}),
                "distance",
            ),
            (
                json!({"type": "instance_pattern", "form": "linear", "instances": ["pin"],
                       "direction": "x", "spacing": "2000 m", "count": 2}),
                "spacing",
            ),
        ] {
            let e = add(&mut s, v.clone()).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{v}: {e:?}");
            assert_eq!(e.details["param"], param, "{v}: {e:?}");
        }
    }
}

#[cfg(test)]
mod move_tests {
    use super::tests::{add_in, face, hinged, near_pose};
    use crate::assembly::tests::{id, place_in};
    use crate::doc::project::feature_path;
    use crate::error::Code;
    use crate::testing::call;
    use serde_json::json;

    #[test]
    fn moves_and_drags_stop_at_a_limit() {
        let (dir, mut s) = hinged();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1",
             "limits": {"angle": {"min": "-6 deg", "max": "6 deg"}}}),
        )
        .unwrap();
        let at_stop = |v: &serde_json::Value| {
            let x = &v["solve"]["values"]["m1"];
            let deg = x["value"]["angle_deg"].as_f64().unwrap();
            assert!((deg.abs() - 6.0).abs() < 1e-6, "{x}");
            assert!(
                x["limit"]["angle"] == "min" || x["limit"]["angle"] == "max",
                "{x}"
            );
        };
        let turn = json!([{"instance": "pin", "axis": [0, 0, 1], "angle": "30 deg"}]);
        // A drag's preview: the held turn can't hold, so it solves free
        // from there and stops.
        let drag = call(
            &mut s,
            "assembly.solve",
            json!({"part": "frame", "moves": turn, "component": true}),
        )
        .unwrap();
        assert_eq!(drag["held"], false, "{drag}");
        at_stop(&drag);
        let whole = call(
            &mut s,
            "assembly.solve",
            json!({"part": "frame", "moves": turn}),
        )
        .unwrap();
        at_stop(&whole);
        // The move writes the pin where the stop holds it (undo needs the
        // daemon, which this session isn't).
        call(
            &mut s,
            "assembly.move",
            json!({"part": "frame", "instance": "pin", "axis": [0, 0, 1], "angle": "30 deg"}),
        )
        .unwrap();
        let now = call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
        at_stop(&now);
        assert_eq!(now["solve"]["stale"], false);
        let _ = dir;
    }

    /// The hinge, stored where it holds, with a cap fastened 20 mm up the
    /// pin.
    fn hinged_with_cap() -> (tempfile::TempDir, crate::session::Session) {
        let (dir, mut s) = hinged();
        let r = dir.path();
        place_in(r, "frame", "cap", "bolt", json!("working"), [0.0, 0.0, 0.1]);
        add_in(
            r,
            "frame",
            "m2",
            "mate",
            json!({"form": "fastened",
                   "a": {"instance": ["pin"], "at": "origin",
                         "offset": {"origin": ["0 mm", "0 mm", "20 mm"]}},
                   "b": {"instance": ["cap"], "at": "origin"}}),
        );
        s.refresh().unwrap();
        // Store the solved poses, as a write keeping it current would.
        let solved = super::after_moves(&mut s, &id("frame"), &[]).unwrap();
        let p = s.project().part(&id("frame")).unwrap().clone();
        let writes = solved.writes(&p);
        let refs: Vec<_> = writes.iter().map(|(i, f)| (i, f)).collect();
        let list = crate::part::order(&p).unwrap();
        crate::save::save(&mut s, &id("frame"), &refs, list).unwrap();
        assert!(
            !s.rebuilt(&id("frame"))
                .unwrap()
                .solve
                .as_ref()
                .unwrap()
                .stale()
        );
        (dir, s)
    }

    #[test]
    fn a_solve_previews_a_turn_about_a_point() {
        // The pin is free (no mates): a move is held where it is put.
        let (dir, mut s, _, _) = super::current_tests::placed();
        let before =
            std::fs::read_to_string(feature_path(dir.path(), &id("frame"), &id("pin"))).unwrap();
        let origin = |v: &serde_json::Value| {
            let o = &v["instances"]["pin"]["pose"]["origin_m"];
            [0, 1, 2].map(|k| o[k].as_f64().unwrap())
        };
        let plain = call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
        let o = origin(&plain);
        // A half turn about z through a point 5 mm along x of the pin's
        // origin swings the origin 10 mm along x.
        let about = [
            format!("{} m", o[0] + 0.005),
            format!("{} m", o[1]),
            format!("{} m", o[2]),
        ];
        let v = call(
            &mut s,
            "assembly.solve",
            json!({"part": "frame", "moves": [{"instance": "pin", "axis": [0, 0, 1],
                   "angle": "180 deg", "about": about}]}),
        )
        .unwrap();
        let t = origin(&v);
        assert!((t[0] - (o[0] + 0.01)).abs() < 1e-9, "{t:?} from {o:?}");
        assert!((t[1] - o[1]).abs() < 1e-9, "{t:?} from {o:?}");
        let after =
            std::fs::read_to_string(feature_path(dir.path(), &id("frame"), &id("pin"))).unwrap();
        assert_eq!(before, after, "a solve writes nothing");
    }

    #[test]
    fn a_solve_previews_a_mate_without_writing_it() {
        let (dir, mut s, top, foot) = super::current_tests::placed();
        let files = |d: &std::path::Path| {
            crate::session::files(d)
                .unwrap()
                .into_iter()
                .map(|f| (f.clone(), std::fs::read(d.join(&f)).unwrap()))
                .collect::<Vec<_>>()
        };
        let before = files(dir.path());
        let v = call(
            &mut s,
            "assembly.solve",
            json!({"part": "frame", "mates": [{"form": "revolute", "a": top, "b": foot,
                                               "b_offset": {"flip": true}}]}),
        )
        .unwrap();
        assert_eq!(v["converged"], true, "{v}");
        let z = v["instances"]["pin"]["pose"]["origin_m"][2]
            .as_f64()
            .unwrap();
        assert!(
            (z - 0.005).abs() < 1e-9,
            "the pin stands on the plate's top: {v}"
        );
        assert_eq!(files(dir.path()), before, "nothing written");
        let frame = s.project().part(&id("frame")).unwrap();
        assert!(
            crate::part::feature(frame, &id("m1")).is_err(),
            "no mate in the working files"
        );
        // A mate the daemon can't take is feature.add's own refusal, at its place.
        let e = call(
            &mut s,
            "assembly.solve",
            json!({"part": "frame", "mates": [{"form": "fastened", "a": foot, "b": foot}]}),
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/mates/0", "{e:?}");
    }

    #[test]
    fn solving_reports_and_previews_moves_without_writing() {
        let (dir, mut s) = hinged_with_cap();
        let before =
            std::fs::read_to_string(feature_path(dir.path(), &id("frame"), &id("pin"))).unwrap();
        let show = call(
            &mut s,
            "feature.show",
            json!({"part": "frame", "id": "cap"}),
        )
        .unwrap();
        let x0: Vec<f64> = (0..3)
            .map(|k| show["pose"]["x"][k].as_f64().unwrap())
            .collect();
        let v = call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
        assert_eq!(v["converged"], true);
        assert_eq!(v["solve"]["dof"], 1);
        assert!(v.get("held").is_none());
        // Turned about the hinge: free, so held where it is put, and the
        // cap goes with it.
        let turn = json!({"part": "frame", "moves": [{"instance": "pin", "axis": [0, 0, 1],
                                                      "angle": "90 deg"}]});
        let v = call(&mut s, "assembly.solve", turn).unwrap();
        assert_eq!((&v["converged"], &v["held"]), (&json!(true), &json!(true)));
        assert_eq!(v["instances"]["pin"]["moved"], true);
        assert_eq!(v["instances"]["cap"]["moved"], true);
        // A quarter turn about z: x to y, y to -x.
        let x = &v["instances"]["cap"]["pose"]["x"];
        assert!(
            (x[0].as_f64().unwrap() + x0[1]).abs() < 1e-9,
            "{x} from {x0:?}"
        );
        assert!(
            (x[1].as_f64().unwrap() - x0[0]).abs() < 1e-9,
            "{x} from {x0:?}"
        );
        // Lifted off the plate: it can't be held there, so it is solved
        // free from where it was put, and the hinge pulls it back.
        let lift = json!({"part": "frame", "moves": [{"instance": "pin",
                                                      "translate": [0, 0, "1 mm"]}]});
        let v = call(&mut s, "assembly.solve", lift).unwrap();
        assert_eq!((&v["converged"], &v["held"]), (&json!(true), &json!(false)));
        let z = v["instances"]["pin"]["pose"]["origin_m"][2]
            .as_f64()
            .unwrap();
        assert!((z - 0.005).abs() < 1e-9, "{z}");
        // Nothing was written.
        let after =
            std::fs::read_to_string(feature_path(dir.path(), &id("frame"), &id("pin"))).unwrap();
        assert_eq!(before, after);
        let e = call(
            &mut s,
            "assembly.solve",
            json!({"part": "frame", "moves": [{"instance": "base", "translate": [1, 0, 0]}]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InstanceFixed);
    }

    /// [`hinged_with_cap`] with a second bolt, `arm`, on its own hinge on
    /// the plate, poses stored solved.
    fn two_hinges() -> (tempfile::TempDir, crate::session::Session) {
        let (dir, mut s) = hinged_with_cap();
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        let r = dir.path();
        place_in(
            r,
            "frame",
            "arm",
            "bolt",
            json!("working"),
            [-0.05, 0.0, 0.0],
        );
        add_in(
            r,
            "frame",
            "m3",
            "mate",
            json!({"form": "revolute",
                   "a": {"instance": ["base"], "at": {"feature": "slab", "name": top},
                         "offset": {"origin": ["-20 mm", "10 mm", "0 mm"]}},
                   "b": {"instance": ["arm"], "at": {"feature": "shank", "name": foot},
                         "offset": {"flip": true}}}),
        );
        s.refresh().unwrap();
        let solved = super::after_moves(&mut s, &id("frame"), &[]).unwrap();
        let p = s.project().part(&id("frame")).unwrap().clone();
        let writes = solved.writes(&p);
        let refs: Vec<_> = writes.iter().map(|(i, f)| (i, f)).collect();
        let list = crate::part::order(&p).unwrap();
        crate::save::save(&mut s, &id("frame"), &refs, list).unwrap();
        (dir, s)
    }

    #[test]
    fn a_component_previews_what_the_moved_instance_reaches() {
        let (_dir, mut s) = two_hinges();
        let keys = |v: &serde_json::Value| -> Vec<String> {
            v["instances"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect()
        };
        let close = |a: &serde_json::Value, b: &serde_json::Value| {
            for f in ["origin_m", "z", "x"] {
                for k in 0..3 {
                    let (x, y) = (a[f][k].as_f64().unwrap(), b[f][k].as_f64().unwrap());
                    assert!((x - y).abs() < 1e-9, "{f}: {a} against {b}");
                }
            }
        };
        let turn = json!([{"instance": "pin", "axis": [0, 0, 1], "angle": "90 deg"}]);
        let lift = json!([{"instance": "pin", "translate": [0, 0, "1 mm"]}]);
        for (moves, held) in [(turn, true), (lift, false)] {
            let whole = call(
                &mut s,
                "assembly.solve",
                json!({"part": "frame", "moves": moves}),
            )
            .unwrap();
            let part = call(
                &mut s,
                "assembly.solve",
                json!({"part": "frame", "moves": moves, "component": true}),
            )
            .unwrap();
            assert_eq!(part["component"], true);
            assert_eq!(
                (&part["converged"], &part["held"]),
                (&json!(true), &json!(held))
            );
            // The pin and the cap fastened to it: not the fixed plate, nor
            // the arm on its own hinge.
            assert_eq!(keys(&part), ["cap", "pin"]);
            assert_eq!(keys(&whole), ["arm", "base", "cap", "pin"]);
            for i in ["cap", "pin"] {
                close(
                    &part["instances"][i]["pose"],
                    &whole["instances"][i]["pose"],
                );
                assert_eq!(part["instances"][i]["moved"], true);
            }
            // Held, the pin is a constant; free, it turns on its hinge.
            // The arm's turn is the whole's alone.
            let dof = whole["solve"]["dof"].as_u64().unwrap();
            assert_eq!(part["solve"]["dof"], json!(dof - 1));
            assert_eq!(part["solve"]["dof"], json!(u64::from(!held)));
        }
        // Moves in both components solve both.
        let both = json!({"part": "frame", "component": true, "moves": [
            {"instance": "pin", "axis": [0, 0, 1], "angle": "10 deg"},
            {"instance": "arm", "axis": [0, 0, 1], "angle": "20 deg"}]});
        let v = call(&mut s, "assembly.solve", both).unwrap();
        assert_eq!(keys(&v), ["arm", "cap", "pin"]);
        let e = call(
            &mut s,
            "assembly.solve",
            json!({"part": "frame", "component": true}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn a_move_writes_what_follows_in_one_change() {
        use crate::live::Live;
        use crate::testing::call_live;
        let (_dir, mut s) = hinged_with_cap();
        let show = call(
            &mut s,
            "feature.show",
            json!({"part": "frame", "id": "cap"}),
        )
        .unwrap();
        let x0 = show["pose"]["x"].clone();
        let mut live = Live::new();
        let v = call_live(
            &mut s,
            &mut live,
            None,
            "assembly.move",
            json!({"part": "frame", "instance": "pin", "axis": [0, 0, 1], "angle": "90 deg"}),
        )
        .unwrap();
        assert_eq!(v["moved"], json!(["pin", "cap"]));
        assert_eq!(v["held"], true);
        let r = s.rebuilt(&id("frame")).unwrap();
        assert!(!r.solve.as_ref().unwrap().stale());
        near_pose(&mut s, "frame", "cap", [0.02, 0.01, 0.025]);
        // One change: undone, both are back.
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        let show = call(
            &mut s,
            "feature.show",
            json!({"part": "frame", "id": "cap"}),
        )
        .unwrap();
        assert_eq!(show["pose"]["x"], x0);
        // The tree says what each instance may still do.
        let t = call(&mut s, "assembly.tree", json!({"part": "frame"})).unwrap();
        let pin = t["instances"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == "pin")
            .unwrap();
        assert_eq!(
            (&pin["solve"]["dof"], &pin["solve"]["state"]),
            (&json!(1), &json!("under"))
        );
    }
}

#[cfg(test)]
pub(crate) mod current_tests {
    use super::tests::face;
    use crate::assembly::tests::{id, project};
    use crate::error::Code;
    use crate::testing::call;
    use serde_json::json;

    /// The plate fixed and the bolt free in `frame`, and the faces a
    /// revolute stands the bolt on.
    pub(crate) fn placed() -> (tempfile::TempDir, crate::session::Session, String, String) {
        let (dir, mut s) = project();
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        for (inst, of, fixed) in [("base", "plate", true), ("pin", "bolt", false)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": inst, "of": of,
                       "fixed": fixed, "placement": {"origin": ["50 mm", 0, 0]}}),
            )
            .unwrap();
        }
        (
            dir,
            s,
            format!("frame/base/slab/{top}"),
            format!("frame/pin/shank/{foot}"),
        )
    }

    fn stale(s: &mut crate::session::Session) -> bool {
        s.rebuilt(&id("frame"))
            .unwrap()
            .solve
            .as_ref()
            .unwrap()
            .stale()
    }

    #[test]
    fn writes_keep_assemblies_current() {
        let (_dir, mut s, a, b) = placed();
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m1", "form": "revolute", "a": a,
                   "b": b, "a_offset": {"origin": ["20 mm", 0, 0]}, "b_offset": {"flip": true}}),
        )
        .unwrap();
        assert_eq!(
            v["assemblies"],
            json!([{"part": "frame", "ok": true, "moved": ["pin"]}])
        );
        assert!(!stale(&mut s));
        let show = call(
            &mut s,
            "feature.show",
            json!({"part": "frame", "id": "pin"}),
        )
        .unwrap();
        let z = show["pose"]["origin_m"][2].as_f64().unwrap();
        assert!((z - 0.005).abs() < 1e-9, "{z}");
        // The plate made thicker: the pin follows its top, written.
        let v = call(
            &mut s,
            "feature.edit",
            json!({"part": "plate", "id": "slab", "params": {"z": 8}}),
        )
        .unwrap();
        assert_eq!(v["assemblies"][0]["moved"], json!(["pin"]));
        assert!(!stale(&mut s));
        let show = call(
            &mut s,
            "feature.show",
            json!({"part": "frame", "id": "pin"}),
        )
        .unwrap();
        let z = show["pose"]["origin_m"][2].as_f64().unwrap();
        assert!((z - 0.008).abs() < 1e-9, "{z}");
        // The offset edited: the pin moves along.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "a_offset": {"origin": ["30 mm", 0, 0]}}),
        )
        .unwrap();
        assert!(!stale(&mut s));
        // A write that would make the mates conflict is refused, and leaves
        // the files as they were.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m2", "form": "revolute", "a": a,
                   "b": b, "a_offset": {"origin": ["40 mm", 0, 0]}, "b_offset": {"flip": true}}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::AssemblyOverconstrained);
        assert_eq!(e.details["conflicting"], json!([["m1", "m2"]]));
        let list = call(&mut s, "feature.list", json!({"part": "frame"})).unwrap();
        assert_eq!(list["features"].as_array().unwrap().len(), 3);
        // Deleting the mate leaves the pin where it is: nothing to solve.
        let v = call(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "m1"}),
        )
        .unwrap();
        assert!(v.get("assemblies").is_none());
    }
    #[test]
    fn a_parameter_set_and_set_back_leaves_solved_poses_as_they_were() {
        // #1448, #1461: a parameter swept and set back must leave the
        // instance files byte for byte (v0.12.0 wrote 0.00730000000000001
        // on the first solve and 0.0073 after a sweep: Git saw a change).
        let (dir, mut s, a, b) = placed();
        call(
            &mut s,
            "param.set",
            json!({"scope": "project", "parameters": {"rear_in": "438.5 mm", "psu_d": "140 mm"}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "m1", "form": "fastened", "a": a,
                   "b": b, "a_offset": {"origin": ["7.3 mm", "rear_in - psu_d", 0]},
                   "b_offset": {"flip": true}}),
        )
        .unwrap();
        call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
        let shown = call(
            &mut s,
            "feature.show",
            json!({"part": "frame", "id": "pin"}),
        )
        .unwrap();
        for x in shown["pose"]["origin_m"].as_array().unwrap() {
            let x = x.as_f64().unwrap();
            assert_eq!(
                (x * 1e9).round() / 1e9,
                x,
                "a solved origin off a nanometre: {shown}"
            );
        }
        let file = dir.path().join("parts/frame/features/pin.json");
        let before = std::fs::read_to_string(&file).unwrap();
        for v in ["200 mm", "3.7 mm", "77.1 mm", "411.3 mm"] {
            for back in [v, "140 mm"] {
                call(
                    &mut s,
                    "param.set",
                    json!({"scope": "project", "parameters": {"psu_d": back}}),
                )
                .unwrap();
                call(&mut s, "assembly.solve", json!({"part": "frame"})).unwrap();
            }
            assert_eq!(
                std::fs::read_to_string(&file).unwrap(),
                before,
                "psu_d = {v} and back"
            );
        }
    }
}

#[cfg(test)]
mod doctor_tests {
    use super::tests::{add_in, face, hinged};
    use crate::assembly::tests::id;
    use crate::testing::call;
    use serde_json::{Value, json};

    #[test]
    fn check_finds_a_driven_value_a_parameter_moved_past_its_stop() {
        let (_dir, mut s) = hinged();
        call(
            &mut s,
            "param.set",
            json!({"part": "frame", "parameters": {"swing": "3 deg"}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "angle": "swing",
             "limits": {"angle": {"min": "-6 deg", "max": "6 deg"}}}),
        )
        .unwrap();
        let c = call(&mut s, "check", json!({"part": "frame"})).unwrap();
        assert!(
            !c["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "mate_out_of_limits")
        );
        // A parameter moves it past: the write is the parameter's, so it
        // isn't refused, and check finds it.
        call(
            &mut s,
            "param.set",
            json!({"part": "frame", "parameters": {"swing": "20 deg"}}),
        )
        .unwrap();
        // An error finding fails the check: the findings are in its
        // details.
        let e = call(&mut s, "check", json!({"part": "frame"})).unwrap_err();
        assert_eq!(e.code, crate::error::Code::CheckFailed);
        let f = e.details["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["code"] == "mate_out_of_limits")
            .expect("found");
        assert_eq!(f["feature"], "m1");
        assert_eq!(f["severity"], "error");
        assert_eq!(f["error"]["details"]["limit"], "max");
    }

    fn issue<'a>(r: &'a Value, code: &str) -> Option<&'a Value> {
        r["issues"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["code"] == code)
    }

    /// A daemon's doctor reads the session's rebuilds (issue #125: it
    /// rebuilt every assembly cold), and says what a cold doctor says.
    #[test]
    fn doctor_in_a_session_reuses_its_rebuilds() {
        let (dir, mut s) = hinged();
        let before = s.rebuilt(&id("frame")).unwrap().solve.clone().unwrap();
        let live = call(&mut s, "doctor", json!({})).unwrap();
        assert!(issue(&live, "assembly_stale").is_some());
        assert_eq!(live, crate::doctor::report(dir.path()).unwrap());
        let after = s.rebuilt(&id("frame")).unwrap().solve.clone().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &after));
    }

    #[test]
    fn doctor_writes_stale_poses_and_check_finds_unsolved_mates() {
        let (dir, mut s) = hinged();
        // Stale: the pin is stored 50 mm off where the hinge holds it.
        let r = call(&mut s, "doctor", json!({})).unwrap();
        // The daemon's doctor rebuilds in its own session (issue #125), and
        // finds what a fresh one does.
        assert_eq!(r, crate::doctor::report(dir.path()).unwrap());
        let stale = issue(&r, "assembly_stale").expect("assembly_stale");
        assert_eq!(stale["severity"], "warning");
        assert_eq!(stale["files"], json!(["parts/frame/features/pin.json"]));
        let repair = stale["repairs"][0]["id"].clone();
        assert!(
            repair
                .as_str()
                .unwrap()
                .starts_with("assembly_stale:solve:")
        );
        // check reports it through doctor, and passes: it is a warning.
        let c = call(&mut s, "check", json!({"part": "frame"})).unwrap();
        assert!(
            c["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "assembly_stale")
        );
        call(&mut s, "doctor.repair", json!({"repairs": [repair]})).unwrap();
        assert!(
            !s.rebuilt(&id("frame"))
                .unwrap()
                .solve
                .as_ref()
                .unwrap()
                .stale()
        );
        let r = call(&mut s, "doctor", json!({})).unwrap();
        assert!(issue(&r, "assembly_stale").is_none());
        // A second hinge 5 mm along: check fails, naming the mates.
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        add_in(
            dir.path(),
            "frame",
            "m2",
            "mate",
            json!({"form": "revolute",
                   "a": {"instance": ["base"], "at": {"feature": "slab", "name": top},
                         "offset": {"origin": ["25 mm", "10 mm", "0 mm"]}},
                   "b": {"instance": ["pin"], "at": {"feature": "shank", "name": foot},
                         "offset": {"flip": true}}}),
        );
        s.refresh().unwrap();
        let e = call(&mut s, "check", json!({"part": "frame"})).unwrap_err();
        let findings = e.details["findings"].as_array().unwrap();
        let unsolved: Vec<&Value> = findings
            .iter()
            .filter(|f| f["code"] == "assembly_unsolved")
            .collect();
        assert_eq!(unsolved.len(), 1);
        assert_eq!(unsolved[0]["mates"], json!(["m1", "m2"]));
        assert_eq!(unsolved[0]["conflicting"], json!([["m1", "m2"]]));
        assert!(!findings.iter().any(|f| f["code"] == "feature_failed"));
        // The tree places both instances, and says which mates fail
        // (issue #123).
        let t = call(&mut s, "assembly.tree", json!({"part": "frame"})).unwrap();
        let failing: Vec<&Value> = t["failing"].as_array().unwrap().iter().collect();
        assert_eq!(
            failing.iter().map(|f| &f["id"]).collect::<Vec<_>>(),
            [&json!("m1"), &json!("m2")]
        );
        assert_eq!(failing[0]["type"], "mate");
        assert_eq!(failing[0]["error"]["code"], "assembly_unsolved");
        let list = call(&mut s, "feature.list", json!({"part": "frame"})).unwrap();
        let ok: Vec<(&Value, &Value)> = list["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| (&f["id"], &f["ok"]))
            .collect();
        assert!(ok.contains(&(&json!("m2"), &json!(false))));
    }
}

#[cfg(test)]
mod diff_tests {
    use super::tests::hinged;
    use crate::testing::call;
    use serde_json::json;

    #[test]
    fn a_model_diff_says_how_the_solve_changed() {
        use crate::git::tests::git;
        let (dir, mut s) = hinged();
        let r = dir.path();
        git(r, &["init", "-q", "-b", "main"]);
        git(r, &["add", "-A"]);
        git(r, &["commit", "-q", "-m", "a hinge"]);
        // Driven to an angle, the pin can't turn any more.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "m1", "angle": "30 deg"}),
        )
        .unwrap();
        let d = call(&mut s, "diff", json!({"model": true})).unwrap();
        let f = &d["parts"]["frame"];
        assert_eq!(f["features"]["m1"]["status"], "changed");
        assert_eq!(
            f["solve"],
            json!({"from": {"state": "under", "dof": 1, "converged": true},
                   "to": {"state": "well", "dof": 0, "converged": true}})
        );
        assert_eq!(f["occurrences"]["moved"], json!(["pin"]));
    }
}
