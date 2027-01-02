//! Assemblies: parts placed as instances. A part's *model* is what an
//! instance of it places: its solids as the part shows them, or, for an
//! assembly, every leaf part its instances place, at any depth, each an
//! *occurrence* with its instance path and its pose in the assembly.
//!
//! Instances read other parts, so assemblies are rebuilt across the
//! project: a part before every assembly that places it. An instance
//! whose part places, through instances at any depth, the assembly it is
//! in is `assembly_cycle`; cycles are found from the project's files
//! before anything is built, so what fails doesn't depend on which
//! assembly was asked for first.

use crate::doc::assembly::{Instance, Pose, Rev};
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::Id;
use crate::doc::project::{Part, Project};
use crate::error::{Code, Error, Result};
use crate::rebuild::{Built, Cache, Cancelled, Output, PartResult, Rebuilt, Run, rebuild_part_in};
use crate::solid::Solids;
use ryu_session::job::Phase;
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A leaf part placed in a model: the instances it is reached through,
/// from the model's own (none for a part's own model), the part and the
/// revision it shows, its solids as shown, by founder, and its pose in
/// the model.
#[derive(Clone, Debug)]
pub struct Occurrence {
    pub path: Vec<Id>,
    pub part: Id,
    pub rev: Rev,
    pub solids: Vec<Solid>,
    /// Its part's datums that built, by ID, in its part's frame: what a
    /// connector may be at.
    pub datums: Arc<Vec<(Id, Arc<crate::datum::Made>)>>,
    /// Its part's places, in its part's frame: what a following instance
    /// pattern reads (design 521).
    pub places: Arc<crate::places::Places>,
    pub pose: Rigid,
    /// Its pose in each assembly along its path: `within[i]` in the one
    /// `path[..i]` reaches (`within[0]` is `pose`), each composed from
    /// the poses below it only. Two occurrences of one subassembly are
    /// related through it exactly, wherever it is placed (interference).
    pub within: Vec<Rigid>,
}

/// A solid of an occurrence's part as the part shows it: its founder, the
/// feature whose result shows (which sizes its display mesh), its body,
/// and what its chain did to the names it retired, so a connector on a
/// face a later feature split follows it (design 447). The body's names
/// hash their parents, so the model's hash, over the bodies, already
/// covers the lineage a connector reads.
#[derive(Clone, Debug)]
pub struct Solid {
    pub founder: Id,
    pub feature: Arc<Feature>,
    pub built: Arc<Built>,
    pub lineage: Arc<crate::reference::Lineage>,
}

/// A part's failed features, in its list order, and why each did.
pub type Failing = Vec<(Id, Error)>;

/// What an instance of a part places: its occurrences in order, a hash
/// of them (equal hashes, equal models), and for a part read at a release
/// label, how the label resolved.
#[derive(Clone, Debug)]
pub struct Model {
    pub occurrences: Vec<Occurrence>,
    pub hash: String,
    pub pin: Option<Pin>,
    /// Its failed features and why each did, in list order, when any
    /// failed: what an insert of it warns of (`insert_source_failed`), and
    /// what the `rebuild` and `check` of an assembly over it fail with
    /// (#2294), without its rebuild, which the budget may have let go. Not
    /// in the hash.
    pub failing: Option<Failing>,
    /// Whether it is an assembly's model, which nothing inserts.
    pub assembly: bool,
    /// Over its occurrences' places: what an assembly with a following
    /// pattern keys its rebuild on. Not in `hash`, so models without such
    /// readers key as before.
    pub places_hash: String,
    /// Every subassembly it places, at any depth, by its path from here and
    /// its pose in this model's frame (composed as its occurrences' are):
    /// what a connector naming a subassembly's own frame is at (ryucad
    /// 43.A). Every one is in the hash (#1606, ryucad 43.B), so a
    /// subassembly moved while its contents move back by as much still
    /// changes it.
    pub frames: Vec<(Vec<Id>, Rigid)>,
    /// Its occurrences by path, made when first asked ([`Model::at_paths`]).
    by_path: ByPath,
}

/// A model's occurrences by path: a hash of each one's path and its index,
/// in order. Eight bytes an occurrence, where the paths' texts would be
/// tens; what a hash finds is compared with the path itself.
#[derive(Clone, Debug, Default)]
struct ByPath(std::sync::OnceLock<Vec<(u32, u32)>>);

/// The bytes of [`path_text`], without the string.
fn path_bytes(path: &[Id]) -> impl Iterator<Item = u8> + '_ {
    #[cfg(test)]
    looked::add();
    path.iter().enumerate().flat_map(|(i, id)| {
        let slash = (i > 0).then_some(b'/');
        slash.into_iter().chain(id.as_str().bytes())
    })
}

/// FNV-1a. It never leaves the process, and no answer depends on it.
fn path_hash(bytes: impl Iterator<Item = u8>) -> u32 {
    bytes.fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// How many paths this thread has read, for the tests that hold a request
/// for a few occurrences to looking at a few.
#[cfg(test)]
pub(crate) mod looked {
    use std::cell::Cell;
    thread_local!(static PATHS: Cell<usize> = const { Cell::new(0) });
    pub(super) fn add() {
        PATHS.with(|n| n.set(n.get() + 1));
    }
    pub(crate) fn take() -> usize {
        PATHS.with(Cell::take)
    }
}

/// How a release label resolved: at the commit where its record became
/// official, or (`commit: None`) to the working files, which its proposed
/// record describes. `obsolete` when an obsolete record names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub commit: Option<String>,
    pub obsolete: bool,
}

impl Pin {
    pub fn to_json(&self) -> serde_json::Value {
        let mut v = match &self.commit {
            Some(c) => serde_json::json!({"official": true, "commit": c}),
            None => serde_json::json!({"official": false, "proposed": true}),
        };
        if self.obsolete {
            v["obsolete"] = serde_json::json!(true);
        }
        v
    }
}

/// A part as a release label has it: its files where the record became
/// official (or the working files, for a proposal that describes them),
/// loaded, and how the label resolved.
#[derive(Clone, Debug)]
pub struct Pinned {
    pub part: Part,
    pub pin: Pin,
}

/// Every release label the project's instances reach, at any depth, by
/// part and revision (a label of the project's own, or another project's):
/// the part as the label has it, or why it can't be read
/// (`label_not_found`, `label_not_official`, `dependency_not_fetched`, …).
pub type Pins = BTreeMap<Node, Result<Arc<Pinned>>>;

/// A part at a revision: what an instance names.
pub type Node = (Id, Rev);

impl Model {
    pub(crate) fn new(occurrences: Vec<Occurrence>, frames: Vec<(Vec<Id>, Rigid)>) -> Model {
        let mut h = blake3::Hasher::new();
        for o in &occurrences {
            let path: Vec<&str> = o.path.iter().map(Id::as_str).collect();
            h.update(format!("{} {} {}\n", path.join("/"), o.part, o.rev.text()).as_bytes());
            for s in &o.solids {
                h.update(format!(" {} {}\n", s.founder, s.built.hash).as_bytes());
            }
            // Datums only where there are any, so models without them hash
            // as they always have.
            for (d, m) in o.datums.iter() {
                h.update(format!(" datum {d} {}\n", m.hash).as_bytes());
            }
            h.update(&pose_bits(&o.pose));
        }
        // Every subassembly's own frame (#1606): its occurrences' poses
        // don't cover it, since edits that move a subassembly and move
        // its contents back by as much keep each of them to the bit.
        for (p, r) in &frames {
            h.update(format!("frame {}\n", path_text(p)).as_bytes());
            h.update(&pose_bits(r));
        }
        let mut ph = blake3::Hasher::new();
        let mut any = false;
        for o in &occurrences {
            if !o.places.hash.is_empty() {
                any = true;
                ph.update(format!("{} {}\n", path_text(&o.path), o.places.hash).as_bytes());
            }
        }
        let places_hash = if any {
            ph.finalize().to_hex()[..32].to_owned()
        } else {
            String::new()
        };
        Model {
            occurrences,
            hash: h.finalize().to_hex()[..32].to_owned(),
            pin: None,
            failing: None,
            assembly: false,
            places_hash,
            frames,
            by_path: ByPath::default(),
        }
    }

    /// The occurrences at `paths` (as [`path_text`] writes them), each once
    /// and in the model's order, or the first of `paths` that places none.
    /// It looks at those asked for, not at every occurrence: a window asks
    /// for a large assembly's meshes a few at a time (#2507).
    pub(crate) fn at_paths<'a>(
        &self,
        paths: &'a BTreeSet<String>,
    ) -> std::result::Result<Vec<&Occurrence>, &'a str> {
        let by_path = self.by_path.0.get_or_init(|| {
            let mut all: Vec<(u32, u32)> = (0u32..)
                .zip(&self.occurrences)
                .map(|(i, o)| (path_hash(path_bytes(&o.path)), i))
                .collect();
            all.sort_unstable();
            all
        });
        let mut at = Vec::with_capacity(paths.len());
        for p in paths {
            let h = path_hash(p.bytes());
            let from = by_path.partition_point(|(k, _)| *k < h);
            let found = by_path[from..]
                .iter()
                .take_while(|(k, _)| *k == h)
                .find(|(_, i)| path_bytes(&self.occurrences[*i as usize].path).eq(p.bytes()));
            at.push(found.ok_or(p.as_str())?.1);
        }
        at.sort_unstable();
        Ok(at.iter().map(|i| &self.occurrences[*i as usize]).collect())
    }

    /// A part's own model: one occurrence of its solids as they show, at
    /// the part's origin.
    pub fn of_part(part: &Part, rev: &Rev, result: &PartResult) -> Model {
        let solids = Solids::of(part);
        let shown = result
            .shown(&solids)
            .into_iter()
            .filter_map(|s| {
                let (f, b) = s.state?;
                Some(Solid {
                    founder: s.solid.clone(),
                    feature: Arc::new(part.features.get(f)?.as_ref().ok()?.clone()),
                    built: Arc::clone(b),
                    lineage: Arc::new(crate::reference::Lineage::of(&solids, s.solid, f, result)),
                })
            })
            .collect();
        let datums = result
            .features
            .iter()
            .filter_map(|(id, r)| match r {
                Ok(Output::Datum(d)) => Some((id.clone(), Arc::clone(d))),
                _ => None,
            })
            .collect();
        let mut m = Model::new(
            vec![Occurrence {
                path: Vec::new(),
                part: part.id.clone(),
                rev: rev.clone(),
                solids: shown,
                datums: Arc::new(datums),
                places: Arc::new(crate::places::Places::of(part, result)),
                pose: Rigid::IDENTITY,
                within: Vec::new(),
            }],
            Vec::new(),
        );
        m.failing = failing_in(result);
        m
    }

    /// An assembly's model: the occurrences of each instance that placed
    /// its part, in list order, under the instance's ID and moved by its
    /// pose.
    pub fn of_assembly(result: &PartResult) -> Model {
        let mut out = Vec::new();
        let mut frames: Vec<(Vec<Id>, Rigid)> = Vec::new();
        let mut place = |prefix: Vec<Id>, placed: &Placed| {
            if placed.model.assembly {
                frames.push((prefix.clone(), placed.pose));
            }
            for (p, r) in &placed.model.frames {
                let mut path = prefix.clone();
                path.extend(p.iter().cloned());
                frames.push((path, placed.pose.then_after(r)));
            }
            for o in &placed.model.occurrences {
                let mut path = prefix.clone();
                path.extend(o.path.iter().cloned());
                let pose = placed.pose.then_after(&o.pose);
                let mut within = Vec::with_capacity(o.within.len() + 1);
                within.push(pose);
                within.extend(o.within.iter().copied());
                // A copy's two steps are one assembly's.
                while within.len() < path.len() {
                    within.insert(1, o.pose);
                }
                out.push(Occurrence {
                    path,
                    part: o.part.clone(),
                    rev: o.rev.clone(),
                    solids: o.solids.clone(),
                    datums: Arc::clone(&o.datums),
                    places: Arc::clone(&o.places),
                    pose,
                    within,
                });
            }
        };
        for (id, r) in &result.features {
            match r {
                Ok(Output::Instance(placed)) => place(vec![id.clone()], placed),
                // A copy is reached as `<pattern>:<i>/<seed>`.
                Ok(Output::Copies(c)) => {
                    for copy in &c.copies {
                        place(
                            vec![Id::copy(id, &copy.key), copy.seed.clone()],
                            &copy.placed,
                        );
                    }
                }
                _ => {}
            }
        }
        let mut m = Model::new(out, frames);
        m.failing = failing_in(result);
        m
    }

    /// How many occurrences [`Model::of_assembly`] gathers from `result`,
    /// without gathering them: a report gives only the count, and the
    /// benchmark's root places 100,000 (issue #235: 62 ms of every edit).
    pub fn count_of_assembly(result: &PartResult) -> usize {
        result
            .features
            .iter()
            .map(|(_, r)| match r {
                Ok(Output::Instance(placed)) => placed.model.occurrences.len(),
                Ok(Output::Copies(c)) => c
                    .copies
                    .iter()
                    .map(|copy| copy.placed.model.occurrences.len())
                    .sum(),
                _ => 0,
            })
            .sum()
    }
}

/// [`Model::failing`] of a part rebuilt as `result`.
fn failing_in(result: &PartResult) -> Option<Failing> {
    let failing: Failing = result
        .features
        .iter()
        .filter_map(|(id, r)| Some((id.clone(), r.as_ref().err()?.clone())))
        .collect();
    (!failing.is_empty()).then_some(failing)
}

/// The bits of a pose's rotation and translation, for hashing.
pub(crate) fn pose_bits(r: &Rigid) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    for row in r.rotation_matrix() {
        for x in row {
            out.extend_from_slice(&x.to_bits().to_le_bytes());
        }
    }
    let t = r.translation_part();
    for x in [t.x, t.y, t.z] {
        out.extend_from_slice(&x.to_bits().to_le_bytes());
    }
    out
}

/// What an instance rebuilds to: its part and revision, its pose, and
/// the model it places.
#[derive(Clone, Debug)]
pub struct Placed {
    pub part: Id,
    pub rev: Rev,
    /// Whether mates hold it where it is.
    pub fixed: bool,
    pub pose: Rigid,
    pub model: Arc<Model>,
    /// A hash of the revision, the pose's bits and the model's hash.
    pub hash: String,
}

/// The pose of a rigid placement: where it takes the origin and its z
/// and x axes.
pub fn rigid_pose(r: &Rigid) -> Pose {
    let m = r.rotation_matrix();
    let t = r.translation_part();
    Pose {
        origin_m: [t.x, t.y, t.z],
        z: [m[0][2], m[1][2], m[2][2]],
        x: [m[0][0], m[1][0], m[2][0]],
    }
}

/// An instance path as references write it: its IDs joined by `/`.
pub fn path_text(path: &[Id]) -> String {
    #[cfg(test)]
    looked::add();
    path.iter().map(Id::as_str).collect::<Vec<_>>().join("/")
}

impl Occurrence {
    /// How reports give it: its path, part and revision, its solids by
    /// founder with their hashes (a sheet with `kind`, so a window draws it
    /// two-sided; ryucad 18), and its pose.
    pub fn to_json(&self) -> serde_json::Value {
        let solids: Vec<serde_json::Value> = self
            .solids
            .iter()
            .map(|s| {
                let mut v = serde_json::json!({"solid": s.founder, "hash": s.built.hash});
                // A reference import is shown as the file has it, as a
                // solid's is (ryucad 21), though its body is a sheet.
                if s.built.body.kind() == ryukei::topo::BodyKind::Sheet && !s.built.reference {
                    v["kind"] = serde_json::json!("sheet");
                }
                v
            })
            .collect();
        serde_json::json!({
            "path": path_text(&self.path),
            "part": self.part,
            "rev": self.rev.to_json(),
            "solids": solids,
            "pose": rigid_pose(&self.pose).to_json(),
        })
    }
}

impl Placed {
    /// How a rebuild report gives an instance: its part, revision (and how
    /// a label resolved), pose and how many occurrences it places.
    pub fn to_json(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "part": self.part,
            "rev": self.rev.to_json(),
            "pose": rigid_pose(&self.pose).to_json(),
            "occurrences": self.model.occurrences.len(),
        });
        if let Some(pin) = &self.model.pin {
            v["pin"] = pin.to_json();
        }
        if self.fixed {
            v["fixed"] = serde_json::json!(true);
        }
        v
    }
}

/// `instance_obsolete`: instance `id` places a release an obsolete record
/// names.
pub fn obsolete_warning(id: &Id, p: &Placed) -> serde_json::Value {
    serde_json::json!({
        "code": "instance_obsolete",
        "feature": id,
        "part": p.part,
        "rev": p.rev.to_json(),
        "message": format!("instance {id} places {} at {}, which is obsolete", p.part, p.rev.text()),
    })
}

/// The rigid placement of a pose: its frame, `x` made perpendicular to
/// `z`. Axes with no direction, or parallel ones, and an origin outside
/// the size box are `invalid_placement`.
pub fn pose_rigid(p: &Pose) -> Result<Rigid> {
    let v = |a: [f64; 3]| Vector3::new(a[0], a[1], a[2]);
    let [ox, oy, oz] = p.origin_m;
    let frame = Frame::new(Point3::new(ox, oy, oz), v(p.z), v(p.x)).map_err(|e| {
        let why = match e {
            ryukei::Error::Degenerate => "z and x must be non-zero and not parallel",
            ryukei::Error::OutsideSizeBox => "the origin is outside the ±500 m size box",
            _ => "the axes must be finite",
        };
        Error::new(Code::InvalidPlacement, format!("bad pose: {why}"))
            .with("kernel", format!("{e:?}"))
    })?;
    Ok(Rigid::from_frame(&frame))
}

/// The models an assembly's instances place, by part and revision: what
/// its rebuild reads, each found before it is rebuilt.
pub type Children = BTreeMap<(Id, Rev), Result<Arc<Model>>>;

/// Places instance `id`: its pose, and the model of its part at its
/// revision from `children`.
pub fn place(id: &Id, inst: &Instance, children: &Children) -> Result<Placed> {
    let pose = pose_rigid(&inst.pose).map_err(|e| e.with("feature", id))?;
    let model = match children.get(&(inst.part.clone(), inst.rev.clone())) {
        Some(Ok(m)) => Arc::clone(m),
        // Why the part couldn't be placed at all is the instance's fault.
        // Another project's part this machine can't read: its error names
        // the part and what to do; the message names the instance (#383).
        Some(Err(e))
            if matches!(
                e.code,
                Code::DependencyNotFetched
                    | Code::DependencyRewritten
                    | Code::DependencyProjectMismatch
                    | Code::DependencyMissing
            ) =>
        {
            let mut e = e.clone().with("feature", id);
            e.message = format!("{id}: {}", e.message);
            return Err(e);
        }
        Some(Err(e))
            if matches!(
                e.code,
                Code::AssemblyCycle
                    | Code::InsertCycle
                    | Code::NotFound
                    | Code::LabelNotFound
                    | Code::LabelNotOfficial
                    | Code::InstanceNotReleased
                    | Code::InsertNotReleased
            ) =>
        {
            return Err(e.clone().with("feature", id));
        }
        Some(Err(e)) => {
            return Err(Error::new(
                Code::DependencyFailed,
                format!("{id} places {}, which failed to rebuild", inst.part),
            )
            .with("feature", id)
            .with("dependency", &inst.part)
            .with("cause", e.code));
        }
        None => {
            return Err(Error::new(
                Code::Internal,
                format!("{id}: {} wasn't rebuilt before the assembly", inst.part),
            )
            .with("feature", id));
        }
    };
    Ok(Placed {
        part: inst.part.clone(),
        rev: inst.rev.clone(),
        fixed: inst.fixed,
        pose,
        hash: placed_hash(&inst.part, &inst.rev, inst.fixed, &pose, &model),
        model,
    })
}

/// Whether `f` is an assembly's feature: an instance, a mate or an
/// instance pattern.
pub fn assembles(f: &Feature) -> bool {
    matches!(
        f,
        Feature::Instance(_) | Feature::Mate(_) | Feature::InstancePattern(_)
    )
}

/// `p` placed at `pose` instead, its hash made again.
pub fn placed_at(p: &Placed, pose: Rigid) -> Placed {
    Placed {
        pose,
        hash: placed_hash(&p.part, &p.rev, p.fixed, &pose, &p.model),
        ..p.clone()
    }
}

/// An instance's hash: its revision, whether it is fixed, its pose's bits
/// and its model's hash.
fn placed_hash(part: &Id, rev: &Rev, fixed: bool, pose: &Rigid, model: &Model) -> String {
    let mut h = blake3::Hasher::new();
    h.update(format!("{part} {} {fixed}\n", rev.text()).as_bytes());
    h.update(&pose_bits(pose));
    h.update(model.hash.as_bytes());
    h.finalize().to_hex()[..32].to_owned()
}

/// `wrong_part_kind` for a feature its part doesn't hold: an instance, a
/// mate or an instance pattern in a part, or anything else in an
/// assembly.
pub fn kind_error(part: &Part, id: &Id, f: &Feature) -> Option<Error> {
    kind_error_of(part, id, f.type_name())
}

/// [`kind_error`] by a feature's type name, so a write can refuse a
/// feature its part doesn't hold before reading its fields.
pub fn kind_error_of(part: &Part, id: &Id, ty: &str) -> Option<Error> {
    let kind = part.file.as_ref().map_or(PartKind::Part, |p| p.kind);
    let assembles = matches!(ty, "instance" | "mate" | "instance_pattern");
    let why = match (kind, assembles) {
        (PartKind::Part, true) => format!(
            "{id} is {} {ty}, and {} is a part: only assemblies place parts",
            if ty == "instance" { "an" } else { "a" },
            part.id
        ),
        (PartKind::Assembly, false) => format!(
            "{id} is a {ty}, and {} is an assembly: assemblies hold only instances, mates and instance patterns",
            part.id
        ),
        _ => return None,
    };
    Some(
        Error::new(Code::WrongPartKind, why)
            .with("part", &part.id)
            .with("feature", id)
            .with("kind", kind.as_str())
            .with("type", ty),
    )
}

/// What each part at a revision reads, by node: a part's listed
/// instances and inserts at `working` and in releases the pins hold. An
/// instance or insert at `working` inside a release reads nothing (it is
/// `instance_not_released` or `insert_not_released`). These are the edges
/// cycles are found on.
pub(crate) fn edges(project: &Project, pins: &Pins) -> Edges {
    // Each part's reads, and which of them are inserts.
    let reads = |p: &Part, inside_release: bool| -> Vec<(Node, bool)> {
        p.order()
            .iter()
            .filter_map(|fid| {
                let f = p.features.get(fid)?.as_ref().ok()?;
                reads_node(f).map(|n| (n, matches!(f, Feature::Insert(_))))
            })
            .filter(|((_, rev), _)| !(inside_release && *rev == Rev::Working))
            .collect()
    };
    let mut out = BTreeMap::new();
    let mut inserts = BTreeSet::new();
    let mut add = |from: Node, to: Vec<(Node, bool)>| {
        if to.is_empty() {
            return;
        }
        for (n, insert) in &to {
            if *insert {
                inserts.insert((from.clone(), n.clone()));
            }
        }
        out.insert(from, to.into_iter().map(|(n, _)| n).collect());
    };
    for (id, p) in &project.parts {
        // Most parts read no other part.
        if !p
            .features
            .values()
            .any(|f| matches!(f, Ok(Feature::Instance(_) | Feature::Insert(_))))
        {
            continue;
        }
        add((id.clone(), Rev::Working), reads(p, false));
    }
    for (node, pinned) in pins {
        if let Ok(pinned) = pinned {
            add(node.clone(), reads(&pinned.part, true));
        }
    }
    Edges { to: out, inserts }
}

/// What each part at a revision reads, by node ([`edges`]), and which of
/// those edges are inserts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Edges {
    pub to: BTreeMap<Node, BTreeSet<Node>>,
    pub inserts: BTreeSet<(Node, Node)>,
}

/// The parts at revisions that lie on a cycle of instances: Tarjan's
/// strongly connected components over [`edges`]. An instance of `b` in
/// `a` closes a cycle when both are in one component.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cycles {
    edges: BTreeMap<Node, BTreeSet<Node>>,
    /// The edges that are inserts: a cycle through one is `insert_cycle`.
    inserts: BTreeSet<(Node, Node)>,
    component: BTreeMap<Node, usize>,
}

impl Cycles {
    pub fn of(project: &Project, pins: &Pins) -> Cycles {
        Cycles::from_edges(edges(project, pins))
    }

    /// Whether these cycles were found over `edges`.
    pub(crate) fn found_over(&self, edges: &Edges) -> bool {
        self.edges == edges.to && self.inserts == edges.inserts
    }

    /// The cycles over `edges` (see [`edges`]): they depend on nothing
    /// else.
    pub(crate) fn from_edges(edges: Edges) -> Cycles {
        let Edges { to: edges, inserts } = edges;
        let mut t = Tarjan {
            edges: &edges,
            index: BTreeMap::new(),
            low: BTreeMap::new(),
            stack: Vec::new(),
            on: BTreeSet::new(),
            next: 0,
            component: BTreeMap::new(),
            components: 0,
        };
        for v in edges.keys() {
            if !t.index.contains_key(v) {
                t.visit(v);
            }
        }
        let mut component = t.component;
        // A component of one part is a cycle only through itself.
        let mut sizes: BTreeMap<usize, usize> = BTreeMap::new();
        for c in component.values() {
            *sizes.entry(*c).or_default() += 1;
        }
        component.retain(|v, c| sizes[c] > 1 || edges.get(v).is_some_and(|to| to.contains(v)));
        Cycles {
            edges,
            inserts,
            component,
        }
    }

    /// Whether an instance of `child` in `assembly` closes a cycle.
    pub fn closes(&self, assembly: &Node, child: &Node) -> bool {
        matches!((self.component.get(assembly), self.component.get(child)), (Some(a), Some(b)) if a == b)
    }
}

struct Tarjan<'a> {
    edges: &'a BTreeMap<Node, BTreeSet<Node>>,
    index: BTreeMap<Node, usize>,
    low: BTreeMap<Node, usize>,
    stack: Vec<Node>,
    on: BTreeSet<Node>,
    next: usize,
    component: BTreeMap<Node, usize>,
    components: usize,
}

impl Tarjan<'_> {
    fn visit(&mut self, v: &Node) {
        self.index.insert(v.clone(), self.next);
        self.low.insert(v.clone(), self.next);
        self.next += 1;
        self.stack.push(v.clone());
        self.on.insert(v.clone());
        let to: Vec<Node> = self
            .edges
            .get(v)
            .map(|t| t.iter().cloned().collect())
            .unwrap_or_default();
        for w in &to {
            if !self.index.contains_key(w) {
                self.visit(w);
                let l = self.low[v].min(self.low[w]);
                self.low.insert(v.clone(), l);
            } else if self.on.contains(w) {
                let l = self.low[v].min(self.index[w]);
                self.low.insert(v.clone(), l);
            }
        }
        if self.low[v] == self.index[v] {
            loop {
                let w = self.stack.pop().expect("v is on the stack");
                self.on.remove(&w);
                self.component.insert(w.clone(), self.components);
                if w == *v {
                    break;
                }
            }
            self.components += 1;
        }
    }
}

/// The path from `from` back to `to` through instances, for the
/// message: the shortest, the first in order at each step.
fn path_back(edges: &BTreeMap<Node, BTreeSet<Node>>, from: &Node, to: &Node) -> Vec<Node> {
    let mut prev: BTreeMap<Node, Node> = BTreeMap::new();
    let mut queue = std::collections::VecDeque::from([from.clone()]);
    let mut seen = BTreeSet::from([from.clone()]);
    while let Some(v) = queue.pop_front() {
        if v == *to {
            break;
        }
        for w in edges.get(&v).into_iter().flatten() {
            if seen.insert(w.clone()) {
                prev.insert(w.clone(), v.clone());
                queue.push_back(w.clone());
            }
        }
    }
    let mut path = vec![to.clone()];
    let mut at = to.clone();
    while let Some(p) = prev.get(&at) {
        path.push(p.clone());
        at = p.clone();
    }
    path.reverse();
    path
}

/// A node as people read it: `frame`, `bolt@B` at a label, or
/// `<project ID>:bolt@B` at another project's.
fn node_text((part, rev): &Node) -> String {
    match rev {
        Rev::Working => part.to_string(),
        Rev::Label(l) => format!("{part}@{l}"),
        Rev::Foreign { project, label } => format!("{project}:{part}@{label}"),
    }
}

/// `assembly_cycle` for an instance of `child` in `assembly`, or
/// `insert_cycle` when the cycle runs through an insert.
pub fn cycle_error(cycles: &Cycles, assembly: &Node, child: &Node) -> Error {
    let mut path = vec![assembly.clone()];
    path.extend(path_back(&cycles.edges, child, assembly));
    let text: Vec<String> = path.iter().map(node_text).collect();
    let (a, c) = (node_text(assembly), node_text(child));
    // A cycle through an insert is an insert's (design 521); one of
    // instances alone is as it was.
    let through_insert = path
        .windows(2)
        .any(|w| cycles.inserts.contains(&(w[0].clone(), w[1].clone())));
    let (code, message) = if through_insert {
        (
            Code::InsertCycle,
            format!(
                "{a} inserts or places {c}, which reaches {a} again: {}",
                text.join(" > ")
            ),
        )
    } else {
        (
            Code::AssemblyCycle,
            format!(
                "{a} places {c}, which places {a} again: {}",
                text.join(" > ")
            ),
        )
    };
    Error::new(code, message)
        .with("part", &assembly.0)
        .with("child", &child.0)
        .with("path", &text)
}

/// `instance_not_released` for an instance at `working` inside a part
/// read at a release label.
fn working_in_release(node: &Node, child: &Id) -> Error {
    Error::new(
        Code::InstanceNotReleased,
        format!(
            "{} places {child} as it is now (working), and a release can only place releases",
            node_text(node)
        ),
    )
    .with("part", &node.0)
    .with("child", child)
}

/// `insert_not_released` for an insert at `working` inside a part read
/// at a release label.
fn insert_working_in_release(node: &Node, child: &Id) -> Error {
    Error::new(
        Code::InsertNotReleased,
        format!(
            "{} inserts {child} as it is now (working), and a release can only insert releases",
            node_text(node)
        ),
    )
    .with("part", &node.0)
    .with("child", child)
}

/// What a session keeps between rebuilds: each part's rebuild by a key of
/// everything it read (its revision, and for an assembly its children's
/// models) and its feature cache, the same for parts read at release
/// labels, by part and revision, and the disk cache beneath them, if any.
#[derive(Clone, Debug, Default)]
pub struct Store {
    pub results: BTreeMap<Id, (String, PartResult)>,
    pub caches: BTreeMap<Id, Cache>,
    pub pinned: BTreeMap<Node, (String, PartResult)>,
    pub pinned_caches: BTreeMap<Node, Cache>,
    pub disk: Option<Arc<crate::cache::Disk>>,
    /// Each part's model at `working` (not an assembly's), by the
    /// revision it was built from: what assemblies place, kept when the
    /// budget lets the part's rebuild go.
    pub models: Models,
    /// What each part's rebuild was, by the key it was built from: its
    /// hash and how many features failed, kept when the rebuild goes.
    pub summaries: BTreeMap<Id, (String, String, usize)>,
    pub budget: crate::budget::Budget,
    /// The parts found current at a session's epoch and pins.
    pub verified: Verified,
    /// How many times an assembly's children were walked for its key.
    pub walked: u64,
    /// Each part's holes, by the rebuild hash they were listed from.
    pub holes: BTreeMap<Id, (String, Arc<crate::holes::Holes>)>,
    /// Each assembly's fastener joints, by the key they were found under
    /// (ryucad 50.A).
    pub joints: BTreeMap<Id, (String, Arc<crate::fasteners::Joints>)>,
}

/// Parts' models, each with the key it was built from, and how many
/// occurrences the assemblies' among them place. They are counted as
/// models come and go: a session asks before each part it rebuilds, and
/// counting 10,000 parts again for each of 10,000 took over a minute
/// (#2824).
#[derive(Clone, Debug, Default)]
pub struct Models {
    by_part: BTreeMap<Id, (String, Arc<Model>)>,
    /// What each assembly's model places (not a leaf's: [`is_leaf`]).
    placed: BTreeMap<Id, u64>,
}

impl std::ops::Deref for Models {
    type Target = BTreeMap<Id, (String, Arc<Model>)>;

    fn deref(&self) -> &Self::Target {
        &self.by_part
    }
}

impl Models {
    /// Keeps `part`'s model, built from `key`; `leaf` when `part` reads no
    /// other part ([`is_leaf`]), which its key's revision settles.
    fn insert(&mut self, part: &Id, key: String, model: Arc<Model>, leaf: bool) {
        if leaf {
            self.placed.remove(part);
        } else {
            self.placed
                .insert(part.clone(), model.occurrences.len() as u64);
        }
        self.by_part.insert(part.clone(), (key, model));
    }

    /// Lets go of the models `keep` (a part and its key) says no to.
    pub(crate) fn retain(&mut self, keep: impl Fn(&Id, &str) -> bool) {
        self.by_part.retain(|id, (key, _)| keep(id, key));
        let kept = &self.by_part;
        self.placed.retain(|id, _| kept.contains_key(id));
    }

    pub(crate) fn clear(&mut self) {
        self.by_part.clear();
        self.placed.clear();
    }
}

/// The parts a session's rebuild found current, and when: at the
/// session's epoch and its pins' key. Nothing a result reads (a part's
/// files, what an assembly places, the labels' pins) changes without one
/// of them moving, so a part found current stays current until then.
#[derive(Clone, Debug, Default)]
pub struct Verified {
    stamp: Option<(u64, String)>,
    parts: BTreeSet<Id>,
}

impl Verified {
    fn holds(&self, stamp: &(u64, String), part: &Id) -> bool {
        self.stamp.as_ref() == Some(stamp) && self.parts.contains(part)
    }

    fn note(&mut self, stamp: &(u64, String), part: &Id) {
        if self.stamp.as_ref() != Some(stamp) {
            self.stamp = Some(stamp.clone());
            self.parts.clear();
        }
        self.parts.insert(part.clone());
    }
}

impl Store {
    /// Notes `part`'s rebuild `result`, built from `key`, for the budget
    /// and the part's summary.
    fn noted(&mut self, project: &Project, part: &Id, key: &str) {
        let Some((_, r)) = self.results.get(part) else {
            return;
        };
        self.summaries
            .insert(part.clone(), (key.to_owned(), r.hash.clone(), r.failed()));
        self.budget.touch(part);
        if !self.budget.on() {
            return;
        }
        let Some(p) = project.parts.get(part) else {
            return;
        };
        let solids = crate::solid::Solids::of(p);
        let shown: Vec<&crate::rebuild::Made> = r
            .shown(&solids)
            .into_iter()
            .filter_map(|s| match r.output(s.state?.0)? {
                crate::rebuild::Output::Solids(m) => Some(m.as_ref()),
                _ => None,
            })
            .collect();
        let empty = Cache::new();
        let cache = self.caches.get(part).unwrap_or(&empty);
        self.budget.measure(part, r, cache, &shown);
    }

    /// What the budget counts: the rebuilds of parts that aren't
    /// assemblies and the shown bodies of those whose rebuilds went, what
    /// the session holds besides ([`crate::budget::Fixed`]), and `extra`.
    pub fn held(&self, project: &Project, extra: u64) -> u64 {
        let fixed = self.budget.fixed.bytes();
        if let Some(held) = self.budget.cached() {
            return held + fixed + extra;
        }
        let leaves = self.results.keys().filter(|id| is_leaf(project, id));
        let held = self.budget.total(leaves, self.models.keys(), 0);
        self.budget.cache(held);
        held + fixed + extra
    }

    /// How many occurrences the models of assemblies kept place.
    pub fn assembly_occurrences(&self, project: &Project) -> u64 {
        let placed = self.models.placed.values().sum();
        debug_assert_eq!(
            placed,
            (self.models.iter())
                .filter(|(id, _)| !is_leaf(project, id))
                .map(|(_, (_, m))| m.occurrences.len() as u64)
                .sum::<u64>(),
            "counted as they came and went"
        );
        placed
    }

    /// Lets go of parts' rebuilds, least recently used first, until what
    /// is held (with `extra`) is within the budget; returns the parts let
    /// go.
    pub fn trim(&mut self, project: &Project, extra: u64) -> Vec<Id> {
        if !self.budget.on() {
            return Vec::new();
        }
        let held = self.held(project, extra);
        if held <= self.budget.max {
            return Vec::new();
        }
        let leaves: Vec<Id> = self
            .results
            .keys()
            .filter(|id| is_leaf(project, id))
            .cloned()
            .collect();
        let gone = self.budget.evict(leaves.into_iter(), held);
        for id in &gone {
            self.results.remove(id);
            self.caches.remove(id);
        }
        gone
    }
}

/// Whether `p` reads other parts' models: an assembly (its instances) or
/// a part holding an insert (design 521). Such a part is rebuilt after
/// what it reads, and its rebuild's key holds their models' hashes.
pub fn reads_parts(p: &Part) -> bool {
    p.file.as_ref().is_ok_and(|f| f.kind == PartKind::Assembly)
        || p.features
            .values()
            .any(|f| matches!(f, Ok(Feature::Insert(_))))
}

/// What `f` reads of another part: an instance's or an insert's part and
/// revision.
pub(crate) fn reads_node(f: &Feature) -> Option<Node> {
    match f {
        Feature::Instance(i) => Some((i.part.clone(), i.rev.clone())),
        Feature::Insert(i) => Some((i.part.clone(), i.rev.clone())),
        _ => None,
    }
}

/// Whether `id` is a part of `project` that reads no other part: not an
/// assembly, and inserting nothing.
pub(crate) fn is_leaf(project: &Project, id: &Id) -> bool {
    project.parts.get(id).is_some_and(|p| !reads_parts(p))
}

/// Every part some part of the project places or inserts as it is now.
pub(crate) fn placed_anywhere(project: &Project) -> BTreeSet<Id> {
    let features = project.parts.values().flat_map(|p| p.features.values());
    features
        .filter_map(|f| reads_node(f.as_ref().ok()?))
        .filter(|(_, rev)| *rev == Rev::Working)
        .map(|(part, _)| part)
        .collect()
}

/// Rebuilds parts and the assemblies over them, a part before every
/// assembly that places it, reusing what its [`Store`] holds. `fresh`
/// lists, in order, the parts at `working` it rebuilt.
pub struct Rebuild<'p> {
    project: &'p Project,
    pins: &'p Pins,
    cycles: Arc<Cycles>,
    pub store: Store,
    pub fresh: Vec<Id>,
    /// What the names of fresh parts whose rebuilds the budget let go
    /// were, learnt before they went (see [`crate::session::names_of`]).
    pub learned: Vec<crate::session::Name>,
    /// The request's progress and cancel: a cancelled rebuild stops
    /// before the next part or feature, keeping every feature it finished
    /// in its part's cache and no part's rebuild it didn't finish.
    pub job: ryu_session::job::Job,
    /// The session's epoch and its pins' key, when it rebuilds its own
    /// project: parts found current then are taken as they are. `None`
    /// for a project that isn't the session's (a proposed edit, `check`).
    pub stamp: Option<(u64, String)>,
    /// The work units each imported body may heal in (`heal.budget`).
    pub heal_budget: u64,
    /// The work units each direct edit may spend (`edit.budget`).
    pub edit_budget: u64,
}

impl<'p> Rebuild<'p> {
    pub fn new(project: &'p Project, pins: &'p Pins, store: Store) -> Rebuild<'p> {
        Rebuild::with_cycles(project, pins, store, Arc::new(Cycles::of(project, pins)))
    }

    /// [`Rebuild::new`] with the project's cycles already found (from the
    /// same project and pins): finding them walks every part, about
    /// 20 ms at 10,000 parts, and a session's requests rebuild often.
    pub fn with_cycles(
        project: &'p Project,
        pins: &'p Pins,
        store: Store,
        cycles: Arc<Cycles>,
    ) -> Rebuild<'p> {
        Rebuild {
            project,
            pins,
            cycles,
            store,
            fresh: Vec::new(),
            learned: Vec::new(),
            job: Default::default(),
            stamp: None,
            heal_budget: crate::import::DEFAULT_HEAL_BUDGET,
            edit_budget: crate::tweak::DEFAULT_EDIT_BUDGET,
        }
    }

    /// Whether `part`'s model at `working` is kept at its revision.
    fn has_model(&self, part: &Id) -> bool {
        let rev = self.project.parts.get(part).map(|p| &p.revision);
        self.store
            .models
            .get(part)
            .is_some_and(|(k, _)| Some(k) == rev)
    }

    /// Lets go of parts' rebuilds past the budget, learning the names of
    /// the fresh ones first.
    fn trim(&mut self) {
        if !self.store.budget.on() {
            return;
        }
        let held = self.store.held(self.project, 0);
        if held <= self.store.budget.max {
            return;
        }
        let leaves: Vec<Id> = self
            .store
            .results
            .keys()
            .filter(|id| is_leaf(self.project, id))
            .cloned()
            .collect();
        let ev = self.store.budget.evict(leaves.into_iter(), held);
        // Fresh parts learn their names before their rebuilds go, side by
        // side.
        let going: BTreeSet<&Id> = ev.iter().collect();
        let fresh: Vec<(&Id, &PartResult)> = self
            .fresh
            .iter()
            .filter(|id| going.contains(id))
            .map(|id| (id, &self.store.results[id].1))
            .collect();
        let names = crate::session::names_of_all(&fresh);
        self.learned.extend(names.into_iter().flatten());
        self.fresh.retain(|id| !going.contains(id));
        for id in &ev {
            self.store.results.remove(id);
            self.store.caches.remove(id);
        }
    }

    /// Lets go of the rebuilds of parts that place nothing, keeping the
    /// models of those in `placed`: what the assemblies over them read.
    pub(crate) fn let_go(&mut self, placed: &BTreeSet<Id>) -> Result<()> {
        let held: Vec<Id> = self
            .store
            .results
            .keys()
            .filter(|id| is_leaf(self.project, id))
            .cloned()
            .collect();
        for id in held {
            if placed.contains(&id) {
                self.model(&id, &Rev::Working)?;
            }
            self.store.results.remove(&id);
            self.store.caches.remove(&id);
        }
        self.fresh.clear();
        Ok(())
    }

    /// The project being rebuilt.
    pub fn project(&self) -> &'p Project {
        self.project
    }

    /// Builds those of `parts` that place nothing and aren't built at
    /// their revisions yet side by side, keeping each as [`Rebuild::result`]
    /// would: the parts an assembly places, an imported file's hundreds
    /// among them, heal in parallel. Each is the same bits on any number
    /// of threads, so the order they finish in changes nothing. Cancelled,
    /// it keeps every part it finished and every feature of the others it
    /// finished, and answers `cancelled`.
    pub fn build_parts(&mut self, parts: &[Id]) -> Result<()> {
        use rayon::prelude::*;
        let todo: BTreeMap<&Id, &Part> = parts
            .iter()
            .filter_map(|id| self.project.parts.get(id))
            .filter(|p| !reads_parts(p))
            .filter(|p| {
                !self
                    .store
                    .results
                    .get(&p.id)
                    .is_some_and(|(k, _)| *k == p.revision)
            })
            .map(|p| (&p.id, p))
            .collect();
        // Their imported files first, on this thread: see
        // `import::opened`.
        crate::import::open_ahead(todo.values().flat_map(|p| p.imports.values()));
        let empty = Cache::new();
        let (caches, disk, job) = (&self.store.caches, self.store.disk.as_deref(), &self.job);
        let heal_budget = self.heal_budget;
        let edit_budget = self.edit_budget;
        let stage = job.begin(Phase::Rebuild, "parts", todo.len());
        let built: Vec<(Id, Rebuilt)> = todo
            .into_par_iter()
            .map(|(id, p)| {
                let cache = caches.get(id).unwrap_or(&empty);
                let r = match stage.step(|| id.to_string()) {
                    Ok(()) => rebuild_part_in(
                        p,
                        cache,
                        &Children::new(),
                        disk,
                        &Run {
                            job,
                            heal_budget,
                            edit_budget,
                        },
                    ),
                    Err(error) => Err(Cancelled {
                        error,
                        cache: cache.clone(),
                    }),
                };
                (id.clone(), r)
            })
            .collect();
        drop(stage);
        let mut stopped = None;
        for (id, r) in built {
            match r {
                Ok((r, c)) => {
                    let key = self.project.parts[&id].revision.clone();
                    self.store.caches.insert(id.clone(), c);
                    self.store.results.insert(id.clone(), (key.clone(), r));
                    self.store.noted(self.project, &id, &key);
                    self.fresh.push(id);
                }
                Err(c) => {
                    self.store.caches.insert(id, c.cache);
                    stopped.get_or_insert(c.error);
                }
            }
        }
        stopped.map_or(Ok(()), Err)
    }

    /// The rebuild of `part`, and of every part it places first.
    pub fn result(&mut self, part: &Id) -> Result<&PartResult> {
        // Found current already at this epoch and these pins: nothing it
        // reads has changed (issue #235: each check of the benchmark's
        // root walked all 10,000 parts, several times an edit).
        if let Some(stamp) = &self.stamp
            && self.store.verified.holds(stamp, part)
            && self.store.results.contains_key(part)
        {
            self.store.budget.touch(part);
            return Ok(&self.store.results[part].1);
        }
        let p = self.project.part(part)?;
        let (key, children) = self.children(p, &Rev::Working)?;
        let fresh = self.store.results.get(part).is_some_and(|(k, _)| *k == key);
        if fresh {
            self.store.budget.touch(part);
        } else {
            let empty = Cache::new();
            let cache = self.store.caches.get(part).unwrap_or(&empty);
            let disk = self.store.disk.as_deref();
            let (result, cache) = match rebuild_part_in(
                p,
                cache,
                &children,
                disk,
                &Run {
                    job: &self.job,
                    heal_budget: self.heal_budget,
                    edit_budget: self.edit_budget,
                },
            ) {
                Ok(done) => done,
                Err(c) => {
                    self.store.caches.insert(part.clone(), c.cache);
                    return Err(c.error);
                }
            };
            self.store.caches.insert(part.clone(), cache);
            self.store
                .results
                .insert(part.clone(), (key.clone(), result));
            self.store.noted(self.project, part, &key);
            self.fresh.push(part.clone());
        }
        if let Some(stamp) = &self.stamp {
            self.store.verified.note(stamp, part);
        }
        Ok(&self.store.results[part].1)
    }

    /// The rebuild of `part` as release `rev` has it.
    fn pinned_result(&mut self, part: &Id, rev: &Rev, pinned: &Pinned) -> Result<&PartResult> {
        let at = (part.clone(), rev.clone());
        let (key, children) = self.children(&pinned.part, rev)?;
        let fresh = self.store.pinned.get(&at).is_some_and(|(k, _)| *k == key);
        if !fresh {
            let empty = Cache::new();
            let cache = self.store.pinned_caches.get(&at).unwrap_or(&empty);
            let disk = self.store.disk.as_deref();
            match rebuild_part_in(
                &pinned.part,
                cache,
                &children,
                disk,
                &Run {
                    job: &self.job,
                    heal_budget: self.heal_budget,
                    edit_budget: self.edit_budget,
                },
            ) {
                Ok((result, cache)) => {
                    self.store.pinned_caches.insert(at.clone(), cache);
                    self.store.pinned.insert(at.clone(), (key, result));
                }
                Err(c) => {
                    self.store.pinned_caches.insert(at, c.cache);
                    return Err(c.error);
                }
            }
        }
        Ok(&self.store.pinned[&at].1)
    }

    /// The models what `p` (`part` at `rev`) places, by part and
    /// revision, each found first, and the key of its rebuild: its files'
    /// revision and those models' hashes. A cancel is the request's, never
    /// a child's failure: it stops the walk.
    fn children(&mut self, p: &Part, rev: &Rev) -> Result<(String, Children)> {
        let mut key = p.revision.clone();
        let mut children = Children::new();
        if !reads_parts(p) {
            return Ok((key, children));
        }
        self.store.walked += 1;
        let node = (p.id.clone(), rev.clone());
        // The parts it places as they are now, built side by side first.
        if *rev == Rev::Working {
            let placed: Vec<Id> = p
                .order()
                .iter()
                .filter_map(|fid| reads_node(p.features.get(fid)?.as_ref().ok()?))
                .filter(|(_, r)| *r == Rev::Working)
                .map(|(part, _)| part)
                .filter(|id| !self.has_model(id))
                .collect();
            self.build_parts(&placed)?;
        }
        for fid in p.order() {
            let Some(Ok(f)) = p.features.get(fid) else {
                continue;
            };
            let Some(at) = reads_node(f) else {
                continue;
            };
            if children.contains_key(&at) {
                continue;
            }
            let (i_part, i_rev) = (&at.0, &at.1);
            let m = if *rev != Rev::Working && *i_rev == Rev::Working {
                Err(match f {
                    Feature::Insert(_) => insert_working_in_release(&node, i_part),
                    _ => working_in_release(&node, i_part),
                })
            } else if self.cycles.closes(&node, &at) {
                Err(cycle_error(&self.cycles, &node, &at))
            } else {
                self.model(i_part, i_rev)
            };
            if let Err(e) = &m
                && e.code == Code::Cancelled
            {
                return Err(e.clone());
            }
            children.insert(at, m);
        }
        // A pattern that follows a part's places reads them: only then do
        // they key the rebuild, so every other assembly keys as before.
        let follows = p
            .features
            .values()
            .any(|f| matches!(f, Ok(Feature::InstancePattern(x)) if x.form.driven()));
        let mut h = blake3::Hasher::new();
        for ((c, crev), m) in &children {
            let what = match m {
                Ok(m) if follows => format!("{} {:?} {}", m.hash, m.pin, m.places_hash),
                Ok(m) => format!("{} {:?}", m.hash, m.pin),
                Err(e) => serde_json::to_string(&e.code).expect("codes serialize"),
            };
            h.update(format!("{c} {} {what}\n", crev.text()).as_bytes());
        }
        key = format!("{key}+{}", &h.finalize().to_hex()[..32]);
        // What it places is in its models now: their parts' rebuilds may
        // go, past the budget.
        self.trim();
        Ok((key, children))
    }

    /// The model of `part` at `rev`: what an instance of it places.
    pub fn model(&mut self, part: &Id, rev: &Rev) -> Result<Arc<Model>> {
        match rev {
            Rev::Working => {
                let p = self.project.part(part).map_err(|_| {
                    Error::new(Code::NotFound, format!("no part {part} to place"))
                        .with("part", part)
                })?;
                // A part's model needs only its revision; an assembly's,
                // what it places too (its rebuild's key). A root of
                // 100,000 occurrences isn't gathered again per request.
                if is_leaf(self.project, part) && self.has_model(part) {
                    self.store.budget.touch(part);
                    return Ok(Arc::clone(&self.store.models[part].1));
                }
                self.result(part)?;
                let (key, result) = &self.store.results[part];
                if let Some((k, m)) = self.store.models.get(part)
                    && k == key
                {
                    return Ok(Arc::clone(m));
                }
                let m = Arc::new(model_of(p, rev, result));
                let (key, leaf) = (key.clone(), is_leaf(self.project, part));
                self.store.models.insert(part, key, Arc::clone(&m), leaf);
                Ok(m)
            }
            Rev::Label(_) | Rev::Foreign { .. } => {
                let pinned = match self.pins.get(&(part.clone(), rev.clone())) {
                    Some(Ok(p)) => Arc::clone(p),
                    Some(Err(e)) => return Err(e.clone()),
                    None => {
                        return Err(Error::new(
                            Code::Internal,
                            format!(
                                "{} wasn't looked up before the rebuild",
                                node_text(&(part.clone(), rev.clone()))
                            ),
                        ));
                    }
                };
                let result = self.pinned_result(part, rev, &pinned)?;
                let mut m = model_of(&pinned.part, rev, result);
                m.pin = Some(pinned.pin.clone());
                Ok(Arc::new(m))
            }
        }
    }
}

impl Rebuild<'_> {
    /// The files of `part` at `rev`, without its rebuild, which the budget
    /// may have let go (its model is kept).
    pub(crate) fn files(&mut self, part: &Id, rev: &Rev) -> Result<&Part> {
        if *rev == Rev::Working {
            return self.project.part(part);
        }
        self.model(part, rev)?;
        let Some(Ok(pinned)) = self.pins.get(&(part.clone(), rev.clone())) else {
            unreachable!("the model was found")
        };
        Ok(&pinned.part)
    }

    /// Whether `part` at `rev` is a working part that reads no other
    /// ([`is_leaf`]): its rebuild is one the budget may let go, and its
    /// model is kept.
    pub(crate) fn leaf(&self, part: &Id, rev: &Rev) -> bool {
        *rev == Rev::Working && is_leaf(self.project, part)
    }

    /// `part` at `rev` as rebuilt, every part it places first: its files,
    /// its rebuild, and for a release label how the label resolved.
    pub fn node(&mut self, part: &Id, rev: &Rev) -> Result<(Part, PartResult, Option<Pin>)> {
        let pin = match rev {
            Rev::Working => None,
            _ => self.model(part, rev)?.pin.clone(),
        };
        let (p, result) = self.seen(part, rev)?;
        Ok((p.clone(), result.clone(), pin))
    }

    /// [`Rebuild::node`]'s part and rebuild, not copied.
    pub(crate) fn seen(&mut self, part: &Id, rev: &Rev) -> Result<(&Part, &PartResult)> {
        self.model(part, rev)?;
        Ok(match rev {
            Rev::Working => (self.project.part(part)?, self.result(part)?),
            Rev::Label(_) | Rev::Foreign { .. } => {
                let at = (part.clone(), rev.clone());
                let Some(Ok(pinned)) = self.pins.get(&at) else {
                    unreachable!("the model was found")
                };
                (&pinned.part, &self.store.pinned[&at].1)
            }
        })
    }
}

/// The model of `p` at `rev` from its rebuild.
fn model_of(p: &Part, rev: &Rev, result: &PartResult) -> Model {
    if p.file.as_ref().is_ok_and(|f| f.kind == PartKind::Assembly) {
        let mut m = Model::of_assembly(result);
        m.assembly = true;
        m
    } else {
        Model::of_part(p, rev, result)
    }
}

/// Every release label `project`'s instances reach, at any depth, its own
/// and other projects', each looked up by `look` once: what [`Rebuild`]
/// reads labels from.
pub fn pins(
    project: &Project,
    look: impl FnMut(&Id, &Rev, Option<&str>) -> Result<Pinned>,
) -> Pins {
    pins_from(project, Vec::new(), look)
}

/// [`pins`], with the labels in `todo` too, and every label they reach.
pub fn pins_from(
    project: &Project,
    todo: Vec<Node>,
    mut look: impl FnMut(&Id, &Rev, Option<&str>) -> Result<Pinned>,
) -> Pins {
    let mut out = Pins::new();
    let labels = |p: &Part, within: Option<String>| -> Vec<(Node, Option<String>)> {
        p.order()
            .iter()
            .filter_map(|fid| reads_node(p.features.get(fid)?.as_ref().ok()?))
            .filter(|(_, rev)| *rev != Rev::Working)
            .map(|n| (n, within.clone()))
            .collect()
    };
    // Each label with the commit of the project's own release whose files
    // placed it, if any: another project's label is read through the lock
    // committed with that release (#309).
    let mut todo: Vec<(Node, Option<String>)> = todo.into_iter().map(|n| (n, None)).collect();
    for p in project.parts.values() {
        todo.extend(labels(p, None));
    }
    while let Some((at, within)) = todo.pop() {
        if out.contains_key(&at) {
            continue;
        }
        let r = look(&at.0, &at.1, within.as_deref()).map(Arc::new);
        if let Ok(p) = &r {
            let inner = match (&at.1, &p.pin.commit) {
                (Rev::Label(_), Some(c)) => Some(c.clone()),
                _ => within,
            };
            todo.extend(labels(&p.part, inner));
        }
        out.insert(at, r);
    }
    out
}

/// The parts that make up the project's model when nothing narrower is
/// asked for: its one root assembly (one no assembly places) if it has
/// exactly one, else every part that isn't an assembly, as before
/// assemblies.
pub fn shown_parts(project: &Project) -> Vec<Id> {
    match top_assemblies(project).as_slice() {
        [one] => vec![one.clone()],
        _ => project
            .parts
            .iter()
            .filter(|(_, p)| !is_assembly(p))
            .map(|(id, _)| id.clone())
            .collect(),
    }
}

fn is_assembly(p: &Part) -> bool {
    p.file.as_ref().is_ok_and(|f| f.kind == PartKind::Assembly)
}

/// The project's top assemblies, in ID order: those no part places.
pub fn top_assemblies(project: &Project) -> Vec<Id> {
    let placed: BTreeSet<&Id> = project
        .parts
        .values()
        .flat_map(|p| {
            p.features.values().filter_map(|f| match f {
                Ok(Feature::Instance(i)) => Some(&i.part),
                _ => None,
            })
        })
        .collect();
    project
        .parts
        .iter()
        .filter(|(id, p)| is_assembly(p) && !placed.contains(id))
        .map(|(id, _)| id.clone())
        .collect()
}

/// The parts `part` places at `working`, at any depth, whose own file
/// can't be read, in ID order: an instance of one builds, and holds
/// nothing (#2278).
pub(crate) fn placed_unread(project: &Project, part: &Id) -> Vec<Id> {
    let mut out = placed_parts(project, part);
    out.retain(|id| project.parts.get(id).is_some_and(|p| p.file.is_err()));
    out.sort();
    out
}

/// The assemblies assembly `part` places at `working`, at any depth
/// ([`placed_parts`]).
pub fn placed_assemblies(project: &Project, part: &Id) -> Vec<Id> {
    let mut out = placed_parts(project, part);
    out.retain(|id| {
        project
            .parts
            .get(id)
            .is_some_and(|p| crate::part::part_kind(p) == PartKind::Assembly)
    });
    out
}

/// The parts and assemblies assembly `part` places at `working`, at any
/// depth, each once however often it is placed, as a depth-first walk of
/// the instances in list order meets them. Instances at a label are left
/// out: a release was rebuilt clean when it was made. A part that isn't
/// there is passed over, and a cycle is walked once.
pub(crate) fn placed_parts(project: &Project, part: &Id) -> Vec<Id> {
    fn walk<'p>(
        project: &'p Project,
        at: &'p Part,
        seen: &mut BTreeSet<&'p Id>,
        out: &mut Vec<Id>,
    ) {
        for fid in at.order() {
            let Some(Ok(Feature::Instance(i))) = at.features.get(fid) else {
                continue;
            };
            if i.rev != Rev::Working || seen.contains(&i.part) {
                continue;
            }
            let Some(p) = project.parts.get(&i.part) else {
                continue;
            };
            seen.insert(&i.part);
            out.push(i.part.clone());
            walk(project, p, seen, out);
        }
    }
    let mut out = Vec::new();
    if let Some(p) = project.parts.get(part) {
        walk(project, p, &mut BTreeSet::from([&p.id]), &mut out);
    }
    out
}

/// How `assembly.move` moves an instance.
pub struct Move {
    pub placement: Option<crate::proto::PlacementArg>,
    pub translate: Option<[serde_json::Value; 3]>,
    pub axis: Option<[f64; 3]>,
    pub angle: Option<serde_json::Value>,
    /// The point the turn's axis runs through; the origin when `None`.
    pub about: Option<[serde_json::Value; 3]>,
}

/// Where `how` puts instance `inst` (in an assembly whose default unit is
/// `unit` and parameters `env`): a placement first (what it leaves out
/// stays), then a turn of `angle` about `axis` through `about` (else its
/// origin), then `translate`, in the assembly's frame.
pub fn move_pose(
    inst: &Instance,
    how: Move,
    unit: crate::units::Unit,
    env: &crate::expr::Env,
) -> Result<Pose> {
    use crate::units::{Field, Quantity};
    let lookup = |n: &str| env.get(n);
    let mut pose = inst.pose;
    if let Some(arg) = how.placement {
        if let Some(origin) = arg.origin {
            for (i, v) in origin.iter().enumerate() {
                let q = Quantity::from_json_as(v, Field::Length(unit), &lookup)
                    .map_err(|e| e.with("pointer", format!("/placement/origin/{i}")))?;
                pose.origin_m[i] = q.meters();
            }
        }
        if let Some(z) = arg.z {
            pose.z = z;
        }
        if let Some(x) = arg.x {
            pose.x = x;
        }
    }
    if how.about.is_some() && (how.axis.is_none() || how.angle.is_none()) {
        return Err(Error::new(
            Code::InvalidParam,
            "about is the point a turn's axis runs through: give axis and angle too",
        )
        .with("param", "about"));
    }
    match (how.axis, how.angle) {
        (None, None) => {}
        (Some(axis), Some(angle)) => {
            let a = Quantity::from_json_as(&angle, Field::Angle, &lookup)
                .map_err(|e| e.with("param", "angle"))?;
            let axis = Vector3::new(axis[0], axis[1], axis[2])
                .normalize()
                .ok_or_else(|| {
                    Error::new(Code::InvalidParam, "the axis has no direction")
                        .with("param", "axis")
                })?;
            let turn = Rigid::rotation(axis, a.radians());
            let v = |a: [f64; 3]| Vector3::new(a[0], a[1], a[2]);
            let z = turn.apply_vector(v(pose.z));
            let x = turn.apply_vector(v(pose.x));
            pose.z = [z.x, z.y, z.z];
            pose.x = [x.x, x.y, x.z];
            if let Some(about) = &how.about {
                let mut c = [0.0; 3];
                for (i, q) in about.iter().enumerate() {
                    c[i] = Quantity::from_json_as(q, Field::Length(unit), &lookup)
                        .map_err(|e| e.with("pointer", format!("/about/{i}")))?
                        .meters();
                }
                let r = turn.apply_vector(Vector3::new(
                    pose.origin_m[0] - c[0],
                    pose.origin_m[1] - c[1],
                    pose.origin_m[2] - c[2],
                ));
                pose.origin_m = [c[0] + r.x, c[1] + r.y, c[2] + r.z];
            }
        }
        _ => {
            return Err(
                Error::new(Code::InvalidParam, "a turn needs both an axis and an angle")
                    .with("param", "angle"),
            );
        }
    }
    if let Some(t) = how.translate {
        for (i, v) in t.iter().enumerate() {
            let q = Quantity::from_json_as(v, Field::Length(unit), &lookup)
                .map_err(|e| e.with("pointer", format!("/translate/{i}")))?;
            pose.origin_m[i] += q.meters();
        }
    }
    // A quarter turn leaves 6.1e-17 where 0 is meant (issue #108).
    let pose = pose.snapped();
    pose_rigid(&pose)?;
    Ok(pose)
}

/// Instance `instance` of assembly `p`, which `assembly.move` and
/// `assembly.solve` may move: `wrong_part_kind` outside an assembly,
/// `reference_wrong_kind` for a feature that isn't an instance,
/// `instance_fixed` for one fixed where it is.
pub fn movable(p: &Part, iid: &Id) -> Result<Instance> {
    if crate::part::part_kind(p) != PartKind::Assembly {
        return Err(Error::new(
            Code::WrongPartKind,
            format!("{} is a part; only an assembly's instances move", p.id),
        )
        .with("part", &p.id));
    }
    let Feature::Instance(inst) = crate::part::feature(p, iid)?.clone() else {
        return Err(
            Error::new(Code::ReferenceWrongKind, format!("{iid} isn't an instance"))
                .with("feature", iid),
        );
    };
    if inst.fixed {
        return Err(Error::new(
            Code::InstanceFixed,
            format!("{iid} is fixed where it is; free it with feature.edit (fixed: false)"),
        )
        .with("feature", iid));
    }
    Ok(inst)
}

/// `assembly.move`: moves instance `instance` of assembly `part` where
/// `how` puts it, and writes the poses its mates then solve to, every
/// instance that moves in one change (see [`crate::mate::after_moves`]).
/// A fixed instance is `instance_fixed`.
pub fn moved(
    session: &mut crate::session::Session,
    part: &str,
    instance: &str,
    how: Move,
    expected: Option<&str>,
) -> Result<serde_json::Value> {
    let pid = crate::part::part_id(part)?;
    let iid = crate::part::feature_id(instance)?;
    let unit = session.project().manifest.default_unit;
    let p = session.project().part(&pid)?;
    crate::part::check_revision(p, expected)?;
    let inst = movable(p, &iid)?;
    let env = p.env.clone();
    let pose = move_pose(&inst, how, unit, &env)?;
    let solved = crate::mate::after_moves(session, &pid, &[(iid.clone(), pose)])?;
    let writes = solved.writes(session.project().part(&pid)?);
    let list = crate::part::order(session.project().part(&pid)?)?;
    let refs: Vec<(&Id, &Feature)> = writes.iter().map(|(id, f)| (id, f)).collect();
    let revision = crate::save::save(session, &pid, &refs, list)?;
    let pose = match writes.iter().find(|(id, _)| *id == iid) {
        Some((_, Feature::Instance(i))) => i.pose,
        _ => pose,
    };
    let moved: Vec<&Id> = writes.iter().map(|(id, _)| id).collect();
    Ok(
        serde_json::json!({"part": pid, "instance": iid, "pose": pose.to_json(),
                          "moved": moved, "held": solved.held, "revision": revision}),
    )
}

/// `assembly.tree`: assembly `part`'s instances, each with its part,
/// revision and how it resolved, whether it is fixed, its pose in the
/// assembly, what its mates leave it, a subassembly's instances under it,
/// and why it failed; its instance patterns, each with its copies; and
/// `failing`, every feature of it that doesn't build.
pub fn tree(
    session: &mut crate::session::Session,
    part: &str,
    path: Option<&str>,
    depth: Option<u32>,
) -> Result<serde_json::Value> {
    let pid = crate::part::part_id(part)?;
    let mut p = session.project().part(&pid)?.clone();
    if crate::part::part_kind(&p) != PartKind::Assembly {
        return Err(Error::new(
            Code::WrongPartKind,
            format!("{pid} is a part, not an assembly"),
        )
        .with("part", &pid));
    }
    let top = session.rebuilt(&pid)?.clone();
    let mut result = top.clone();
    // Down `path` to the subassembly the tree starts at, its pose
    // composed on the way.
    let mut at = Rigid::IDENTITY;
    let mut prefix = Vec::new();
    for step in path
        .into_iter()
        .flat_map(|t| t.split('/'))
        .filter(|s| !s.is_empty())
    {
        let not_found = || {
            Error::new(
                Code::NotFound,
                format!("{pid} has no subassembly at {}", path.unwrap_or_default()),
            )
            .with("part", &pid)
            .with("path", path.unwrap_or_default())
        };
        let fid = Id::parse(step, "instance").map_err(|_| not_found())?;
        let placed = result
            .output(&fid)
            .and_then(Output::instance)
            .filter(|i| i.rev == Rev::Working)
            .ok_or_else(not_found)?
            .clone();
        let child = session
            .project()
            .part(&placed.part)
            .map_err(|_| not_found())?
            .clone();
        if crate::part::part_kind(&child) != PartKind::Assembly {
            return Err(not_found());
        }
        at = at.then_after(&placed.pose);
        prefix.push(fid);
        result = session.rebuilt(&placed.part)?.clone();
        p = child;
    }
    let instances = nodes(
        session,
        &p,
        &result,
        &at,
        &prefix,
        depth.unwrap_or(u32::MAX),
    )?;
    // Each mate of the assembly shown: its form, state, value and stop.
    let unit = session.project().manifest.default_unit;
    let mates: Vec<serde_json::Value> = result
        .features
        .iter()
        .filter_map(|(fid, r)| {
            let Some(Ok(Feature::Mate(doc))) = p.features.get(fid) else {
                return None;
            };
            let mut m = serde_json::json!({"id": fid, "form": doc.form.as_str()});
            match r {
                Ok(Output::Mate(x)) => {
                    m["state"] = serde_json::json!(crate::mate::mate_state(x.state));
                    if let Some(vals) = &x.values {
                        let (value, limit) = crate::mate::values_json(vals, unit);
                        m["value"] = value;
                        if limit.as_object().is_some_and(|o| !o.is_empty()) {
                            m["limit"] = limit;
                        }
                    }
                }
                _ => m["state"] = serde_json::json!("failing"),
            }
            Some(m)
        })
        .collect();
    let mut v = serde_json::json!({"part": pid, "revision": session.project().part(&pid)?.revision,
                                   "instances": instances, "mates": mates});
    if !prefix.is_empty() {
        v["path"] = serde_json::json!(path_text(&prefix));
        v["of"] = serde_json::json!(p.id);
    }
    // Every feature of the assembly that fails, mates included, which the
    // tree doesn't list (issue #123: its instances may place while a mate
    // holding them fails).
    let failing: Vec<serde_json::Value> = result
        .features
        .iter()
        .filter_map(|(fid, r)| {
            let e = r.as_ref().err()?;
            let ty = p.features.get(fid)?.as_ref().ok().map(Feature::type_name);
            Some(serde_json::json!({"id": fid, "type": ty, "error": e}))
        })
        .collect();
    if !failing.is_empty() {
        v["failing"] = serde_json::json!(failing);
    }
    // A mate that fails here, or in an assembly placed below, leaves
    // instances where a solve without it put them (issue #155).
    let mut assemblies = vec![p.id.clone()];
    assemblies.extend(placed_assemblies(session.project(), &p.id));
    let warnings = crate::mate::failing_warnings(session, &assemblies, "");
    if !warnings.is_empty() {
        v["warnings"] = serde_json::json!(warnings);
    }
    Ok(v)
}

/// The tree under `p`, rebuilt as `result`, placed at `at` with its
/// instances' paths starting with `prefix`.
fn nodes(
    session: &mut crate::session::Session,
    p: &Part,
    result: &PartResult,
    at: &Rigid,
    prefix: &[Id],
    depth: u32,
) -> Result<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    for (fid, r) in &result.features {
        // A pattern's copies, each under the pattern with its seed.
        if let Some(Ok(Feature::InstancePattern(_))) = p.features.get(fid) {
            let mut v = serde_json::json!({"id": fid, "type": "instance_pattern",
                                           "ok": r.is_ok()});
            match r {
                Err(e) => v["error"] = serde_json::json!(e),
                Ok(o) => {
                    let copies: Vec<serde_json::Value> = o
                        .copies()
                        .map(|c| c.copies.as_slice())
                        .unwrap_or_default()
                        .iter()
                        .map(|c| {
                            let mut path = prefix.to_vec();
                            path.extend([Id::copy(fid, &c.key), c.seed.clone()]);
                            serde_json::json!({
                                "path": path_text(&path),
                                "seed": c.seed,
                                "part": c.placed.part,
                                "rev": c.placed.rev.to_json(),
                                "pose": rigid_pose(&at.then_after(&c.placed.pose)).to_json(),
                            })
                        })
                        .collect();
                    v["copies"] = serde_json::json!(copies);
                }
            }
            out.push(v);
            continue;
        }
        let Some(Ok(Feature::Instance(inst))) = p.features.get(fid) else {
            continue;
        };
        let mut path = prefix.to_vec();
        path.push(fid.clone());
        let mut v = serde_json::json!({"id": fid, "path": path_text(&path), "part": inst.part,
                                       "rev": inst.rev.to_json(), "ok": r.is_ok()});
        if inst.fixed {
            v["fixed"] = serde_json::json!(true);
        }
        // What its assembly's mates leave it.
        if let Some(b) = result.solve.as_ref().and_then(|s| s.instance(fid)) {
            v["solve"] = crate::mate::body_json(b);
        }
        match r {
            Err(e) => v["error"] = serde_json::json!(e),
            Ok(o) => {
                let placed = o.instance().expect("an instance places");
                let here = at.then_after(&placed.pose);
                v["pose"] = rigid_pose(&here).to_json();
                if let Some(pin) = &placed.model.pin {
                    v["pin"] = pin.to_json();
                }
                // A subassembly's own instances, as its revision has them.
                let child = match &inst.rev {
                    Rev::Working => session.project().part(&inst.part).ok().cloned(),
                    rev => crate::release::pinned_rev(session, &inst.part, rev)
                        .ok()
                        .map(|x| x.part),
                };
                if let Some(c) =
                    child.filter(|c| c.file.as_ref().is_ok_and(|f| f.kind == PartKind::Assembly))
                {
                    let r = match &inst.rev {
                        Rev::Working => session.rebuilt(&inst.part)?.clone(),
                        rev => match session
                            .store()
                            .pinned
                            .get(&(inst.part.clone(), rev.clone()))
                        {
                            Some((_, r)) => r.clone(),
                            None => continue,
                        },
                    };
                    v["kind"] = serde_json::json!("assembly");
                    if depth > 1 {
                        let below = nodes(session, &c, &r, &here, &path, depth - 1)?;
                        v["instances"] = serde_json::json!(below);
                    } else {
                        // Below the depth asked for: asked for by path.
                        v["more"] = serde_json::json!(true);
                    }
                }
            }
        }
        out.push(v);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::files::PartFile;
    use crate::doc::project::{feature_path, part_path, write_json};
    use crate::session::Session;
    use crate::testing::{call, fresh};
    use serde_json::{Value, json};
    use std::path::Path;

    /// #2401: a rebuild from nothing lets go of the parts an assembly
    /// places, not of what it places of them.
    #[test]
    fn parts_let_go_are_placed_without_being_built_again() {
        let (_dir, mut s) = crate::field::tests::beside_plain_parts();
        let (project, pins) = (s.project().clone(), s.pins().unwrap());
        let placed = placed_anywhere(&project);
        assert_eq!(placed.len(), 7, "{placed:?}");
        let (leaves, over): (Vec<Id>, Vec<Id>) = project
            .parts
            .keys()
            .cloned()
            .partition(|id| is_leaf(&project, id));
        let mut whole = Rebuild::new(&project, &pins, Store::default());
        let mut r = Rebuild::new(&project, &pins, Store::default());
        for some in leaves.chunks(3) {
            r.build_parts(some).unwrap();
            r.let_go(&placed).unwrap();
            assert!(r.store.results.is_empty() && r.store.caches.is_empty());
        }
        for asm in &over {
            let hash = r.result(asm).unwrap().hash.clone();
            assert_eq!(hash, whole.result(asm).unwrap().hash);
        }
        assert_eq!(r.fresh, over);
    }

    #[test]
    fn a_subassembly_moved_with_its_contents_moved_back_changes_the_hash() {
        // #1606: s1 a quarter metre further along x and its r a quarter
        // metre back. Every occurrence keeps its pose to the bit, but
        // s1's own frame, which a connector may be at, has moved.
        let (dir, mut s) = project();
        call(
            &mut s,
            "part.create",
            json!({"part": "stage", "kind": "assembly"}),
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
            "frame",
            "s1",
            "stage",
            json!("working"),
            [0.25, 0.0, 0.0],
        );
        s.refresh().unwrap();
        let before = s.model(&id("frame"), &Rev::Working).unwrap();
        let repose = |asm: &str, inst: &str, part: &str, origin: [f64; 3]| {
            let v = json!({"format": 4, "kind": "ryucad.feature", "type": "instance",
                           "part": part, "rev": "working",
                           "pose": {"origin_m": origin, "z": [0, 0, 1], "x": [1, 0, 0]}});
            write_json(&feature_path(dir.path(), &id(asm), &id(inst)), &v).unwrap();
        };
        repose("frame", "s1", "stage", [0.5, 0.0, 0.0]);
        repose("stage", "r", "plate", [-0.25, 0.0, 0.0]);
        s.refresh().unwrap();
        let after = s.model(&id("frame"), &Rev::Working).unwrap();
        let poses = |m: &Model| {
            m.occurrences
                .iter()
                .map(|o| pose_bits(&o.pose))
                .collect::<Vec<_>>()
        };
        assert_eq!(poses(&before), poses(&after));
        assert_ne!(before.frames, after.frames);
        assert_ne!(after.hash, before.hash);
    }

    #[test]
    fn an_assembly_model_keeps_its_subassemblies_frames() {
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
            json!({"part": "empty", "kind": "assembly"}),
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
            "frame",
            "s1",
            "stage",
            json!("working"),
            [0.1, 0.0, 0.0],
        );
        place_in(
            dir.path(),
            "stage",
            "inner",
            "empty",
            json!("working"),
            [0.0, 0.02, 0.0],
        );
        s.refresh().unwrap();
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        let frames: Vec<(String, [f64; 3])> = m
            .frames
            .iter()
            .map(|(p, r)| {
                let t = r.translation_part();
                (path_text(p), [t.x, t.y, t.z])
            })
            .collect();
        assert_eq!(
            frames,
            [
                ("s1".to_owned(), [0.1, 0.0, 0.0]),
                ("s1/inner".to_owned(), [0.1, 0.02, 0.0])
            ]
        );
        // Another empty subassembly changes the model's hash: no
        // occurrence's pose covers it.
        let before = m.hash.clone();
        place_in(
            dir.path(),
            "stage",
            "inner2",
            "empty",
            json!("working"),
            [0.0, 0.03, 0.0],
        );
        s.refresh().unwrap();
        assert_ne!(s.model(&id("frame"), &Rev::Working).unwrap().hash, before);
    }

    #[test]
    fn labels_instances_name_are_looked_up_again_when_the_files_change() {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "a"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "a", "type": "box", "id": "x", "params": {"x": 1, "y": 2, "z": 3}}),
        )
        .unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "asm", "kind": "assembly"}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "asm", "type": "instance", "id": "i", "of": "a"}),
        )
        .unwrap();
        assert!(s.pins().unwrap().is_empty());
        // An instance at a label, written behind the session's back.
        place_in(dir.path(), "asm", "j", "a", json!({"label": "A"}), [0.0; 3]);
        s.refresh().unwrap();
        let pins = s.pins().unwrap();
        assert_eq!(pins.len(), 1, "{pins:?}");
    }

    #[test]
    fn an_assembly_found_current_is_answered_without_walking_what_it_places() {
        let (_dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "a"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "a", "type": "box", "id": "x", "params": {"x": 1, "y": 2, "z": 3}}),
        )
        .unwrap();
        for (asm, of) in [("sub", "a"), ("top", "sub")] {
            call(
                &mut s,
                "part.create",
                json!({"part": asm, "kind": "assembly"}),
            )
            .unwrap();
            call(
                &mut s,
                "feature.add",
                json!({"part": asm, "type": "instance", "id": "i", "of": of}),
            )
            .unwrap();
        }
        let top = Id::parse("top", "part").unwrap();
        let first = s.rebuilt(&top).unwrap().hash.clone();
        let walked = s.store().walked;
        // Nothing changed: the same result, with nothing walked again.
        assert_eq!(s.rebuilt(&top).unwrap().hash, first);
        assert_eq!(s.store().walked, walked);
        // A file below it changed: walked again (by the edit, which keeps
        // the assemblies it reaches current, or by the rebuild after it),
        // to the new result.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "a", "id": "x", "params": {"x": 4}}),
        )
        .unwrap();
        let after = s.rebuilt(&top).unwrap().hash.clone();
        assert!(s.store().walked > walked, "walked again");
        assert_ne!(after, first);
        // A session of its own from nothing agrees.
        let mut t = Session::open(s.root()).unwrap();
        assert_eq!(t.rebuilt(&top).unwrap().hash, after);
    }

    #[test]
    fn an_assemblys_parts_build_side_by_side_to_the_same_results() {
        let (dir, mut s) = fresh();
        for (p, x) in [("a", 1), ("b", 2), ("c", 3)] {
            call(&mut s, "part.create", json!({"part": p})).unwrap();
            call(
                &mut s,
                "feature.add",
                json!({"part": p, "type": "box", "id": "x", "params": {"x": x, "y": 2, "z": 3}}),
            )
            .unwrap();
        }
        call(
            &mut s,
            "part.create",
            json!({"part": "asm", "kind": "assembly"}),
        )
        .unwrap();
        for p in ["a", "b", "c"] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "asm", "type": "instance", "id": format!("i{p}"), "of": p}),
            )
            .unwrap();
        }
        // From nothing, on one thread and on four: the assembly builds its
        // parts first, each once, to the same results.
        let built = |threads| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let mut t = Session::open(dir.path()).unwrap();
            let asm = Id::parse("asm", "part").unwrap();
            let hash = pool.install(|| t.rebuilt(&asm).unwrap().hash.clone());
            let parts: Vec<String> = ["a", "b", "c"]
                .iter()
                .map(|p| {
                    let r = t.rebuilt(&Id::parse(p, "part").unwrap()).unwrap();
                    assert_eq!(r.built.len(), 1, "{p} built once");
                    r.hash.clone()
                })
                .collect();
            (hash, parts)
        };
        assert_eq!(built(1), built(4));
    }

    pub(crate) fn id(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    /// Writes instance `inst` of `part` (at `rev`) into assembly `asm`,
    /// at `origin` in meters, listed last.
    pub(crate) fn place_in(
        root: &Path,
        asm: &str,
        inst: &str,
        part: &str,
        rev: Value,
        origin: [f64; 3],
    ) {
        let v = json!({"format": 4, "kind": "ryucad.feature", "type": "instance",
                       "part": part, "rev": rev,
                       "pose": {"origin_m": origin, "z": [0, 0, 1], "x": [1, 0, 0]}});
        write_json(&feature_path(root, &id(asm), &id(inst)), &v).unwrap();
        let p = part_path(root, &id(asm));
        let mut list = PartFile::from_json(
            &crate::doc::canonical::parse(&std::fs::read_to_string(&p).unwrap()).unwrap(),
        )
        .unwrap();
        list.features.push(id(inst));
        // Numbered as a write through the protocol would number it (a
        // part, which places nothing, numbers nothing).
        if list.kind == PartKind::Assembly && !list.items.contains_key(&id(part)) {
            let n = ryupdm::items::next(&list.items);
            list.items.insert(id(part), n);
        }
        write_json(&p, &list.to_json()).unwrap();
    }

    /// A project with parts `bolt` (a cylinder) and `plate` (a box), and
    /// an empty assembly `frame`.
    pub(crate) fn project() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "bolt"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "bolt", "type": "cylinder", "id": "shank",
                   "params": {"radius": 3, "height": 20}}),
        )
        .unwrap();
        call(&mut s, "part.create", json!({"part": "plate"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "box", "id": "slab",
                   "params": {"x": 100, "y": 50, "z": 5}}),
        )
        .unwrap();
        call(
            &mut s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
        (dir, s)
    }

    fn origin(o: &Occurrence) -> [f64; 3] {
        let t = o.pose.translation_part();
        [t.x, t.y, t.z]
    }

    fn paths(m: &Model) -> Vec<String> {
        m.occurrences
            .iter()
            .map(|o| {
                let p: Vec<&str> = o.path.iter().map(Id::as_str).collect();
                format!("{} {}", p.join("/"), o.part)
            })
            .collect()
    }

    #[test]
    fn an_assembly_places_its_parts() {
        let (dir, mut s) = project();
        let r = dir.path();
        place_in(
            r,
            "frame",
            "base",
            "plate",
            json!("working"),
            [0.0, 0.0, 0.0],
        );
        place_in(
            r,
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.01, 0.02, 0.005],
        );
        place_in(
            r,
            "frame",
            "b2",
            "bolt",
            json!("working"),
            [0.09, 0.02, 0.005],
        );
        s.refresh().unwrap();
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        assert_eq!(paths(&m), ["base plate", "b1 bolt", "b2 bolt"]);
        assert_eq!(origin(&m.occurrences[1]), [0.01, 0.02, 0.005]);
        assert_eq!(origin(&m.occurrences[2]), [0.09, 0.02, 0.005]);
        // Both bolts place the one body.
        let bolt = s
            .rebuilt(&id("bolt"))
            .unwrap()
            .output(&id("shank"))
            .unwrap()
            .hash()
            .to_owned();
        assert_eq!(m.occurrences[1].solids[0].built.hash, bolt);
        assert!(Arc::ptr_eq(
            &m.occurrences[1].solids[0].built,
            &m.occurrences[2].solids[0].built
        ));
        let result = s.rebuilt(&id("frame")).unwrap();
        assert_eq!(result.failed(), 0);
        let placed = result.output(&id("b1")).unwrap().instance().unwrap();
        assert_eq!(placed.part, id("bolt"));
    }

    #[test]
    fn subassemblies_nest_and_compose_their_poses() {
        let (dir, mut s) = project();
        let r = dir.path();
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        place_in(
            r,
            "pair",
            "left",
            "bolt",
            json!("working"),
            [-0.01, 0.0, 0.0],
        );
        place_in(
            r,
            "pair",
            "right",
            "bolt",
            json!("working"),
            [0.01, 0.0, 0.0],
        );
        place_in(
            r,
            "frame",
            "base",
            "plate",
            json!("working"),
            [0.0, 0.0, 0.0],
        );
        place_in(
            r,
            "frame",
            "p1",
            "pair",
            json!("working"),
            [0.05, 0.025, 0.005],
        );
        s.refresh().unwrap();
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        assert_eq!(paths(&m), ["base plate", "p1/left bolt", "p1/right bolt"]);
        assert_eq!(origin(&m.occurrences[1]), [0.04, 0.025, 0.005]);
        assert_eq!(
            origin(&m.occurrences[2]),
            [0.060000000000000005, 0.025, 0.005]
        );
    }

    /// Writes an insert of `of` at `rev` into part `part`, listed last.
    pub(crate) fn insert_in(root: &Path, part: &str, id_: &str, of: &str, rev: Value) {
        let f = json!({"format": crate::doc::insert::FORMAT, "kind": "ryucad.feature",
                       "type": "insert", "part": of, "rev": rev});
        write_json(&feature_path(root, &id(part), &id(id_)), &f).unwrap();
        let p = part_path(root, &id(part));
        let mut list = PartFile::from_json(
            &crate::doc::canonical::parse(&std::fs::read_to_string(&p).unwrap()).unwrap(),
        )
        .unwrap();
        list.features.push(id(id_));
        write_json(&p, &list.to_json()).unwrap();
    }

    #[test]
    fn inserts_are_edges_and_their_cycles_are_insert_cycles() {
        let (dir, mut s) = project(); // bolt, plate, frame
        insert_in(dir.path(), "plate", "b", "bolt", json!("working"));
        insert_in(dir.path(), "bolt", "p", "plate", json!("working"));
        s.reload().unwrap();
        let e = s
            .rebuilt(&id("plate"))
            .unwrap()
            .features
            .iter()
            .find(|(f, _)| f.as_str() == "b")
            .unwrap()
            .1
            .clone()
            .unwrap_err();
        assert_eq!(e.code, Code::InsertCycle);
        assert_eq!(e.details["path"], json!(["plate", "bolt", "plate"]));
        // Asked the other way round, the same.
        let e = s
            .rebuilt(&id("bolt"))
            .unwrap()
            .features
            .iter()
            .find(|(f, _)| f.as_str() == "p")
            .unwrap()
            .1
            .clone()
            .unwrap_err();
        assert_eq!(e.code, Code::InsertCycle);
        assert!(!is_leaf(s.project(), &id("plate")));
        assert!(reads_parts(s.project().part(&id("plate")).unwrap()));
    }

    #[test]
    fn a_cycle_fails_its_instances_whichever_is_asked_first() {
        let build = |first: &str| {
            let (dir, mut s) = project();
            let r = dir.path();
            call(
                &mut s,
                "part.create",
                json!({"part": "sub", "kind": "assembly"}),
            )
            .unwrap();
            place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
            place_in(r, "frame", "s1", "sub", json!("working"), [0.0; 3]);
            place_in(r, "sub", "f1", "frame", json!("working"), [0.0; 3]);
            place_in(r, "sub", "b1", "bolt", json!("working"), [0.0; 3]);
            s.refresh().unwrap();
            s.rebuilt(&id(first)).unwrap();
            let mut out = Vec::new();
            for (asm, inst) in [
                ("frame", "s1"),
                ("sub", "f1"),
                ("frame", "base"),
                ("sub", "b1"),
            ] {
                let result = s.rebuilt(&id(asm)).unwrap();
                let r = &result
                    .features
                    .iter()
                    .find(|(f, _)| *f == id(inst))
                    .unwrap()
                    .1;
                out.push((
                    inst,
                    r.as_ref()
                        .err()
                        .map(|e| (e.code, e.details["path"].clone())),
                ));
            }
            (out, s.rebuilt(&id("frame")).unwrap().hash.clone())
        };
        let (a, ha) = build("frame");
        let (b, hb) = build("sub");
        assert_eq!(a, b);
        assert_eq!(ha, hb);
        assert_eq!(
            a[0],
            (
                "s1",
                Some((Code::AssemblyCycle, json!(["frame", "sub", "frame"])))
            )
        );
        assert_eq!(a[1].1.as_ref().unwrap().0, Code::AssemblyCycle);
        assert_eq!(a[2], ("base", None));
        assert_eq!(a[3], ("b1", None));
    }

    #[test]
    fn parts_and_assemblies_hold_their_own_features() {
        let (dir, mut s) = project();
        let r = dir.path();
        place_in(r, "bolt", "oops", "plate", json!("working"), [0.0; 3]);
        let boxed = json!({"format": 1, "kind": "ryucad.feature", "type": "box",
                           "params": {"x": "1 mm", "y": "1 mm", "z": "1 mm"},
                           "placement": {"origin": ["0 mm", "0 mm", "0 mm"],
                                         "x": [1, 0, 0], "z": [0, 0, 1]}});
        write_json(&feature_path(r, &id("frame"), &id("cube")), &boxed).unwrap();
        write_json(
            &part_path(r, &id("frame")),
            &PartFile {
                kind: PartKind::Assembly,
                features: vec![id("cube")],
                ..PartFile::default()
            }
            .to_json(),
        )
        .unwrap();
        s.refresh().unwrap();
        let e = s.rebuilt(&id("bolt")).unwrap().features[1]
            .1
            .clone()
            .unwrap_err();
        assert_eq!(
            (e.code, e.details["kind"].clone()),
            (Code::WrongPartKind, json!("part"))
        );
        let e = s.rebuilt(&id("frame")).unwrap().features[0]
            .1
            .clone()
            .unwrap_err();
        assert_eq!(
            (e.code, e.details["type"].clone()),
            (Code::WrongPartKind, json!("box"))
        );
    }

    #[test]
    fn a_missing_part_fails_its_instance() {
        let (dir, mut s) = project();
        place_in(
            dir.path(),
            "frame",
            "ghost",
            "nothing",
            json!("working"),
            [0.0; 3],
        );
        s.refresh().unwrap();
        let e = s.rebuilt(&id("frame")).unwrap().features[0]
            .1
            .clone()
            .unwrap_err();
        assert_eq!(
            (e.code, e.details["feature"].clone()),
            (Code::NotFound, json!("ghost"))
        );
    }

    #[test]
    fn an_edited_part_rebuilds_the_assemblies_over_it() {
        let (dir, mut s) = project();
        let r = dir.path();
        place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
        place_in(r, "frame", "b1", "bolt", json!("working"), [0.01, 0.0, 0.0]);
        s.refresh().unwrap();
        let before = s.rebuilt(&id("frame")).unwrap().clone();
        assert_eq!(before.built, [id("base"), id("b1")]);
        // Nothing changed: the session answers from what it built.
        assert_eq!(s.rebuilt(&id("frame")).unwrap().hash, before.hash);
        call(
            &mut s,
            "feature.edit",
            json!({"part": "bolt", "id": "shank", "params": {"radius": 4}}),
        )
        .unwrap();
        let after = s.rebuilt(&id("frame")).unwrap().clone();
        assert_ne!(after.hash, before.hash);
        // Only the instance of the bolt is placed again.
        assert_eq!(after.built, [id("b1")]);
    }

    /// [`project`] in a repository on `main`, the bolt numbered, released
    /// as A and committed, then made thicker: A and the working bolt
    /// differ.
    pub(crate) fn released() -> (tempfile::TempDir, Session) {
        use crate::git::tests::git;
        let (dir, mut s) = project();
        let r = dir.path();
        git(r, &["init", "-q", "-b", "main"]);
        call(
            &mut s,
            "props.set",
            json!({"part": "bolt", "properties": {"number": "100"}}),
        )
        .unwrap();
        call(&mut s, "release.propose", json!({"part": "bolt"})).unwrap();
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "bolt A"]);
        call(
            &mut s,
            "feature.edit",
            json!({"part": "bolt", "id": "shank", "params": {"radius": 4}}),
        )
        .unwrap();
        (dir, s)
    }

    /// Writes release `label` of `part`'s record as its working files
    /// are, past the release checks.
    fn write_record(s: &mut Session, part: &str, label: &str) {
        let content = ryupdm::content::hash(&*s, &id(part)).unwrap();
        let project = s.project().manifest.project.clone().unwrap();
        let record = ryupdm::record::Record::Release(ryupdm::record::Release {
            project,
            part: id(part),
            label: label.to_owned(),
            content,
            properties: Default::default(),
            results: Default::default(),
            built_with: ryupdm::record::BuiltWith {
                ryucad: "0.0.0".into(),
                ryukei: "0.0.0".into(),
                commit: "unknown".into(),
                product: None,
            },
            released_by: ryupdm::record::ReleasedBy {
                name: None,
                email: None,
                participant: "test".into(),
            },
            supersedes: None,
            note: None,
        });
        let at = s.root().join(record.path());
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        write_json(&at, &record.to_json()).unwrap();
        s.refresh().unwrap();
    }

    fn feature_error(s: &mut Session, asm: &str, inst: &str) -> Error {
        let result = s.rebuilt(&id(asm)).unwrap();
        let (_, r) = result
            .features
            .iter()
            .find(|(f, _)| *f == id(inst))
            .unwrap();
        r.clone().unwrap_err()
    }

    #[test]
    fn a_label_places_the_release_as_it_became_official() {
        let (dir, mut s) = released();
        let r = dir.path();
        place_in(r, "frame", "old", "bolt", json!({"label": "A"}), [0.0; 3]);
        place_in(
            r,
            "frame",
            "new",
            "bolt",
            json!("working"),
            [0.02, 0.0, 0.0],
        );
        s.refresh().unwrap();
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        let (old, new) = (&m.occurrences[0], &m.occurrences[1]);
        assert_eq!(old.rev, Rev::Label("A".into()));
        assert_ne!(old.solids[0].built.hash, new.solids[0].built.hash);
        let result = s.rebuilt(&id("frame")).unwrap();
        let placed = result.output(&id("old")).unwrap().instance().unwrap();
        let commit = crate::git::repo(r).unwrap().locate("HEAD").unwrap().0;
        assert_eq!(
            placed.model.pin,
            Some(Pin {
                commit: Some(commit),
                obsolete: false
            })
        );
        assert!(result.warnings(&id("frame")).is_empty());
        // `inspect` gives each as a part of its own, and doesn't send an
        // agent from A's to the working bolt.
        let v = call(&mut s, "inspect", json!({"part": "frame"})).unwrap();
        let revs: Vec<&Value> = v["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| &p["rev"])
            .collect();
        assert_eq!(revs.len(), 2, "{v}");
        assert!(revs.contains(&&json!({"label": "A"})) && revs.contains(&&json!("working")));
        let detail = v["detail"].as_str().unwrap();
        assert!(detail.contains("`ryucad inspect frame old`"), "{detail}");
        assert!(!detail.contains("inspect bolt"), "{detail}");
        // A's body is the bolt's as it was released.
        let a = crate::release::pinned(&mut s, &id("bolt"), "A").unwrap();
        assert_eq!(a.part.revision.len(), 32);
        assert_eq!(
            crate::rebuild::rebuild_part(&a.part)
                .output(&id("shank"))
                .unwrap()
                .hash(),
            old.solids[0].built.hash
        );
    }

    /// A connector on a face of a part placed at a release label follows
    /// a split the release made (design 447): the occurrence carries the
    /// label's own lineage, from the label's rebuild, not the working
    /// files', where the face is whole again.
    #[test]
    fn a_connector_follows_a_split_in_the_release_a_label_places() {
        use crate::git::tests::git;
        let (dir, mut s) = project();
        let r = dir.path();
        git(r, &["init", "-q", "-b", "main"]);
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "cylinder", "id": "bore", "operation": "cut",
                   "params": {"radius": 5, "height": 40},
                   "placement": {"origin": [20, 20, -10]}}),
        )
        .unwrap();
        let cylinder = |s: &mut Session, part: &str, feature: &str| -> Vec<String> {
            let v = call(s, "inspect", json!({"part": part, "feature": feature})).unwrap();
            let mut out: Vec<String> = v["bodies"][0]["faces"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["surface"]["type"] == "cylinder")
                .map(|f| f["name"].as_str().unwrap().to_owned())
                .collect();
            out.sort();
            out
        };
        let bore = cylinder(&mut s, "plate", "bore").remove(0);
        // The slot across the bore, in the release only.
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "box", "id": "slot", "operation": "cut",
                   "params": {"x": 4, "y": 24, "z": 40},
                   "placement": {"origin": [18, 10, -10]}}),
        )
        .unwrap();
        let pieces = cylinder(&mut s, "plate", "slot");
        assert_eq!(pieces.len(), 2);
        call(
            &mut s,
            "props.set",
            json!({"part": "plate", "properties": {"number": "200"}}),
        )
        .unwrap();
        call(&mut s, "release.propose", json!({"part": "plate"})).unwrap();
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "plate A"]);
        call(
            &mut s,
            "feature.delete",
            json!({"part": "plate", "id": "slot"}),
        )
        .unwrap();
        let side = cylinder(&mut s, "bolt", "shank").remove(0);
        for (i, of, rev, fixed) in [
            ("base", "plate", "A", true),
            ("pin", "bolt", "working", false),
        ] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": i, "of": of, "rev": rev,
                       "fixed": fixed}),
            )
            .unwrap();
        }
        let m = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "mate", "id": "j", "form": "revolute",
                   "a": format!("frame/base/slab/{bore}"),
                   "b": format!("frame/pin/shank/{side}")}),
        )
        .unwrap();
        let want: Vec<String> = pieces
            .iter()
            .map(|n| format!("frame/base/slab/{n}"))
            .collect();
        assert_eq!(m["warnings"][0]["code"], "reference_followed", "{m}");
        assert_eq!(m["warnings"][0]["pieces"], json!(want), "{m}");
        assert_eq!(m["warnings"][0]["by"], "slot", "{m}");
        let result = s.rebuilt(&id("frame")).unwrap().clone();
        assert!(result.output(&id("j")).is_some(), "{:?}", result.features);
        let frame = s.project().part(&id("frame")).unwrap();
        let w = crate::reference::followed(frame, &result);
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(w[0]["role"], "a");
    }

    /// A part reading a project parameter is released with its value: a
    /// change to it makes the release `modified`, and the label places
    /// the part as the project's parameters were at the release's commit.
    #[test]
    fn a_label_reads_the_project_parameters_as_they_were_released() {
        use crate::git::tests::git;
        let (dir, mut s) = project();
        let r = dir.path();
        let params = |r: &Path, radius: &str| {
            write_json(
                &crate::doc::project::project_parameters_path(r),
                &json!({"format": 1, "kind": "ryucad.parameters",
                        "parameters": {"radius": radius}}),
            )
            .unwrap();
        };
        params(r, "2 mm");
        s.refresh().unwrap();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "bolt", "id": "shank", "params": {"radius": "radius"}}),
        )
        .unwrap();
        git(r, &["init", "-q", "-b", "main"]);
        call(
            &mut s,
            "props.set",
            json!({"part": "bolt", "properties": {"number": "100"}}),
        )
        .unwrap();
        call(&mut s, "release.propose", json!({"part": "bolt"})).unwrap();
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "bolt A"]);
        let state = |s: &mut Session| {
            call(s, "props.get", json!({"part": "bolt"})).unwrap()["state"]["text"].clone()
        };
        assert_eq!(state(&mut s), "released A");
        let a = s
            .rebuilt(&id("bolt"))
            .unwrap()
            .output(&id("shank"))
            .unwrap()
            .hash()
            .to_owned();
        // Another value: the bolt is A modified, and A is still 2 mm.
        params(r, "3 mm");
        s.refresh().unwrap();
        assert_eq!(state(&mut s), "A modified");
        place_in(r, "frame", "old", "bolt", json!({"label": "A"}), [0.0; 3]);
        s.refresh().unwrap();
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        let old = m
            .occurrences
            .iter()
            .find(|o| o.path == [id("old")])
            .unwrap()
            .clone();
        assert_eq!(old.solids[0].built.hash, a);
        let now = s
            .rebuilt(&id("bolt"))
            .unwrap()
            .output(&id("shank"))
            .unwrap()
            .hash()
            .to_owned();
        assert_ne!(now, a);
        let pinned = crate::release::pinned(&mut s, &id("bolt"), "A").unwrap();
        assert_eq!(pinned.part.env.get("radius").unwrap().x, 0.002);
    }

    #[test]
    fn a_proposal_places_the_working_files_while_it_describes_them() {
        let (dir, mut s) = released();
        let r = dir.path();
        call(&mut s, "release.propose", json!({"part": "bolt"})).unwrap();
        place_in(r, "frame", "b", "bolt", json!({"label": "B"}), [0.0; 3]);
        s.refresh().unwrap();
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        let working = s
            .rebuilt(&id("bolt"))
            .unwrap()
            .output(&id("shank"))
            .unwrap()
            .hash()
            .to_owned();
        assert_eq!(m.occurrences[0].solids[0].built.hash, working);
        let placed = s
            .rebuilt(&id("frame"))
            .unwrap()
            .output(&id("b"))
            .unwrap()
            .instance()
            .unwrap()
            .clone();
        assert_eq!(placed.model.pin.as_ref().unwrap().commit, None);
        // Changed since: B no longer says what the bolt is.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "bolt", "id": "shank", "params": {"radius": 5}}),
        )
        .unwrap();
        let e = feature_error(&mut s, "frame", "b");
        assert_eq!(
            (e.code, e.details["label"].clone()),
            (Code::LabelNotOfficial, json!("B"))
        );
    }

    #[test]
    fn a_label_follows_the_release_branch_as_it_moves() {
        use crate::git::tests::git;
        let (dir, mut s) = released();
        let r = dir.path();
        // B proposed and placed, in one session, as a daemon keeps it.
        call(&mut s, "release.propose", json!({"part": "bolt"})).unwrap();
        place_in(r, "frame", "b", "bolt", json!({"label": "B"}), [0.0; 3]);
        s.refresh().unwrap();
        let pin = |s: &mut Session| -> (Option<Pin>, Vec<Value>) {
            let result = s.rebuilt(&id("frame")).unwrap().clone();
            let placed = result.output(&id("b")).unwrap().instance().unwrap();
            (placed.model.pin.clone(), result.warnings(&id("frame")))
        };
        assert_eq!(
            pin(&mut s).0,
            Some(Pin {
                commit: None,
                obsolete: false
            })
        );
        // Committed on the release branch: official from that commit,
        // though no file the session reads changed (issue #105).
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "bolt B"]);
        let commit = crate::git::repo(r).unwrap().locate("HEAD").unwrap().0;
        s.refresh().unwrap();
        assert_eq!(
            pin(&mut s).0,
            Some(Pin {
                commit: Some(commit.clone()),
                obsolete: false
            })
        );
        // Made obsolete and committed: the warning comes.
        call(
            &mut s,
            "release.obsolete",
            json!({"part": "bolt", "label": "B"}),
        )
        .unwrap();
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "B is obsolete"]);
        s.refresh().unwrap();
        let (p, w) = pin(&mut s);
        assert_eq!(
            p,
            Some(Pin {
                commit: Some(commit),
                obsolete: true
            })
        );
        assert_eq!(w[0]["code"], "instance_obsolete", "{w:?}");
    }

    #[test]
    fn a_label_without_a_record_fails_its_instance() {
        let (dir, mut s) = released();
        place_in(
            dir.path(),
            "frame",
            "z",
            "bolt",
            json!({"label": "Z"}),
            [0.0; 3],
        );
        s.refresh().unwrap();
        let e = feature_error(&mut s, "frame", "z");
        assert_eq!(
            (e.code, e.details["feature"].clone()),
            (Code::LabelNotFound, json!("z"))
        );
    }

    #[test]
    fn an_obsolete_label_still_places_with_a_warning() {
        use crate::git::tests::git;
        let (dir, mut s) = released();
        let r = dir.path();
        call(
            &mut s,
            "release.obsolete",
            json!({"part": "bolt", "label": "A"}),
        )
        .unwrap();
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "A is obsolete"]);
        place_in(r, "frame", "old", "bolt", json!({"label": "A"}), [0.0; 3]);
        s.refresh().unwrap();
        let result = s.rebuilt(&id("frame")).unwrap();
        assert_eq!(result.failed(), 0);
        let w = result.warnings(&id("frame"));
        assert_eq!(w.len(), 1);
        // check says so, as a warning: it still passes.
        let v = call(&mut s, "check", json!({"part": "frame"})).unwrap();
        let f: Vec<&Value> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "instance_obsolete")
            .collect();
        assert_eq!((f.len(), &f[0]["severity"]), (1, &json!("warning")));
        let result = s.rebuilt(&id("frame")).unwrap();
        let w = result.warnings(&id("frame"));
        assert_eq!(
            (&w[0]["code"], &w[0]["feature"]),
            (&json!("instance_obsolete"), &json!("old"))
        );
    }

    #[test]
    fn a_release_places_only_releases() {
        use crate::git::tests::git;
        let (dir, mut s) = released();
        let r = dir.path();
        // A pair that places the bolt as it is, released anyway.
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        place_in(r, "pair", "one", "bolt", json!("working"), [0.0; 3]);
        place_in(
            r,
            "pair",
            "two",
            "bolt",
            json!({"label": "A"}),
            [0.01, 0.0, 0.0],
        );
        s.refresh().unwrap();
        call(
            &mut s,
            "props.set",
            json!({"part": "pair", "properties": {"number": "200"}}),
        )
        .unwrap();
        // The release rule refuses it now; a record written anyway (an
        // older build, or by hand) still reads as releases are read.
        let e = call(&mut s, "release.propose", json!({"part": "pair"})).unwrap_err();
        assert_eq!(e.code, Code::ReleaseNotReady);
        let problems = e.details["problems"].as_array().unwrap();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(
            (&problems[0]["code"], &problems[0]["details"]["instance"]),
            (&json!("instance_not_released"), &json!("one"))
        );
        write_record(&mut s, "pair", "A");
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "pair A"]);
        place_in(r, "frame", "p", "pair", json!({"label": "A"}), [0.0; 3]);
        s.refresh().unwrap();
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        // Only the released bolt is placed; the working one fails in the
        // pair as released.
        assert_eq!(paths(&m), ["p/two bolt"]);
        let pinned = s
            .store()
            .pinned
            .get(&(id("pair"), Rev::Label("A".to_owned())))
            .unwrap()
            .1
            .clone();
        let e = pinned.features[0].1.clone().unwrap_err();
        assert_eq!(e.code, Code::InstanceNotReleased);
    }

    #[test]
    fn an_assembly_releases_only_with_its_item_numbers_whole() {
        let (dir, mut s) = released();
        let r = dir.path();
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        place_in(r, "pair", "one", "bolt", json!({"label": "A"}), [0.0; 3]);
        call(
            &mut s,
            "props.set",
            json!({"part": "pair", "properties": {"number": "200"}}),
        )
        .unwrap();
        let path = part_path(r, &id("pair"));
        let numbered = |items: Value| {
            let mut v: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            v["items"] = items;
            write_json(&path, &v).unwrap();
        };
        let problems = |s: &mut Session| -> Vec<Value> {
            s.refresh().unwrap();
            let v = call(
                s,
                "release.propose",
                json!({"part": "pair", "dry_run": true}),
            )
            .unwrap();
            v["problems"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["code"].clone())
                .collect()
        };
        // Its bolt has no number; then a number for a part it doesn't
        // place, which a release doesn't mind.
        numbered(json!({}));
        assert_eq!(problems(&mut s), [json!("bom_item_missing")]);
        numbered(json!({"bolt": 1, "nut": 1}));
        assert_eq!(problems(&mut s), [json!("bom_item_duplicate")]);
        numbered(json!({"bolt": 1, "nut": 2}));
        assert_eq!(problems(&mut s), Vec::<Value>::new());
    }

    #[test]
    fn a_rebuild_reports_an_assemblys_instances_and_occurrences() {
        let (dir, mut s) = released();
        let r = dir.path();
        place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
        place_in(
            r,
            "frame",
            "b1",
            "bolt",
            json!({"label": "A"}),
            [0.01, 0.02, 0.005],
        );
        s.refresh().unwrap();
        let v = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        let part = &v["parts"][0];
        assert_eq!(part["kind"], "assembly");
        assert_eq!(part["solids"], json!([]));
        let b1 = &part["features"][1];
        assert_eq!(
            (&b1["id"], &b1["type"], &b1["ok"]),
            (&json!("b1"), &json!("instance"), &json!(true))
        );
        assert_eq!(b1["instance"]["part"], "bolt");
        assert_eq!(b1["instance"]["rev"], json!({"label": "A"}));
        assert_eq!(b1["instance"]["pin"]["official"], true);
        assert_eq!(
            b1["instance"]["pose"]["origin_m"],
            json!([0.01, 0.02, 0.005])
        );
        assert_eq!(b1["instance"]["occurrences"], 1);
        let occ = part["occurrences"].as_array().unwrap();
        assert_eq!(occ.len(), 2);
        assert_eq!(
            (&occ[1]["path"], &occ[1]["part"]),
            (&json!("b1"), &json!("bolt"))
        );
        assert_eq!(occ[1]["solids"][0]["solid"], "shank");
        assert_eq!(
            occ[1]["pose"],
            json!({"origin_m": [0.01, 0.02, 0.005], "z": [0, 0, 1], "x": [1, 0, 0]})
        );
        // A part's report is as it was.
        let v = call(&mut s, "rebuild", json!({"part": "bolt"})).unwrap();
        assert!(v["parts"][0].get("kind").is_none());
        assert!(v["parts"][0].get("occurrences").is_none());
        // A failing instance fails the rebuild, with every status.
        place_in(r, "frame", "z", "bolt", json!({"label": "Z"}), [0.0; 3]);
        s.refresh().unwrap();
        let e = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap_err();
        assert_eq!(e.code, Code::RebuildFailed);
        assert_eq!(
            e.details["parts"][0]["features"][2]["error"]["code"],
            "label_not_found"
        );
    }

    #[test]
    fn subscribers_hear_an_assembly_change_with_its_parts() {
        use crate::live::Live;
        use crate::notify::Topic;
        use crate::testing::{call_live, drain};
        let (dir, s) = project();
        place_in(
            dir.path(),
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.0; 3],
        );
        let mut live = Live::new();
        let mut slot = Some(s);
        crate::server::settle(&mut slot, &mut live, dir.path());
        let sub = live.hub.subscribe("p-x", &[Topic::Model]);
        // As the daemon's subscribe does: what is news is measured from
        // here.
        crate::server::settle(&mut slot, &mut live, dir.path());
        let mut s = slot.take().unwrap();
        call_live(
            &mut s,
            &mut live,
            None,
            "feature.edit",
            json!({"part": "bolt", "id": "shank", "params": {"radius": 4}}),
        )
        .unwrap();
        crate::server::flush(&mut live, &mut s);
        live.hub.send(Topic::Model, "marker", &json!({}));
        let got = drain(&sub);
        assert_eq!(got.len(), 1);
        let parts: Vec<&Value> = got[0].1["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| &p["part"])
            .collect();
        assert_eq!(parts, [&json!("bolt"), &json!("frame")]);
    }

    #[test]
    fn a_subscription_starts_quiet_and_hears_assemblies_without_occurrences() {
        use crate::live::Live;
        use crate::notify::Topic;
        use crate::testing::{call_live, drain};
        let (dir, s) = project();
        place_in(
            dir.path(),
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.0; 3],
        );
        let mut live = Live::new();
        let mut slot = Some(s);
        crate::server::settle(&mut slot, &mut live, dir.path());
        let sub = live.hub.subscribe("p-x", &[Topic::Model]);
        // The subscription's own settling has nothing to tell: what
        // happened before it isn't news.
        crate::server::settle(&mut slot, &mut live, dir.path());
        live.hub.send(Topic::Model, "marker", &json!({}));
        assert!(drain(&sub).is_empty());
        let mut s = slot.take().unwrap();
        call_live(
            &mut s,
            &mut live,
            None,
            "feature.edit",
            json!({"part": "bolt", "id": "shank", "params": {"radius": 4}}),
        )
        .unwrap();
        crate::server::flush(&mut live, &mut s);
        live.hub.send(Topic::Model, "marker", &json!({}));
        let got = drain(&sub);
        let frame = got[0].1["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["part"] == "frame")
            .unwrap()
            .clone();
        // A window asks for the occurrences of what it shows.
        assert_eq!(frame["occurrence_count"], 1, "{frame}");
        assert!(frame.get("occurrences").is_none(), "{frame}");
        // A rebuild still gives them.
        let v = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        assert_eq!(v["parts"][0]["occurrences"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_budget_lets_parts_rebuilds_go_and_they_come_back_the_same() {
        let (dir, s) = project();
        place_in(
            dir.path(),
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.0; 3],
        );
        let at = [0.1, 0.0, 0.0];
        place_in(dir.path(), "frame", "p1", "plate", json!("working"), at);
        // Nothing fits in a byte.
        let mut s = s.with_budget(1);
        s.refresh().unwrap();
        let frame = id("frame");
        let hash = s.rebuilt(&frame).unwrap().hash.clone();
        let bolt = s.rebuilt(&id("bolt")).unwrap().hash.clone();
        s.trim();
        let st = s.budget_status();
        assert_eq!(st["parts_held"], 0, "{st}");
        assert!(st["evictions"].as_u64().unwrap() >= 2, "{st}");
        // What the frame shows is kept however small the budget, and said.
        assert_eq!(st["code"], "memory_budget_too_small", "{st}");
        assert!(st["held_bytes"].as_u64().unwrap() > 0, "{st}");
        // The frame answers from its parts' models: nothing comes back.
        assert_eq!(s.rebuilt(&frame).unwrap().hash, hash);
        assert_eq!(s.budget_status()["parts_held"], 0);
        assert_eq!(
            s.summary(&id("bolt")).map(|(h, f)| (h.to_owned(), f)),
            Some((bolt.clone(), 0))
        );
        // A part asked for comes back, the same bits, and stays until the
        // request answers.
        assert_eq!(s.rebuilt(&id("bolt")).unwrap().hash, bolt);
        assert_eq!(s.budget_status()["parts_held"], 1);
        s.trim();
        assert_eq!(s.budget_status()["parts_held"], 0);
        // A budget that fits it all lets nothing go.
        let mut s = Session::open(dir.path()).unwrap().with_budget(1 << 30);
        s.rebuilt(&frame).unwrap();
        s.trim();
        assert_eq!(s.budget_status()["parts_held"], 2);
        assert_eq!(s.budget_status()["evictions"], 0);
    }

    /// #2294: what an assembly's rebuild says of the parts it places comes
    /// from their models: a part whose rebuild the budget let go isn't
    /// built again for it.
    #[test]
    fn a_placed_parts_failures_are_said_without_building_it_again() {
        let (dir, mut s) = project();
        call(
            &mut s,
            "feature.add",
            json!({"part": "plate", "type": "box", "id": "c", "params": {"x": 5, "y": 5, "z": 9}}),
        )
        .unwrap();
        for (at, part) in [("b1", "bolt"), ("p1", "plate")] {
            place_in(dir.path(), "frame", at, part, json!("working"), [0.0; 3]);
        }
        std::fs::write(dir.path().join("parts/plate/features/c.json"), "{").unwrap();
        let mut s = Session::open(dir.path()).unwrap().with_budget(1);
        let first = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap_err();
        assert_eq!(first.details["placed"][0]["part"], "plate", "{first:?}");
        s.trim();
        assert_eq!(s.budget_status()["parts_held"], 0);
        let again = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap_err();
        assert_eq!(again.details["placed"], first.details["placed"]);
        assert_eq!(s.budget_status()["parts_held"], 0);
    }

    #[test]
    fn what_the_session_holds_besides_parts_rebuilds_is_counted_and_makes_room() {
        let (dir, _) = project();
        place_in(
            dir.path(),
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.0; 3],
        );
        let at = [0.1, 0.0, 0.0];
        place_in(dir.path(), "frame", "p1", "plate", json!("working"), at);
        let frame = id("frame");
        // Room for everything: both parts' rebuilds stay, and what the
        // session holds besides them (#236) is counted beside them.
        let mut s = Session::open(dir.path()).unwrap().with_budget(1 << 30);
        s.rebuilt(&frame).unwrap();
        // What drawing and interference read: the frame's model.
        s.model(&frame, &Rev::Working).unwrap();
        s.trim();
        let st = s.budget_status();
        assert_eq!(st["parts_held"], 2, "{st}");
        let fixed = &st["fixed"];
        assert!(fixed["file_bytes"].as_u64().unwrap() > 0, "{st}");
        assert!(fixed["names"].as_u64().unwrap() > 0, "{st}");
        // The frame's model places the bolt and the plate.
        assert_eq!(fixed["occurrences"], 2, "{st}");
        let f = crate::budget::Fixed {
            file_bytes: fixed["file_bytes"].as_u64().unwrap(),
            import_bytes: fixed["import_bytes"].as_u64().unwrap(),
            names: fixed["names"].as_u64().unwrap(),
            occurrences: 2,
            opened_bytes: fixed["opened_bytes"].as_u64().unwrap(),
            verdicts: fixed["verdicts"].as_u64().unwrap(),
            file_looks: fixed["file_looks"].as_u64().unwrap(),
        };
        assert_eq!(fixed["bytes"], f.bytes(), "{st}");
        let held = st["held_bytes"].as_u64().unwrap();
        let parts = held - f.bytes();
        assert!(parts > 0, "{st}");
        // A budget that holds the parts' rebuilds but not what the session
        // holds besides lets a part's rebuild go, where it let none go
        // before, and it comes back the same.
        let mut s = Session::open(dir.path())
            .unwrap()
            .with_budget(parts + f.bytes() / 2);
        let hash = s.rebuilt(&frame).unwrap().hash.clone();
        s.trim();
        let st = s.budget_status();
        assert!(st["parts_held"].as_u64().unwrap() < 2, "{st}");
        assert!(st["evictions"].as_u64().unwrap() >= 1, "{st}");
        assert_eq!(s.rebuilt(&frame).unwrap().hash, hash);
    }

    /// #2824: a session counts what it holds besides parts' rebuilds as it
    /// changes, and it is what one opened over the same files counts. (Debug
    /// builds count it all again each time, its names too.)
    #[test]
    fn what_the_session_holds_is_counted_as_parts_change_and_go() {
        let (dir, _) = project();
        for (at, part) in [("b1", "bolt"), ("p1", "plate")] {
            place_in(dir.path(), "frame", at, part, json!("working"), [0.0; 3]);
        }
        let open = || Session::open(dir.path()).unwrap().with_budget(1 << 30);
        let mut s = open();
        let frame = id("frame");
        let fixed = |s: &mut Session| {
            s.rebuilt(&frame).unwrap();
            s.model(&frame, &Rev::Working).unwrap();
            s.trim();
            let f = s.budget_status()["fixed"].clone();
            (f["occurrences"].clone(), f["file_bytes"].clone())
        };
        assert_eq!(fixed(&mut s).0, 2);
        for (method, params, placed) in [
            (
                "feature.edit",
                json!({"part": "bolt", "id": "shank", "params": {"radius": 4}}),
                2,
            ),
            (
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": "b2", "of": "bolt"}),
                3,
            ),
            // The slab, known already, is learnt again with more names.
            (
                "feature.add",
                json!({"part": "plate", "type": "box", "id": "slot", "operation": "cut",
                       "targets": ["slab"], "params": {"x": 10, "y": 10, "z": 5}}),
                3,
            ),
            ("feature.delete", json!({"part": "frame", "id": "b1"}), 2),
            ("feature.delete", json!({"part": "frame", "id": "p1"}), 1),
            ("part.delete", json!({"part": "plate"}), 1),
        ] {
            call(&mut s, method, params).unwrap();
            let now = fixed(&mut s);
            assert_eq!(now.0, placed, "after {method}");
            assert_eq!(now, fixed(&mut open()), "after {method}");
        }
    }

    #[test]
    fn instances_are_added_and_edited_through_the_protocol() {
        let (dir, mut s) = project();
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "b1", "of": "bolt",
                   "placement": {"origin": ["10 mm", "2 cm", 0], "z": [0, 0, 1]}}),
        )
        .unwrap();
        assert_eq!(v["feature"]["part"], "bolt");
        let text =
            std::fs::read_to_string(dir.path().join("parts/frame/features/b1.json")).unwrap();
        let file = crate::doc::canonical::parse(&text).unwrap();
        assert_eq!(file["rev"], "working");
        assert_eq!(file["pose"]["origin_m"], json!([0.01, 0.02, 0]));
        assert_eq!(file["format"], 4);
        // An ID is generated from the type.
        let v = call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "of": "plate", "fixed": true}),
        )
        .unwrap();
        let generated = v["feature"].clone();
        assert_eq!(generated["fixed"], true);
        let list = call(&mut s, "feature.list", json!({"part": "frame"})).unwrap();
        assert_eq!(list["features"][1]["id"], "instance-1");
        // An edit lays what is given over what is there.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "b1", "placement": {"origin": [0, 0, "5 mm"]},
                   "fixed": true}),
        )
        .unwrap();
        let shown = call(&mut s, "feature.show", json!({"part": "frame", "id": "b1"})).unwrap();
        assert_eq!(shown["pose"]["origin_m"], json!([0, 0, 0.005]));
        assert_eq!(shown["fixed"], true);
        assert_eq!(shown["part"], "bolt");
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        assert_eq!(origin(&m.occurrences[0]), [0.0, 0.0, 0.005]);
    }

    #[test]
    fn instance_writes_refuse_what_cant_build() {
        let (_dir, mut s) = project();
        let add = |s: &mut Session, part: &str, fields: Value| {
            let mut v = json!({"part": part, "type": "instance"});
            for (k, x) in fields.as_object().unwrap() {
                v[k] = x.clone();
            }
            call(s, "feature.add", v)
        };
        let code = |r: Result<Value>| r.unwrap_err().code;
        assert_eq!(
            code(add(&mut s, "bolt", json!({"of": "plate"}))),
            Code::WrongPartKind
        );
        assert_eq!(
            code(call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "box", "params": {"x": 1, "y": 1, "z": 1}}),
            )),
            Code::WrongPartKind
        );
        // The part's kind is judged before the feature's own fields (#94).
        for (part, ty) in [("frame", "box"), ("frame", "sketch"), ("bolt", "mate")] {
            let e = call(&mut s, "feature.add", json!({"part": part, "type": ty})).unwrap_err();
            assert_eq!(e.code, Code::WrongPartKind, "{ty} in {part}: {e:?}");
        }
        assert_eq!(code(add(&mut s, "frame", json!({}))), Code::InvalidParam);
        assert_eq!(
            code(add(&mut s, "frame", json!({"of": "nothing"}))),
            Code::NotFound
        );
        assert_eq!(
            code(add(&mut s, "frame", json!({"of": "frame"}))),
            Code::AssemblyCycle
        );
        assert_eq!(
            code(add(&mut s, "frame", json!({"of": "bolt", "rev": "Z"}))),
            Code::LabelNotFound
        );
        assert_eq!(
            code(add(&mut s, "frame", json!({"of": "bolt", "rev": "b"}))),
            Code::InvalidDocument
        );
        assert_eq!(
            code(add(
                &mut s,
                "frame",
                json!({"of": "bolt", "placement": {"z": [0, 0, 0]}})
            )),
            Code::InvalidPlacement
        );
        assert_eq!(
            code(add(
                &mut s,
                "frame",
                json!({"of": "bolt", "placement": {"origin": ["1 deg", 0, 0]}})
            )),
            Code::UnitMismatch
        );
        assert_eq!(
            code(add(&mut s, "frame", json!({"of": "bolt", "radius": 2}))),
            Code::InvalidParam
        );
        // A pair placed in the frame can't place the frame.
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        add(&mut s, "frame", json!({"of": "pair", "id": "p1"})).unwrap();
        let e = add(&mut s, "pair", json!({"of": "frame"})).unwrap_err();
        assert_eq!(e.code, Code::AssemblyCycle);
        assert_eq!(e.details["path"], json!(["pair", "frame", "pair"]));
        // Nothing was written by the refusals.
        let list = call(&mut s, "feature.list", json!({"part": "frame"})).unwrap();
        assert_eq!(list["features"].as_array().unwrap().len(), 1);
        // A placed part can't be deleted; an unplaced one can.
        let e = call(&mut s, "part.delete", json!({"part": "pair"})).unwrap_err();
        assert_eq!(
            (e.code, e.details["instances"].clone()),
            (Code::HasDependents, json!(["frame/p1"]))
        );
        call(&mut s, "part.delete", json!({"part": "plate"})).unwrap();
    }

    #[test]
    fn writes_give_and_take_item_numbers() {
        use crate::live::Live;
        use crate::testing::call_live;
        let (_dir, mut s) = project();
        call(&mut s, "part.create", json!({"part": "nut"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "nut", "type": "box", "id": "b",
                   "params": {"x": 5, "y": 5, "z": 3}}),
        )
        .unwrap();
        let mut live = Live::new();
        let items = |s: &Session| {
            let f = s
                .project()
                .part(&id("frame"))
                .unwrap()
                .file
                .clone()
                .unwrap();
            json!(f.items)
        };
        let mut w = |s: &mut Session, method: &str, params: Value| {
            call_live(s, &mut live, None, method, params).unwrap();
        };
        let add = |of: &str, inst: &str| json!({"part": "frame", "type": "instance", "id": inst, "of": of});
        w(&mut s, "feature.add", add("plate", "base"));
        w(&mut s, "feature.add", add("bolt", "b1"));
        w(&mut s, "feature.add", add("bolt", "b2"));
        assert_eq!(items(&s), json!({"plate": 1, "bolt": 2}));
        // A pattern of bolts places bolts already numbered.
        w(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance_pattern", "id": "row",
                   "instances": ["b1"], "direction": "x", "spacing": "10 mm", "count": 3}),
        );
        w(
            &mut s,
            "feature.move",
            json!({"part": "frame", "id": "base", "after": "b2"}),
        );
        assert_eq!(items(&s), json!({"plate": 1, "bolt": 2}));
        // The bolt keeps its number while any instance places it.
        w(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "row"}),
        );
        w(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "b1"}),
        );
        assert_eq!(items(&s), json!({"plate": 1, "bolt": 2}));
        // An instance turned into a nut: the nut takes 3, never the bolt's 2.
        w(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "b2", "of": "nut"}),
        );
        assert_eq!(items(&s), json!({"plate": 1, "nut": 3}));
        // Each write's numbers are undone with it.
        w(&mut s, "undo", json!({}));
        assert_eq!(items(&s), json!({"plate": 1, "bolt": 2}));
        let text = std::fs::read_to_string(part_path(s.root(), &id("frame"))).unwrap();
        assert!(text.contains("\"format\": 3"), "{text}");
    }

    #[test]
    fn a_write_keeps_numbers_an_unreadable_instance_may_use() {
        let (_dir, mut s) = project();
        for (of, inst) in [("plate", "base"), ("bolt", "b1"), ("bolt", "b2")] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": inst, "of": of}),
            )
            .unwrap();
        }
        let items = |s: &Session| {
            json!(
                s.project()
                    .part(&id("frame"))
                    .unwrap()
                    .file
                    .clone()
                    .unwrap()
                    .items
            )
        };
        assert_eq!(items(&s), json!({"plate": 1, "bolt": 2}));
        // b2 no longer reads, so it may still place the bolt: deleting b1
        // leaves the bolt its number.
        std::fs::write(feature_path(s.root(), &id("frame"), &id("b2")), "{").unwrap();
        s.reload().unwrap();
        call(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "b1"}),
        )
        .unwrap();
        assert_eq!(items(&s), json!({"plate": 1, "bolt": 2}));
    }

    #[test]
    fn a_turn_about_a_point_swings_the_origin_round_it() {
        let (_dir, mut s) = project();
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "b1", "of": "bolt"}),
        )
        .unwrap();
        // A quarter turn about z through (10 mm, 0, 0): the origin at 0 goes
        // to (10 mm, -10 mm, 0), its x axis to y.
        let v = call(
            &mut s,
            "assembly.move",
            json!({"part": "frame", "instance": "b1", "axis": [0, 0, 1], "angle": "90 deg",
                   "about": ["10 mm", 0, 0]}),
        )
        .unwrap();
        let o = &v["pose"]["origin_m"];
        assert!((o[0].as_f64().unwrap() - 0.01).abs() < 1e-12, "{o}");
        assert!((o[1].as_f64().unwrap() + 0.01).abs() < 1e-12, "{o}");
        assert_eq!(v["pose"]["x"], json!([0, 1, 0]));
        // About with nothing to turn is refused, naming it.
        let e = call(
            &mut s,
            "assembly.move",
            json!({"part": "frame", "instance": "b1", "about": [0, 0, 0]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["param"], "about");
    }

    #[test]
    fn instances_move_and_moves_undo() {
        use crate::live::Live;
        use crate::testing::call_live;
        let (_dir, mut s) = project();
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "b1", "of": "bolt"}),
        )
        .unwrap();
        let mut live = Live::new();
        let v = call_live(
            &mut s,
            &mut live,
            None,
            "assembly.move",
            json!({"part": "frame", "instance": "b1", "placement": {"origin": ["10 mm", 0, 0]},
                   "translate": [0, "5 mm", 0]}),
        )
        .unwrap();
        assert_eq!(v["pose"]["origin_m"], json!([0.01, 0.005, 0]));
        // A turn about its own origin, in the assembly's frame.
        let v = call_live(
            &mut s,
            &mut live,
            None,
            "assembly.move",
            json!({"part": "frame", "instance": "b1", "axis": [0, 0, 1], "angle": "90 deg"}),
        )
        .unwrap();
        assert_eq!(v["pose"]["origin_m"], json!([0.01, 0.005, 0]));
        // Exactly, not 6.1e-17 off (issue #108).
        assert_eq!(v["pose"]["x"], json!([0, 1, 0]));
        let shown = call(&mut s, "feature.show", json!({"part": "frame", "id": "b1"})).unwrap();
        assert_eq!(shown["pose"]["x"], json!([0, 1, 0]));
        let m = s.model(&id("frame"), &Rev::Working).unwrap();
        assert_eq!(origin(&m.occurrences[0]), [0.01, 0.005, 0.0]);
        // Undone, it is back where the translation left it.
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        let shown = call(&mut s, "feature.show", json!({"part": "frame", "id": "b1"})).unwrap();
        assert_eq!(shown["pose"]["x"], json!([1, 0, 0]));
        // Refusals.
        let mv = |s: &mut Session, v: Value| call(s, "assembly.move", v).unwrap_err().code;
        assert_eq!(
            mv(
                &mut s,
                json!({"part": "frame", "instance": "b1", "axis": [0, 0, 1]})
            ),
            Code::InvalidParam
        );
        assert_eq!(
            mv(
                &mut s,
                json!({"part": "frame", "instance": "b1", "expected_revision": "x"})
            ),
            Code::Conflict
        );
        assert_eq!(
            mv(&mut s, json!({"part": "bolt", "instance": "shank"})),
            Code::WrongPartKind
        );
        assert_eq!(
            mv(&mut s, json!({"part": "frame", "instance": "nope"})),
            Code::NotFound
        );
        call(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "b1", "fixed": true}),
        )
        .unwrap();
        assert_eq!(
            mv(
                &mut s,
                json!({"part": "frame", "instance": "b1", "translate": [1, 0, 0]})
            ),
            Code::InstanceFixed
        );
    }

    #[test]
    fn the_tree_nests_subassemblies_and_says_what_failed() {
        let (dir, mut s) = released();
        let r = dir.path();
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        place_in(
            r,
            "pair",
            "left",
            "bolt",
            json!({"label": "A"}),
            [-0.01, 0.0, 0.0],
        );
        place_in(
            r,
            "pair",
            "right",
            "bolt",
            json!("working"),
            [0.01, 0.0, 0.0],
        );
        place_in(r, "frame", "p1", "pair", json!("working"), [0.05, 0.0, 0.0]);
        place_in(r, "frame", "z", "bolt", json!({"label": "Z"}), [0.0; 3]);
        s.refresh().unwrap();
        let t = call(&mut s, "assembly.tree", json!({"part": "frame"})).unwrap();
        let p1 = &t["instances"][0];
        assert_eq!(
            (&p1["kind"], &p1["path"]),
            (&json!("assembly"), &json!("p1"))
        );
        let left = &p1["instances"][0];
        assert_eq!(left["path"], "p1/left");
        assert_eq!(left["pin"]["official"], true);
        assert_eq!(left["pose"]["origin_m"], json!([0.04, 0, 0]));
        assert!(left.get("instances").is_none());
        let z = &t["instances"][1];
        assert_eq!(
            (&z["ok"], &z["error"]["code"]),
            (&json!(false), &json!("label_not_found"))
        );
        let e = call(&mut s, "assembly.tree", json!({"part": "bolt"})).unwrap_err();
        assert_eq!(e.code, Code::WrongPartKind);
        // Paged: one level, then the subassembly by its path.
        let t = call(
            &mut s,
            "assembly.tree",
            json!({"part": "frame", "depth": 1}),
        )
        .unwrap();
        let p1 = &t["instances"][0];
        assert_eq!((&p1["more"], p1.get("instances")), (&json!(true), None));
        let t = call(
            &mut s,
            "assembly.tree",
            json!({"part": "frame", "path": "p1"}),
        )
        .unwrap();
        assert_eq!((&t["path"], &t["of"]), (&json!("p1"), &json!("pair")));
        let right = &t["instances"][1];
        assert_eq!(right["path"], "p1/right");
        assert_eq!(
            right["pose"]["origin_m"],
            json!([0.060000000000000005, 0, 0])
        );
        for bad in ["z", "p1/left", "nope"] {
            let e = call(
                &mut s,
                "assembly.tree",
                json!({"part": "frame", "path": bad}),
            );
            assert_eq!(e.unwrap_err().code, Code::NotFound, "{bad}");
        }
    }

    #[test]
    fn meshes_renders_and_inspect_show_occurrences() {
        let (dir, mut s) = project();
        let r = dir.path();
        place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
        place_in(
            r,
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.01, 0.02, 0.005],
        );
        place_in(
            r,
            "frame",
            "b2",
            "bolt",
            json!("working"),
            [0.09, 0.02, 0.005],
        );
        s.refresh().unwrap();
        // Each body once, and where each occurrence puts it.
        let m = call(
            &mut s,
            "mesh.get",
            json!({"part": "frame", "quality": "coarse"}),
        )
        .unwrap();
        let labels: Vec<&Value> = m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| &b["feature"])
            .collect();
        assert_eq!(labels, [&json!("base/slab"), &json!("b1/shank")]);
        assert_eq!(m["occurrences"].as_array().unwrap().len(), 3);
        assert_eq!(
            m["occurrences"][2]["pose"]["origin_m"],
            json!([0.09, 0.02, 0.005])
        );
        let one = call(
            &mut s,
            "mesh.get",
            json!({"part": "frame", "feature": "b2"}),
        )
        .unwrap();
        assert_eq!(one["bodies"][0]["feature"], "b2/shank");
        assert_eq!(one["occurrences"].as_array().unwrap().len(), 1);
        let e = call(
            &mut s,
            "mesh.get",
            json!({"part": "frame", "feature": "b9"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        // Several at once: each body once, every occurrence asked for.
        let some = json!({"part": "frame", "features": ["b2", "base"]});
        let some = call(&mut s, "mesh.get", some).unwrap();
        let labels: Vec<&Value> = some["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| &b["feature"])
            .collect();
        assert_eq!(labels, [&json!("base/slab"), &json!("b2/shank")]);
        assert_eq!(some["occurrences"].as_array().unwrap().len(), 2);
        let bad = json!({"part": "frame", "features": ["b2", "b9"]});
        let e = call(&mut s, "mesh.get", bad).unwrap_err();
        assert_eq!(
            (e.code, &e.details["occurrence"]),
            (Code::NotFound, &json!("b9"))
        );
        // A part's several solids are taken too (#801); a name that isn't
        // one is refused as with `feature`.
        let bad = json!({"part": "bolt", "features": ["shank", "x"]});
        let e = call(&mut s, "mesh.get", bad).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        // The same as bytes.
        let req = crate::proto::Request::from_rpc(
            "mesh.get",
            Some(json!({"part": "frame", "transfer": "binary", "quality": "coarse"})),
        )
        .unwrap();
        let a = crate::server::handle_safely(&mut Some(s), None, None, r, req).unwrap();
        let wire = crate::mesh::decode(&a.binary.unwrap()).unwrap();
        assert_eq!(wire.len(), 2);
        assert_eq!(wire[1].feature, "b1/shank");
        assert_eq!(a.result["occurrences"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn an_assembly_renders_and_is_the_model_when_it_is_the_one_root() {
        use crate::testing::render_pixels;
        let (dir, s) = project();
        let r = dir.path();
        place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
        place_in(
            r,
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.05, 0.025, 0.005],
        );
        drop(s);
        let open = || Session::open(r).unwrap();
        let s = open();
        assert_eq!(shown_parts(s.project()), [id("frame")]);
        let small = json!({"width": 64, "height": 48});
        let mut asked = small.clone();
        asked["part"] = json!("frame");
        let frame = render_pixels(r, s, asked);
        let model = render_pixels(r, open(), small.clone());
        assert_eq!(frame, model);
        let mut plate = small;
        plate["part"] = json!("plate");
        assert_ne!(frame, render_pixels(r, open(), plate));
        // Framing the whole model frames the assembly.
        let mut s = open();
        let pts = crate::scene::model_points(&mut s, &[]).unwrap();
        assert!(
            pts.iter().any(|p| p[2] > 0.02),
            "the bolt stands on the plate"
        );
        // With two roots, the model is every part, as before assemblies.
        call(
            &mut s,
            "part.create",
            json!({"part": "other", "kind": "assembly"}),
        )
        .unwrap();
        assert_eq!(shown_parts(s.project()), [id("bolt"), id("plate")]);
        assert_eq!(top_assemblies(s.project()), [id("frame"), id("other")]);
        // With none, too, and nothing is a top.
        for a in ["frame", "other"] {
            call(&mut s, "part.delete", json!({"part": a})).unwrap();
        }
        assert_eq!(shown_parts(s.project()), [id("bolt"), id("plate")]);
        assert!(top_assemblies(s.project()).is_empty());
    }

    #[test]
    fn an_occurrences_sheet_says_so_and_its_solids_dont() {
        let (dir, mut s) = project();
        call(&mut s, "part.create", json!({"part": "skin"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "skin", "type": "sketch", "id": "s", "plane": "xy"}),
        )
        .unwrap();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "skin", "sketch": "s", "ops": [
                {"op": "add", "id": "a", "type": "point", "at": [0, 0]},
                {"op": "add", "id": "b", "type": "point", "at": [10, 0]},
                {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}]}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "skin", "type": "extrude", "id": "w", "sketch": "s",
                   "surface": true, "extent": {"type": "blind", "length": "20 mm"}}),
        )
        .unwrap();
        let r = dir.path();
        place_in(r, "frame", "w1", "skin", json!("working"), [0.0; 3]);
        place_in(r, "frame", "b1", "bolt", json!("working"), [0.05, 0.0, 0.0]);
        s.refresh().unwrap();
        let v = call(&mut s, "rebuild", json!({"part": "frame"})).unwrap();
        let occ = v["parts"][0]["occurrences"].as_array().unwrap();
        let of = |path: &str| &occ.iter().find(|o| o["path"] == path).unwrap()["solids"][0];
        assert_eq!(of("w1")["kind"], "sheet", "{v}");
        assert!(of("b1").get("kind").is_none(), "{v}");
    }

    #[test]
    fn inspect_lists_occurrences_and_finds_their_entities() {
        let (dir, mut s) = project();
        let r = dir.path();
        place_in(r, "frame", "b1", "bolt", json!("working"), [0.01, 0.0, 0.0]);
        s.refresh().unwrap();
        let v = call(&mut s, "inspect", json!({"part": "frame"})).unwrap();
        let occ = &v["occurrences"][0];
        assert_eq!((&occ["path"], &occ["part"]), (&json!("b1"), &json!("bolt")));
        assert_eq!(v["parts"][0]["bodies"][0]["solid"], "shank");
        let one = call(&mut s, "inspect", json!({"part": "frame", "feature": "b1"})).unwrap();
        let face = one["occurrences"][0]["bodies"][0]["faces"][0]["name"]
            .as_str()
            .unwrap()
            .to_owned();
        let v = call(
            &mut s,
            "inspect",
            json!({"part": "frame", "entity": format!("frame/b1/shank/{face}")}),
        )
        .unwrap();
        assert_eq!(
            (&v["kind"], &v["occurrence"]),
            (&json!("face"), &json!("b1"))
        );
        // In an assembly an entity is always named in full.
        let e = call(&mut s, "inspect", json!({"part": "frame", "entity": face})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    /// #2420: an assembly's `inspect` sums up each place's bodies and says
    /// how to ask for the rest; one part's place has it, as the part's own
    /// `inspect` does, and a subassembly's lists the places under it.
    #[test]
    fn inspect_of_an_assembly_sums_up_and_one_place_is_whole() {
        let (dir, mut s) = project();
        let r = dir.path();
        call(
            &mut s,
            "part.create",
            json!({"part": "top", "kind": "assembly"}),
        )
        .unwrap();
        place_in(r, "frame", "b1", "bolt", json!("working"), [0.01, 0.0, 0.0]);
        place_in(r, "frame", "b2", "bolt", json!("working"), [0.02, 0.0, 0.0]);
        place_in(r, "top", "f", "frame", json!("working"), [0.0; 3]);
        // A name another's begins with isn't above it.
        place_in(r, "top", "f2", "bolt", json!("working"), [0.0; 3]);
        s.refresh().unwrap();
        let mut ask = |p: Value| call(&mut s, "inspect", p);
        let paths = |v: &Value| -> Vec<String> {
            let o = v["occurrences"].as_array().unwrap();
            o.iter()
                .map(|o| o["path"].as_str().unwrap().to_owned())
                .collect()
        };
        let mut own = ask(json!({"part": "bolt"})).unwrap()["bodies"][0].clone();
        // An occurrence's body is named by its solid alone.
        own.as_object_mut().unwrap().remove("feature");
        assert!(own["faces"].as_array().is_some_and(|f| !f.is_empty()));
        let all = ask(json!({"part": "top"})).unwrap();
        assert_eq!(paths(&all), ["f/b1", "f/b2", "f2"]);
        let under = ask(json!({"part": "top", "feature": "f"})).unwrap();
        assert_eq!(paths(&under), ["f/b1", "f/b2"]);
        for (v, places) in [(&all, 3), (&under, 2)] {
            // The bolt's body once, however many places it has.
            let parts = v["parts"].as_array().unwrap();
            assert_eq!(parts.len(), 1, "{v}");
            assert_eq!(
                (&parts[0]["part"], &parts[0]["rev"], &parts[0]["places"]),
                (&json!("bolt"), &json!("working"), &json!(places))
            );
            let b = &parts[0]["bodies"][0];
            for k in ["hash", "counts", "kind", "bounds", "solid"] {
                assert_eq!(b[k], own[k], "{k}: {b}");
                assert!(!b[k].is_null(), "{k}: {b}");
            }
            for k in ["faces", "edges", "vertices", "inserted"] {
                assert!(b.get(k).is_none(), "{k}: {b}");
            }
            for o in v["occurrences"].as_array().unwrap() {
                let keys: Vec<&String> = o.as_object().unwrap().keys().collect();
                assert_eq!(keys, ["part", "path", "pose", "rev"], "{o}");
            }
            let detail = v["detail"].as_str().unwrap();
            assert!(detail.contains("`ryucad inspect top f/b1`"), "{detail}");
            assert!(detail.contains("`ryucad inspect bolt`"), "{detail}");
        }
        for path in ["f/b2", "f2"] {
            let one = ask(json!({"part": "top", "feature": path})).unwrap();
            assert_eq!(paths(&one), [path]);
            assert_eq!(one["occurrences"][0]["bodies"], json!([own]));
            assert!(one.get("detail").is_none(), "{one}");
        }
        let e = ask(json!({"part": "top", "feature": "f/b"})).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        // Asked of a revision, the commands it names look there too.
        use crate::git::tests::git;
        git(r, &["init", "-q", "-b", "main"]);
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "one"]);
        let old = ask(json!({"part": "top", "rev": "HEAD"})).unwrap();
        assert_eq!(old["parts"], all["parts"]);
        let detail = old["detail"].as_str().unwrap();
        assert!(detail.contains("add `--rev HEAD`"), "{detail}");
    }

    #[test]
    fn a_focus_says_what_a_window_shows() {
        use crate::live::{Kind, Live};
        use crate::testing::call_live;
        let (dir, mut s) = project();
        place_in(
            dir.path(),
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.0; 3],
        );
        s.refresh().unwrap();
        let mut live = Live::new();
        let focus =
            |s: &mut Session, live: &mut Live, v: Value| call_live(s, live, None, "view.focus", v);
        // Nobody focused: the project's model, its one root.
        let v = focus(&mut s, &mut live, json!({})).unwrap();
        assert_eq!(
            (&v["focus"], &v["shows"]),
            (&Value::Null, &json!(["frame"]))
        );
        // An agent shows the human a part.
        let human = live.hello(Kind::Human, Some("ann"), None).unwrap();
        let v = focus(&mut s, &mut live, json!({"part": "bolt"})).unwrap();
        assert_eq!(
            (&v["participant"], &v["focus"]),
            (&json!(human), &json!("bolt"))
        );
        assert_eq!(live.get(&human).unwrap().to_json()["focus"], "bolt");
        // Who opened it is the one who changed it: the agent, who has said
        // no hello here, then the window itself, and not an agent opening
        // what is open already.
        assert_eq!(v["top"], false);
        assert_eq!(v["tops"], json!(["frame"]));
        let by = |live: &Live| live.get(&human).unwrap().to_json()["focus_by"].clone();
        assert_eq!(by(&live), Value::Null);
        let agent = live.hello(Kind::Agent, Some("bot"), None).unwrap();
        let mut ask = |live: &mut Live, me: &str, v: Value| {
            call_live(&mut s, live, Some(me), "view.focus", v).unwrap()
        };
        let v = ask(&mut live, &agent, json!({"part": "frame"}));
        assert_eq!(
            (&v["participant"], &v["top"]),
            (&json!(human), &json!(true))
        );
        assert_eq!(by(&live), json!(agent));
        ask(&mut live, &human, json!({"part": "bolt"}));
        assert_eq!(by(&live), json!(human));
        ask(&mut live, &agent, json!({"part": "bolt"}));
        ask(&mut live, &agent, json!({}));
        assert_eq!(by(&live), json!(human), "it was open already");
        let v = focus(&mut s, &mut live, json!({"project": true})).unwrap();
        assert_eq!(v["focus"], Value::Null);
        assert_eq!((&v["top"], &v["tops"]), (&json!(true), &json!(["frame"])));
        let code = |r: Result<Value>| r.unwrap_err().code;
        assert_eq!(
            code(focus(&mut s, &mut live, json!({"part": "nothing"}))),
            Code::NotFound
        );
        assert_eq!(
            code(focus(
                &mut s,
                &mut live,
                json!({"part": "bolt", "project": true})
            )),
            Code::Usage
        );
        assert_eq!(
            code(call(&mut s, "view.focus", json!({}))),
            Code::NoLiveSession
        );
    }

    #[test]
    fn an_instance_reads_as_text_with_its_pose_last() {
        let v = json!({"format": 4, "kind": "ryucad.feature", "type": "instance", "part": "bolt",
                       "rev": {"label": "B"}, "fixed": true,
                       "pose": {"origin_m": [0.01, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
        let text = crate::diff::textconv(crate::doc::canonical::to_string(&v).as_bytes());
        assert_eq!(
            String::from_utf8(text).unwrap(),
            "ryucad.feature instance (format 4)\n\
             fixed = true\n\
             part = bolt\n\
             rev = label B\n\
             \n\
             pose.origin_m = [0.01, 0, 0]\n\
             pose.x = [1, 0, 0]\n\
             pose.z = [0, 0, 1]\n"
        );
    }

    #[test]
    fn a_diff_summarises_poses_and_says_what_occurrences_did() {
        use crate::git::tests::git;
        let (dir, mut s) = project();
        let r = dir.path();
        git(r, &["init", "-q", "-b", "main"]);
        place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
        place_in(r, "frame", "b1", "bolt", json!("working"), [0.01, 0.0, 0.0]);
        place_in(r, "frame", "b2", "bolt", json!("working"), [0.02, 0.0, 0.0]);
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "frame"]);
        s.refresh().unwrap();
        call(
            &mut s,
            "assembly.move",
            json!({"part": "frame", "instance": "b1", "translate": ["1 mm", 0, 0]}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.delete",
            json!({"part": "frame", "id": "b2"}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.edit",
            json!({"part": "plate", "id": "slab", "params": {"z": 6}}),
        )
        .unwrap();
        let v = call(&mut s, "diff", json!({"part": "frame"})).unwrap();
        let b1 = &v["parts"]["frame"]["features"]["b1"];
        assert_eq!(
            (&b1["status"], &b1["pose"], &b1["changes"]),
            (&json!("changed"), &json!("changed"), &json!([]))
        );
        let v = call(&mut s, "diff", json!({"part": "frame", "positions": true})).unwrap();
        let pose = &v["parts"]["frame"]["features"]["b1"]["pose"];
        assert_eq!(pose[0]["field"], "origin_m");
        assert_eq!(pose[0]["to"], json!([0.011, 0, 0]));
        let v = call(&mut s, "diff", json!({"model": true})).unwrap();
        let occ = &v["parts"]["frame"]["occurrences"];
        let lists = |k: &str| occ[k].clone();
        assert_eq!(
            [
                lists("added"),
                lists("removed"),
                lists("moved"),
                lists("changed")
            ],
            [json!([]), json!(["b2"]), json!(["b1"]), json!(["base"])]
        );
        // Each with its sides, as a compare paints and ghosts them.
        assert_eq!(occ["sides"]["b2"]["to"], Value::Null);
        assert_eq!(occ["sides"]["b2"]["from"]["part"], "bolt");
        assert_eq!(
            occ["sides"]["b1"]["to"]["pose"]["origin_m"],
            json!([0.011, 0, 0])
        );
        assert_ne!(
            occ["sides"]["base"]["from"]["solids"][0]["hash"],
            occ["sides"]["base"]["to"]["solids"][0]["hash"]
        );
        // The plate thicker: its top moved, its sides grew.
        let body = &occ["bodies"]["base/slab"];
        assert!(
            !body["faces"]["changed"].as_array().unwrap().is_empty(),
            "{body}"
        );
        assert_eq!(occ["bodies"].as_object().unwrap().len(), 1);
        // A part has no occurrences to report.
        assert!(v["parts"]["plate"].get("occurrences").is_none());
    }

    #[test]
    fn a_compare_render_paints_and_ghosts_an_assemblys_occurrences() {
        use crate::git::tests::git;
        use crate::testing::render_pixels;
        let (dir, mut s) = project();
        let r = dir.path();
        git(r, &["init", "-q", "-b", "main"]);
        place_in(r, "frame", "base", "plate", json!("working"), [0.0; 3]);
        place_in(r, "frame", "b1", "bolt", json!("working"), [0.01, 0.0, 0.0]);
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "frame"]);
        s.refresh().unwrap();
        let small = json!({"part": "frame", "width": 96, "height": 72});
        let mut compared = small.clone();
        compared["compare"] = json!("HEAD");
        let open = || Session::open(r).unwrap();
        // Nothing changed: a compare draws what a plain render does.
        assert_eq!(
            render_pixels(r, open(), compared.clone()),
            render_pixels(r, open(), small.clone())
        );
        // #135: a placed part's body changed, so its occurrence is painted.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "plate", "id": "slab", "params": {"z": 6}}),
        )
        .unwrap();
        drop(s);
        assert_ne!(
            render_pixels(r, open(), compared.clone()),
            render_pixels(r, open(), small.clone())
        );
        // Only moved: its ghost is drawn where it was.
        git(r, &["commit", "-qam", "thicker"]);
        let mut s = open();
        call(
            &mut s,
            "assembly.move",
            json!({"part": "frame", "instance": "b1", "translate": ["5 mm", 0, 0]}),
        )
        .unwrap();
        drop(s);
        assert_ne!(
            render_pixels(r, open(), compared),
            render_pixels(r, open(), small)
        );
    }

    #[test]
    fn an_assembly_releases_when_every_instance_is_an_official_release() {
        use crate::git::tests::git;
        let (dir, mut s) = released();
        let r = dir.path();
        call(
            &mut s,
            "props.set",
            json!({"part": "frame", "properties": {"number": "300"}}),
        )
        .unwrap();
        let problems = |s: &mut Session| -> Vec<Value> {
            let v = call(
                s,
                "release.propose",
                json!({"part": "frame", "dry_run": true}),
            )
            .unwrap();
            v["problems"].as_array().unwrap().clone()
        };
        place_in(r, "frame", "b1", "bolt", json!({"label": "A"}), [0.0; 3]);
        s.refresh().unwrap();
        assert_eq!(problems(&mut s), Vec::<Value>::new());
        // A proposal of the bolt's next revision isn't official yet.
        call(&mut s, "release.propose", json!({"part": "bolt"})).unwrap();
        place_in(
            r,
            "frame",
            "b2",
            "bolt",
            json!({"label": "B"}),
            [0.02, 0.0, 0.0],
        );
        s.refresh().unwrap();
        let p = problems(&mut s);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0]["details"]["instance"], "b2");
        assert!(p[0]["message"].as_str().unwrap().contains("isn't official"));
        // Committed, B is official. Made obsolete, it is refused again.
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "bolt B"]);
        s.refresh().unwrap();
        assert_eq!(problems(&mut s), Vec::<Value>::new());
        call(
            &mut s,
            "release.obsolete",
            json!({"part": "bolt", "label": "B"}),
        )
        .unwrap();
        git(r, &["add", "."]);
        git(r, &["commit", "-q", "-m", "B obsolete"]);
        s.refresh().unwrap();
        let p = problems(&mut s);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0]["details"]["instance"], "b2");
        assert!(p[0]["message"].as_str().unwrap().contains("obsolete"));
    }
}
