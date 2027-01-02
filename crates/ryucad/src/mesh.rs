//! Display meshes. The daemon tessellates each body with parameters
//! derived from its size and the display quality, and caches the result by
//! body hash, so editing one feature re-meshes one body; beneath that, the
//! disk cache keeps them by body hash and parameters ([`crate::cache`]).
//! A body moved from another (an inserted solid, a flattened import's
//! copy) is its root's mesh moved: each root is meshed once.
//! Agents get JSON; the app can ask for a compact binary form. Exports to
//! mesh formats mesh at their own parameters through the same caches
//! ([`Cache::export_all`]).

use crate::doc::files::Feature;
use crate::error::{Code, Error, Result};
use crate::making::{Claim, Making};
use crate::rebuild::Built;
use ryu_session::job::{Job, Phase};
use ryukei::mesh::{BodyMesh, MeshParams};
use ryukei::topo::Body;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

// The wire format lives in ryu-mcad (ryueda 19.F), so ryueda reads it
// without the kernel; its paths here are unchanged.
#[cfg(test)]
use ryu_mcad::mesh::unoct;
pub use ryu_mcad::mesh::{COMPACT, ENCODING, WireBody, WireFace, WireMesh, name_hex};
use ryu_mcad::mesh::{COMPACT_VERSION, MAGIC, VERSION, Writer, name_bytes, oct, wide};

/// Decodes `ryucad.mesh.1` or `ryucad.mesh.2`, checking every index.
pub fn decode(bytes: &[u8]) -> Result<Vec<WireBody>> {
    ryu_mcad::mesh::decode(bytes).map_err(|e| Error::new(Code::InvalidDocument, e.to_string()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Quality {
    Coarse,
    #[default]
    Normal,
    Fine,
}

impl Quality {
    pub fn parse(s: &str) -> Result<Quality> {
        match s {
            "coarse" => Ok(Quality::Coarse),
            "normal" => Ok(Quality::Normal),
            "fine" => Ok(Quality::Fine),
            _ => Err(Error::new(
                Code::InvalidParam,
                format!("unknown quality {s:?}; use coarse, normal or fine"),
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Quality::Coarse => "coarse",
            Quality::Normal => "normal",
            Quality::Fine => "fine",
        }
    }

    /// The user's display quality.
    pub fn preferred() -> Quality {
        Quality::parse(
            crate::config::user("display.quality")
                .as_str()
                .unwrap_or("normal"),
        )
        .unwrap_or(Quality::Normal)
    }

    /// Tessellation parameters for a body whose bounding box has diagonal
    /// `diagonal` (meters): the chord is a fixed fraction of it, never
    /// below what ryukei accepts. The same body and quality give the same
    /// parameters on every platform.
    pub fn params(self, diagonal: f64) -> MeshParams {
        let fraction = match self {
            // Coarse is for size, not looks: visibly faceted.
            Quality::Coarse => 1e-2,
            Quality::Normal => 5e-4,
            Quality::Fine => 1.25e-4,
        };
        let floor = 10.0 * ryukei::tol::LINEAR_RESOLUTION;
        MeshParams::new((diagonal * fraction).max(floor), self.angle())
    }

    /// The most a mesh's normal turns across a triangle, and a sketch's
    /// arcs between the points they are drawn through.
    pub fn angle(self) -> f64 {
        use core::f64::consts::PI;
        match self {
            Quality::Coarse => PI / 4.0,
            Quality::Normal => PI / 12.0,
            Quality::Fine => PI * 8.0 / 180.0,
        }
    }
}

/// A body's mesh and the parameters it was made with.
#[derive(Debug)]
pub struct DisplayMesh {
    pub params: MeshParams,
    pub mesh: Result<Arc<BodyMesh>>,
}

impl DisplayMesh {
    fn bytes(&self) -> usize {
        self.mesh.as_ref().map_or(64, |m| {
            m.positions.len() * 24
                + m.corners.len() * 48
                + m.triangles.len() * 12
                + m.edges
                    .iter()
                    .map(|e| e.positions.len() * 12)
                    .sum::<usize>()
        })
    }
}

/// A built body with its hash and display mesh.
#[derive(Clone, Debug)]
pub struct Meshed {
    pub body: Body,
    pub hash: String,
    pub mesh: Arc<DisplayMesh>,
    /// The faces its mesh left out ([`unmeshed_warning`]).
    pub warning: Option<Value>,
    /// For a moved body (an inserted solid, a flattened import's copy):
    /// the hash of the mesh its mesh is moved from and the pose that
    /// moves it (#813). `mesh.get` says them as `shape` and `pose`.
    pub shape: Option<(String, ryukei::geom::Rigid)>,
    /// A field body's name (ryufield 1.B): its mesh has no B-rep faces,
    /// so it is written as one face spanning the whole mesh, by this name.
    pub field: Option<ryukei::name::Name>,
}

/// What [`Meshed::shape`] says of `b`: its source's hash and its pose,
/// when it is moved.
pub fn shape_of(b: &Built) -> Option<(String, ryukei::geom::Rigid)> {
    b.moved.as_ref().map(|m| (m.source.hash.clone(), m.pose))
}

impl Meshed {
    /// Its mesh as `mesh.get`'s JSON ([`to_json`]); a field body's is one
    /// face spanning the whole mesh, by its name, and says `kind: field`
    /// (ryufield 1.B).
    pub fn json(&self) -> Value {
        let mut v = to_json(&self.body, &self.mesh);
        if let (Some(n), Ok(mesh)) = (self.field, &self.mesh.mesh) {
            v["faces"] = json!([{"name": n.to_string(),
                                 "corners": [0, mesh.corners.len()],
                                 "triangles": [0, mesh.triangles.len()]}]);
            v["kind"] = json!("field");
        }
        v
    }

    /// Adds `shape` and `pose` to `v`, a body of `mesh.get`'s JSON, when
    /// this body is moved: bodies with one `shape` share one mesh, moved
    /// by each one's `pose`. Additive JSON only: the binary encodings
    /// (`ryucad.mesh.1` and `.2`) leave them out and don't change.
    pub fn shape_into(&self, v: &mut Value) {
        if let Some((shape, pose)) = &self.shape {
            v["shape"] = json!(shape);
            v["pose"] = crate::assembly::rigid_pose(pose).to_json();
        }
    }
}

/// The most faces [`unmeshed_warning`]'s message names; `faces` has all.
const UNMESHED_NAMED: usize = 5;

/// The warning for a body `b` (solid `solid` of `part`) whose display
/// `mesh` left faces out, or that has no mesh at all: they draw as holes.
/// `reference_faces_unmeshed` for a reference and `mesh_faults`, as
/// `check` calls it, for a solid (#2360). Each face by entity reference,
/// its fault and its STEP instance.
pub(crate) fn unmeshed_warning(
    part: &crate::doc::id::Id,
    solid: &crate::doc::id::Id,
    b: &Built,
    mesh: &DisplayMesh,
) -> Option<Value> {
    let faces: Vec<Value> = match &mesh.mesh {
        Ok(m) => m
            .faults
            .iter()
            .filter_map(|f| {
                let name = b.body.face(f.face)?.name.to_string();
                let mut v = json!({"entity": format!("{part}/{solid}/{name}"),
                                   "kind": format!("{:?}", f.kind)});
                if let Some(s) = b.origins.get(&name).and_then(|o| o.get("step")) {
                    v["step"] = s.clone();
                }
                Some(v)
            })
            .collect(),
        Err(e) => vec![json!({"error": e})],
    };
    if faces.is_empty() {
        return None;
    }
    let (code, whose) = match b.reference {
        true => ("reference_faces_unmeshed", " of the reference"),
        false => ("mesh_faults", ""),
    };
    let message = match &mesh.mesh {
        // The CLI shows a warning's message alone, so it names them.
        Ok(_) => {
            let named: Vec<String> = faces
                .iter()
                .take(UNMESHED_NAMED)
                .map(|f| {
                    let said = |k: &str| f[k].as_str().unwrap_or_default().to_owned();
                    format!("{} ({})", said("entity"), said("kind"))
                })
                .collect();
            let more = match faces.len() - named.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            format!(
                "{part}/{solid}: {} face(s){whose} don't mesh and draw as holes: {}{more}",
                faces.len(),
                named.join(", ")
            )
        }
        Err(e) => format!("{part}/{solid} doesn't mesh and isn't drawn: {}", e.message),
    };
    Some(json!({
        "code": code,
        "part": part,
        "solid": solid,
        "faces": faces,
        "message": message,
    }))
}

/// What a mesh is kept under beside its body's hash: a display quality,
/// or an export's parameters by their bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Display(Quality),
    Export([u64; 4]),
}

impl Key {
    fn export(p: &MeshParams) -> Key {
        Key::Export([
            p.chord.to_bits(),
            p.angle.to_bits(),
            p.max_edge.map_or(u64::MAX, f64::to_bits),
            p.max_triangles,
        ])
    }
}

/// Meshes by body hash and quality (or an export's parameters), least
/// recently used first out when the cache passes its budget, and the disk
/// cache beneath them, if any.
#[derive(Debug, Default)]
pub struct Cache {
    entries: BTreeMap<(String, Key), (u64, Arc<DisplayMesh>)>,
    clock: u64,
    bytes: usize,
    pub disk: Option<Arc<crate::cache::Disk>>,
    /// The meshes requests are making away from the session now.
    making: Arc<Making<Arc<DisplayMesh>>>,
    /// While a request notes what it adds ([`Cache::note`]): the keys it
    /// added and their bytes.
    noted: Option<(Vec<(String, Key)>, usize)>,
    /// The entries that are another's mesh moved (an inserted body's,
    /// design 521, or a flattened import's, #813): evicted before any mesh
    /// the kernel made, since moving the source's again costs a transform,
    /// and making it a mesh.
    derived: std::collections::BTreeSet<(String, Key)>,
    /// How many bodies this cache has sent to be meshed (made, or read
    /// from the disk): what tests read to show a mesh was moved, not made.
    /// Per cache, unlike [`kernel_meshes`], so tests running beside each
    /// other in one process don't move it.
    made: u64,
}

impl Cache {
    /// An empty cache over `disk`.
    pub fn with_disk(disk: Option<Arc<crate::cache::Disk>>) -> Cache {
        Cache {
            disk,
            ..Cache::default()
        }
    }

    /// The mesh of `built` (feature `f`), made if needed. `budget` is in
    /// bytes.
    pub fn get(
        &mut self,
        f: &Feature,
        built: &Built,
        quality: Quality,
        budget: usize,
    ) -> Arc<DisplayMesh> {
        self.get_all(&[(f, built)], quality, budget).remove(0)
    }

    /// The meshes of several bodies, in order: the ones not cached are
    /// made in parallel.
    pub fn get_all(
        &mut self,
        items: &[(&Feature, &Built)],
        quality: Quality,
        budget: usize,
    ) -> Vec<Arc<DisplayMesh>> {
        match self.get_all_for(items, quality, budget, &Job::default()) {
            Ok(m) => m,
            Err(_) => unreachable!("no job, no cancel"),
        }
    }

    /// [`Cache::get_all`] for a request's `job`: each body it meshes is a
    /// boundary. Cancelled, it keeps the meshes it made and answers
    /// `cancelled`.
    pub fn get_all_for(
        &mut self,
        items: &[(&Feature, &Built)],
        quality: Quality,
        budget: usize,
        job: &Job,
    ) -> Result<Vec<Arc<DisplayMesh>>> {
        use rayon::prelude::*;
        let key = Key::Display(quality);
        // Each root once, however many bodies move its mesh (design 521,
        // #813); then every body from its root's.
        let missing = self.roots(items.iter().copied(), key, root);
        let params = |f: &Feature, b: &Built| quality.params(diagonal(f, &b.body));
        let disk = self.disk.as_deref();
        prefetch(
            disk,
            missing.iter().map(|(f, b)| (b.hash.as_str(), params(f, b))),
        );
        self.made += missing.len() as u64;
        let stage = job.begin(Phase::Mesh, "bodies", missing.len());
        let made: Vec<Result<(String, Arc<DisplayMesh>)>> = missing
            .par_iter()
            .map(|(f, b)| {
                stage.step(|| b.hash.clone())?;
                let m = make_with(disk, b, params(f, b), job);
                // A mesh a cancel cut short is never kept.
                cut_short(&m)?;
                Ok((b.hash.clone(), Arc::new(m)))
            })
            .collect();
        drop(stage);
        let mut stopped = None;
        for r in made {
            match r {
                Ok((hash, m)) => self.add(&hash, key, &m),
                Err(e) => {
                    stopped.get_or_insert(e);
                }
            }
        }
        if let Some(e) = stopped {
            self.evict(budget);
            return Err(e);
        }
        let out = items
            .iter()
            .map(|(_, b)| self.moved_in(b, key).expect("its root is held"))
            .collect();
        self.evict(budget);
        Ok(out)
    }

    /// The roots of `items` the cache doesn't hold, to be made away from
    /// the session ([`Pending::make`]) and put back with [`Cache::put`];
    /// `None` when it holds them all. What is moved from them is moved
    /// when the request asks (a transform).
    pub fn pending(&self, items: &[(&Feature, &Built)], quality: Quality) -> Option<Pending> {
        let items: Vec<(Feature, Built)> = self
            .roots(items.iter().copied(), Key::Display(quality), root)
            .into_iter()
            .map(|(f, b)| (f.clone(), b.clone()))
            .collect();
        (!items.is_empty()).then(|| Pending {
            disk: self.disk.clone(),
            making: self.making.clone(),
            quality,
            items,
        })
    }

    /// Takes in meshes [`Pending::make`] made, keeping those the cache
    /// already has (made meanwhile by another request).
    pub fn put(&mut self, made: Made, budget: usize) {
        for (hash, m) in made.meshes {
            if !self
                .entries
                .contains_key(&(hash.clone(), Key::Display(made.quality)))
            {
                self.add(&hash, Key::Display(made.quality), &m);
            }
        }
        self.evict(budget);
    }

    /// Tests only: every display mesh held of the body `hash` gets a fault
    /// on `face`, as a reference whose face doesn't mesh has. No file is
    /// sure to keep a face unmeshed: kernel work fixed FTC 07's (#1779).
    #[cfg(test)]
    pub(crate) fn fault_face(&mut self, hash: &str, face: ryukei::topo::FaceId) {
        for ((h, key), (_, m)) in self.entries.iter_mut() {
            if h != hash || !matches!(key, Key::Display(_)) {
                continue;
            }
            if let Ok(mesh) = &m.mesh {
                let mut faulted = BodyMesh::clone(mesh);
                faulted.faults.push(ryukei::mesh::FaceFault {
                    face,
                    kind: ryukei::mesh::MeshFaultKind::BadDomain,
                });
                *m = Arc::new(DisplayMesh {
                    params: m.params,
                    mesh: Ok(Arc::new(faulted)),
                });
            }
        }
    }

    /// `b`'s mesh under `key`: held, or moved from its source's (which is
    /// moved from its own first), and kept as derived; `None` when its
    /// root's isn't held.
    fn moved_in(&mut self, b: &Built, key: Key) -> Option<Arc<DisplayMesh>> {
        self.clock += 1;
        if let Some((used, m)) = self.entries.get_mut(&(b.hash.clone(), key)) {
            *used = self.clock;
            return Some(Arc::clone(m));
        }
        let m = b.moved.as_ref()?;
        let source = self.moved_in(&m.source, key)?;
        let out = Arc::new(moved_mesh(&source, &m.pose));
        self.add(&b.hash, key, &out);
        self.derived.insert((b.hash.clone(), key));
        Some(out)
    }

    /// The roots (by `up`) of the `items` not held under `key`, those
    /// roots not held either, each once, in hash order. `T` is what a root
    /// carries beside its body: the feature that sizes a display mesh, or
    /// nothing for an export's.
    fn roots<'a, T: Copy + 'a>(
        &self,
        items: impl IntoIterator<Item = (T, &'a Built)>,
        key: Key,
        up: impl Fn(T, &'a Built) -> (T, &'a Built),
    ) -> Vec<(T, &'a Built)> {
        let mut roots: BTreeMap<&'a str, (T, &'a Built)> = BTreeMap::new();
        for (f, b) in items {
            if self.entries.contains_key(&(b.hash.clone(), key)) {
                continue;
            }
            let (rf, rb) = up(f, b);
            if !self.entries.contains_key(&(rb.hash.clone(), key)) {
                roots.entry(rb.hash.as_str()).or_insert((rf, rb));
            }
        }
        roots.into_values().collect()
    }

    fn add(&mut self, hash: &str, key: Key, m: &Arc<DisplayMesh>) {
        if let Some((keys, bytes)) = &mut self.noted
            && !self.entries.contains_key(&(hash.to_owned(), key))
        {
            keys.push((hash.to_owned(), key));
            *bytes += m.bytes();
        }
        self.bytes += m.bytes();
        self.entries
            .insert((hash.to_owned(), key), (self.clock, Arc::clone(m)));
    }

    /// The meshes of several bodies for an export at `params`, in order:
    /// each root (by hash) meshed once, and every body moved from it, those
    /// not cached in parallel.
    pub fn export_all(
        &mut self,
        items: &[&Built],
        params: &MeshParams,
        budget: usize,
    ) -> Vec<Arc<DisplayMesh>> {
        match self.export_all_for(items, params, budget, &Job::default()) {
            Ok(m) => m,
            Err(_) => unreachable!("no job, no cancel"),
        }
    }

    /// [`Cache::export_all`] for a request's `job`: each root (by hash)
    /// meshed once, and every body moved from it, those not cached in
    /// parallel; each body it meshes is a boundary, and what it made is
    /// kept when cancelled.
    pub fn export_all_for(
        &mut self,
        items: &[&Built],
        params: &MeshParams,
        budget: usize,
        job: &Job,
    ) -> Result<Vec<Arc<DisplayMesh>>> {
        use rayon::prelude::*;
        let key = Key::export(params);
        // Each root once at the export's parameters, every body moved from
        // it: what display does (design 521, #813). No feature: the
        // parameters are the export's.
        let missing = self.roots(items.iter().map(|b| ((), *b)), key, |(), b| export_root(b));
        let disk = self.disk.as_deref();
        prefetch(
            disk,
            missing.iter().map(|(_, b)| (b.hash.as_str(), *params)),
        );
        self.made += missing.len() as u64;
        let stage = job.begin(Phase::Mesh, "bodies", missing.len());
        let made: Vec<Result<(String, Arc<DisplayMesh>)>> = missing
            .par_iter()
            .map(|(_, b)| {
                stage.step(|| b.hash.clone())?;
                let m = make_with(disk, b, *params, job);
                cut_short(&m)?;
                Ok((b.hash.clone(), Arc::new(m)))
            })
            .collect();
        drop(stage);
        let mut stopped = None;
        for r in made {
            match r {
                Ok((hash, m)) => self.add(&hash, key, &m),
                Err(e) => {
                    stopped.get_or_insert(e);
                }
            }
        }
        if let Some(e) = stopped {
            self.evict(budget);
            return Err(e);
        }
        let out = items
            .iter()
            .map(|b| self.moved_in(b, key).expect("its root is held"))
            .collect();
        // What it made stays until the budget pushes it out, the meshes the
        // export uses last.
        self.evict(budget);
        Ok(out)
    }

    /// Drops the least recently used meshes until the cache fits `budget`,
    /// keeping at least one.
    fn evict(&mut self, budget: usize) {
        // Moved meshes first, oldest first; then the kernel's, oldest first.
        while self.bytes > budget && self.entries.len() > 1 {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(k, (used, _))| (!self.derived.contains(*k), *used))
                .map(|(k, _)| k.clone())
                .expect("not empty");
            let (_, gone) = self.entries.remove(&oldest).expect("present");
            self.derived.remove(&oldest);
            self.bytes -= gone.bytes();
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Starts noting the meshes added from now on: what a render counts
    /// against its budget, and takes back out when refused (#407).
    pub fn note(&mut self) {
        self.noted = Some((Vec::new(), 0));
    }

    /// The bytes of the meshes added since [`Cache::note`].
    pub fn noted_bytes(&self) -> usize {
        self.noted.as_ref().map_or(0, |(_, b)| *b)
    }

    /// Stops noting; with `forget`, takes the meshes added since
    /// [`Cache::note`] back out (those still held).
    pub fn end_note(&mut self, forget: bool) {
        let Some((keys, _)) = self.noted.take() else {
            return;
        };
        if forget {
            for k in keys {
                if let Some((_, gone)) = self.entries.remove(&k) {
                    self.derived.remove(&k);
                    self.bytes -= gone.bytes();
                }
            }
        }
    }

    /// How many bodies this cache has sent to be meshed.
    pub fn made(&self) -> u64 {
        self.made
    }

    /// Whether the mesh of the body with `hash` at `quality` is held.
    pub fn has(&self, hash: &str, quality: Quality) -> bool {
        self.entries
            .contains_key(&(hash.to_owned(), Key::Display(quality)))
    }

    /// What the meshes held take, in bytes.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Meshes a cache lacks, with what making them needs, so the daemon can
/// make them without holding its session (#91).
pub struct Pending {
    disk: Option<Arc<crate::cache::Disk>>,
    making: Arc<Making<Arc<DisplayMesh>>>,
    quality: Quality,
    items: Vec<(Feature, Built)>,
}

/// Meshes [`Pending::make`] made, for [`Cache::put`].
pub struct Made {
    quality: Quality,
    meshes: Vec<(String, Arc<DisplayMesh>)>,
}

impl Pending {
    /// Makes the meshes, side by side, as [`Cache::get_all`] would.
    pub fn make(self) -> Made {
        self.make_for(&Job::default())
    }

    /// [`Pending::make`] for a request's `job`: once it is cancelled, the
    /// bodies not yet begun aren't meshed (the request then answers
    /// `cancelled` at its own boundary).
    pub fn make_for(self, job: &Job) -> Made {
        let (disk, quality) = (self.disk.as_deref(), self.quality);
        let params = |f: &Feature, b: &Built| quality.params(diagonal(f, &b.body));
        prefetch(
            disk,
            self.items
                .iter()
                .map(|(f, b)| (b.hash.as_str(), params(f, b))),
        );
        let stage = job.begin(Phase::Mesh, "bodies", self.items.len());
        let key = |i: usize| {
            let (f, b) = &self.items[i];
            disk_input(&b.hash, &params(f, b))
        };
        // The mesh of body `i`, unless another request is making it.
        let one = |i: usize| {
            let mine = match self.making.claim(key(i)) {
                Claim::Mine(mine) => mine,
                Claim::Theirs(slot) => return Err(slot),
            };
            let (f, b) = &self.items[i];
            let make = || {
                stage.step(|| b.hash.clone()).ok()?;
                test_hold(job);
                let m = make_with(disk, b, params(f, b), job);
                cut_short(&m).ok()?;
                Some(Arc::new(m))
            };
            let made = make();
            if let Some(m) = &made {
                mine.give(Arc::clone(m));
            }
            Ok(made)
        };
        let mut meshes = Vec::with_capacity(self.items.len());
        let mut left: Vec<usize> = (0..self.items.len()).collect();
        while !left.is_empty() && !job.is_cancelled() {
            // Each in a lane, so a quick body never waits for a slow one
            // that shares its threads (#2492).
            let made = crate::lanes::each(left.len(), |k| one(left[k]));
            // What another request makes is waited for once nothing is
            // left to make here, and in no lane; what it gave up is made
            // here after all.
            let mut again = Vec::new();
            for (i, m) in left.into_iter().zip(made) {
                let hash = &self.items[i].1.hash;
                let m = m.unwrap_or_else(|slot| {
                    let m = slot.wait(job);
                    match &m {
                        Some(_) => drop(stage.step(|| hash.clone())),
                        None => again.push(i),
                    }
                    m
                });
                meshes.extend(m.map(|m| (hash.clone(), m)));
            }
            left = again;
        }
        Made { quality, meshes }
    }
}

/// Names a file in a daemon's environment: while there is one, the bodies
/// a `mesh.get` makes without the lock wait before they are made, unless
/// it is cancelled. For tests of cancelling; read once.
pub const TEST_HOLD_VAR: &str = "RYUCAD_TEST_HOLD_MESHES";

fn test_hold(job: &Job) {
    static FILE: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    if let Some(file) = FILE.get_or_init(|| std::env::var_os(TEST_HOLD_VAR).map(Into::into)) {
        while file.exists() && !job.is_cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// The diagonal of the feature's bounding box.
fn diagonal(f: &Feature, body: &Body) -> f64 {
    match crate::inspect::extent(f).or_else(|| crate::inspect::loose_extent(body)) {
        Some((lo, hi)) => {
            let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        }
        None => 1.0,
    }
}

/// The disk cache's key for a mesh of the body hashed `hash` made with
/// `params`.
fn disk_input(hash: &str, params: &MeshParams) -> Vec<u8> {
    let mut v = hash.as_bytes().to_vec();
    v.push(0);
    for x in [params.chord, params.angle, params.max_edge.unwrap_or(-1.0)] {
        v.extend_from_slice(&x.to_bits().to_le_bytes());
    }
    v.extend_from_slice(&params.max_triangles.to_le_bytes());
    v
}

/// Asks a remote cache behind `disk`, in one batch, for the meshes of the
/// bodies hashed so at those parameters that the disk cache lacks.
fn prefetch<'a>(
    disk: Option<&crate::cache::Disk>,
    items: impl Iterator<Item = (&'a str, MeshParams)>,
) {
    if let Some(d) = disk.filter(|d| d.remote().is_some()) {
        let inputs: Vec<Vec<u8>> = items.map(|(h, p)| disk_input(h, &p)).collect();
        d.prefetch(crate::cache::Kind::Mesh, &inputs);
    }
}

/// How many bodies the kernel has meshed in this process: what the insert
/// bar (a binary of one test) reads to show a mesh was moved, not made.
/// Tests in a binary of many read [`Cache::made`] instead.
static KERNEL_MESHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many bodies the kernel has meshed in this process.
pub fn kernel_meshes() -> u64 {
    KERNEL_MESHES.load(std::sync::atomic::Ordering::Relaxed)
}

/// `m` moved by `pose` in place: every position and corner normal, the
/// triangles, faces and edges as they are. Deterministic: `Rigid`'s
/// products, nothing else.
pub(crate) fn move_mesh(m: &mut BodyMesh, pose: &ryukei::geom::Rigid) {
    for p in &mut m.positions {
        *p = pose.apply_point(*p);
    }
    for c in &mut m.corners {
        c.normal = pose.apply_unit(c.normal);
    }
}

/// `m` moved by `pose` ([`move_mesh`]), its parameters kept.
fn moved_mesh(m: &DisplayMesh, pose: &ryukei::geom::Rigid) -> DisplayMesh {
    let mesh = match &m.mesh {
        Ok(b) => {
            let mut out = BodyMesh::clone(b);
            move_mesh(&mut out, pose);
            Ok(Arc::new(out))
        }
        Err(e) => Err(e.clone()),
    };
    DisplayMesh {
        params: m.params,
        mesh,
    }
}

/// The body `b`'s mesh is made from, with the feature that sizes it:
/// `b` itself, or the end of its `moved` chain (an inserted solid's
/// source, a flattened import's file body under its shape, or an inserted
/// flattened body's file body). Everything else is moved from it.
fn root<'a>(f: &'a Feature, b: &'a Built) -> (&'a Feature, &'a Built) {
    match &b.moved {
        Some(m) => root(&m.feature, &m.source),
        None => (f, b),
    }
}

/// [`root`] for an export, whose parameters are its own: no feature.
fn export_root(b: &Built) -> ((), &Built) {
    match &b.moved {
        Some(m) => export_root(&m.source),
        None => ((), b),
    }
}

/// The request's `cancelled` for a mesh a cancel stopped inside the
/// kernel, which no cache may keep (plan 15.A).
fn cut_short(m: &DisplayMesh) -> Result<()> {
    match &m.mesh {
        Err(e) if e.code == Code::Cancelled => Err(e.clone()),
        _ => Ok(()),
    }
}

/// The mesh of `built` at `params`: from `disk` if it holds it, else
/// made, and written to `disk` when it meshed. A mesh past ryukei's budget
/// says by how much (`triangles`).
fn make_with(
    disk: Option<&crate::cache::Disk>,
    built: &Built,
    params: MeshParams,
    job: &Job,
) -> DisplayMesh {
    use crate::cache::Kind;
    let input = disk_input(&built.hash, &params);
    if let Some(d) = disk
        && let Some(bytes) = d.get(Kind::Mesh, &input)
    {
        match ryukei::codec::decode_mesh(&bytes) {
            Ok(m) => {
                return DisplayMesh {
                    params,
                    mesh: Ok(Arc::new(m)),
                };
            }
            Err(_) => d.discard(Kind::Mesh, &input),
        }
    }
    let work = crate::work::work(job);
    KERNEL_MESHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let made = crate::work::caught("mesh", &built.hash, || {
        ryukei::mesh::tessellate_with(&built.body, &params, &work)
    });
    let mesh = made.map_err(|panic| {
        Error::new(
            Code::MeshFailed,
            format!(
                "can't mesh the body: internal error: {panic}; {}",
                crate::work::REPORT
            ),
        )
        .with("kernel", panic)
    });
    let mesh = mesh.and_then(|r| {
        r.map_err(|e| {
            if let Some(stopped) = crate::work::stopped(&e, job) {
                return stopped;
            }
            let err = Error::new(Code::MeshFailed, format!("can't mesh the body: {e}"))
                .with("kernel", format!("{e:?}"));
            match e {
                ryukei::Error::MeshTooLarge { triangles } => err.with("triangles", triangles),
                _ => err,
            }
        })
    });
    if let (Some(d), Ok(m)) = (disk, &mesh) {
        d.put(Kind::Mesh, &input, &ryukei::codec::encode_mesh(m));
    }
    DisplayMesh {
        params,
        mesh: mesh.map(Arc::new),
    }
}

/// The mesh as JSON: welded positions (meters), corners (a position and a
/// normal each), triangles of corners counterclockwise from outside, and
/// faces, edges and vertices by stable name.
pub fn to_json(body: &Body, m: &DisplayMesh) -> Value {
    let params = json!({"chord": m.params.chord, "angle": m.params.angle});
    let mesh = match &m.mesh {
        Ok(mesh) => mesh,
        Err(e) => return json!({"ok": false, "params": params, "error": e}),
    };
    let face_name = |id| body.face(id).expect("live face").name.to_string();
    let positions: Vec<[f64; 3]> = mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let corners: Vec<Value> = mesh
        .corners
        .iter()
        .map(|c| {
            let n = c.normal.get();
            json!([c.position, n.x, n.y, n.z])
        })
        .collect();
    let faces: Vec<Value> = mesh
        .faces
        .iter()
        .map(|f| {
            json!({"name": face_name(f.face),
                   "corners": [f.corners.start, f.corners.end],
                   "triangles": [f.triangles.start, f.triangles.end]})
        })
        .collect();
    let edges: Vec<Value> = mesh
        .edges
        .iter()
        .map(|e| json!({"name": body.edge(e.edge).expect("live edge").name.to_string(), "positions": e.positions}))
        .collect();
    let vertices: Vec<Value> = body
        .vertices()
        .enumerate()
        .map(|(i, v)| json!({"name": body.vertex(v).expect("live vertex").name.to_string(), "position": i}))
        .collect();
    let faults: Vec<Value> = mesh
        .faults
        .iter()
        .map(|f| json!({"face": face_name(f.face), "kind": format!("{:?}", f.kind)}))
        .collect();
    json!({
        "ok": true,
        "params": params,
        "positions": positions,
        "corners": corners,
        "triangles": mesh.triangles,
        "faces": faces,
        "edges": edges,
        "vertices": vertices,
        "faults": faults,
    })
}

/// A body's centre: positions are sent as f32 offsets from it, which keeps
/// display error far below a pixel anywhere in the ±500 m size box.
fn centre(positions: &[ryukei::geom::Point3]) -> [f64; 3] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in positions {
        for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[k] = lo[k].min(x);
            hi[k] = hi[k].max(x);
        }
    }
    if positions.is_empty() {
        return [0.0; 3];
    }
    [0, 1, 2].map(|k| lo[k] + (hi[k] - lo[k]) / 2.0)
}

/// Encodes a part's display meshes as `ryucad.mesh.1` (little endian):
///
/// ```text
/// "RYMS" u32:version u32:bodies
/// per body: str16 feature, str16 hash, u8 status (0 ok, 1 error)
///   error: str32 JSON of the error
///   ok:    f64×3 origin, f64 chord, f64 angle
///          u32 n, n × f32×3 positions (offsets from origin)
///          u32 n, n × (u32 position, f32×3 normal) corners
///          u32 n, n × u32×3 triangles (of corners)
///          u32 n, n × (name, u32 corner start, end, u32 triangle start, end) faces
///          u32 n, n × (name, u32 k, k × u32 position) edges
///          u32 n, n × (name, u32 position) vertices
///          u32 n, n × (name, str16 kind) faults
/// name = 16 bytes; str16/str32 = u16/u32 length then UTF-8
/// ```
pub fn encode<K: AsRef<str>>(bodies: &[(K, Result<Meshed>)]) -> Vec<u8> {
    encode_as(bodies, false)
}

/// Encodes a part's display meshes as `ryucad.mesh.2`: `ryucad.mesh.1`
/// (version 2), but for these, about half its size:
///
/// ```text
/// u32 n, n × (index position, i16×2 normal) corners
/// u32 n, n × index×3 triangles
/// edges' and vertices' positions as indices
/// index = u16 where what it indexes numbers at most 65,536, else u32;
/// normal = octahedral, each i16 a coordinate times 32,767
/// ```
///
/// The app reads it; `ryucad.mesh.1` stays what `binary` sends, which
/// other readers (the hosted viewer) decode.
pub fn encode_compact<K: AsRef<str>>(bodies: &[(K, Result<Meshed>)]) -> Vec<u8> {
    encode_as(bodies, true)
}

fn encode_as<K: AsRef<str>>(bodies: &[(K, Result<Meshed>)], compact: bool) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.0.extend_from_slice(MAGIC);
    w.u32(if compact { COMPACT_VERSION } else { VERSION });
    w.len(bodies.len());
    for (id, r) in bodies {
        w.str16(id.as_ref());
        let m = match r {
            Ok(m) => m,
            Err(e) => {
                w.str16("");
                w.u8(1);
                w.str32(&json!(e).to_string());
                continue;
            }
        };
        w.str16(&m.hash);
        let mesh = match &m.mesh.mesh {
            Ok(mesh) => mesh,
            Err(e) => {
                w.u8(1);
                w.str32(&json!(e).to_string());
                continue;
            }
        };
        w.u8(0);
        let body = &m.body;
        let o = centre(&mesh.positions);
        o.iter().for_each(|x| w.f64(*x));
        w.f64(m.mesh.params.chord);
        w.f64(m.mesh.params.angle);
        w.len(mesh.positions.len());
        for p in &mesh.positions {
            for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
                w.f32((x - o[k]) as f32);
            }
        }
        // Indices are four bytes in `ryucad.mesh.1`, as wide as needed in
        // the compact encoding.
        let (wp, wc) = (
            !compact || wide(mesh.positions.len()),
            !compact || wide(mesh.corners.len()),
        );
        w.len(mesh.corners.len());
        for c in &mesh.corners {
            w.index(c.position, wp);
            let n = c.normal.get();
            if compact {
                oct([n.x, n.y, n.z])
                    .into_iter()
                    .for_each(|x| w.u16(x as u16));
            } else {
                [n.x, n.y, n.z].into_iter().for_each(|x| w.f32(x as f32));
            }
        }
        w.len(mesh.triangles.len());
        mesh.triangles
            .iter()
            .flatten()
            .for_each(|i| w.index(*i, wc));
        let named = |w: &mut Writer, hex: String| w.0.extend_from_slice(&name_bytes(&hex));
        if let Some(n) = m.field {
            // A field body (ryufield 1.B): one face, the whole mesh.
            w.len(1);
            named(&mut w, n.to_string());
            [0, mesh.corners.len(), 0, mesh.triangles.len()]
                .into_iter()
                .for_each(|x| w.u32(x as u32));
        } else {
            w.len(mesh.faces.len());
            for f in &mesh.faces {
                named(
                    &mut w,
                    body.face(f.face).expect("live face").name.to_string(),
                );
                [
                    f.corners.start,
                    f.corners.end,
                    f.triangles.start,
                    f.triangles.end,
                ]
                .into_iter()
                .for_each(|x| w.u32(x));
            }
        }
        w.len(mesh.edges.len());
        for e in &mesh.edges {
            named(
                &mut w,
                body.edge(e.edge).expect("live edge").name.to_string(),
            );
            w.len(e.positions.len());
            e.positions.iter().for_each(|p| w.index(*p, wp));
        }
        let vertices: Vec<_> = body.vertices().collect();
        w.len(vertices.len());
        for (i, v) in vertices.into_iter().enumerate() {
            named(
                &mut w,
                body.vertex(v).expect("live vertex").name.to_string(),
            );
            w.index(i as u32, wp);
        }
        w.len(mesh.faults.len());
        for f in &mesh.faults {
            named(
                &mut w,
                body.face(f.face).expect("live face").name.to_string(),
            );
            w.str16(&format!("{:?}", f.kind));
        }
    }
    w.0
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::files::{Placement, Primitive, PrimitiveType};
    use crate::doc::id::Id;
    use crate::rebuild::build_feature;
    use crate::units::{Quantity, Unit};

    fn sphere(r: &str) -> (Feature, Built) {
        let f = Feature::Primitive(Primitive {
            align: None,
            ty: PrimitiveType::Sphere,
            params: [("radius".to_owned(), Quantity::parse(r, Unit::Mm).unwrap())].into(),
            placement: Placement::identity(Unit::Mm),
            combine: crate::doc::solid::Combine::NEW,
        });
        let id = Id::parse("s", "feature").unwrap();
        let b = build_feature(&id, &id, &f).unwrap();
        (f, b)
    }

    /// A sphere of radius `r` built as feature `id`: its names follow `id`.
    pub(crate) fn sphere_built(r: &str, id: &str) -> (Feature, Built) {
        let f = Feature::Primitive(Primitive {
            align: None,
            ty: PrimitiveType::Sphere,
            params: [("radius".to_owned(), Quantity::parse(r, Unit::Mm).unwrap())].into(),
            placement: Placement::identity(Unit::Mm),
            combine: crate::doc::solid::Combine::NEW,
        });
        let id = Id::parse(id, "feature").unwrap();
        let b = build_feature(&id, &id, &f).unwrap();
        (f, b)
    }

    /// A body another request is making is waited for, the others made
    /// meanwhile; one it gives up is made here (#2492).
    #[test]
    fn a_body_being_made_by_another_request_is_made_once() {
        let bodies = [sphere("1 mm"), sphere("2 mm"), sphere("3 mm")];
        let items: Vec<_> = bodies.iter().map(|(f, b)| (f, b)).collect();
        let mut cache = Cache::default();
        let making = Arc::clone(&cache.making);
        let claim = |(f, b): &(Feature, Built)| {
            let params = Quality::Normal.params(diagonal(f, &b.body));
            match making.claim(disk_input(&b.hash, &params)) {
                Claim::Mine(m) => (m, params),
                Claim::Theirs(_) => panic!("nobody makes it yet"),
            }
        };
        let ((first, params), (second, _)) = (claim(&bodies[0]), claim(&bodies[1]));
        let theirs = Arc::new(make_with(None, &bodies[0].1, params, &Job::default()));
        let pending = cache.pending(&items, Quality::Normal).unwrap();
        let made = std::thread::scope(|s| {
            let made = s.spawn(|| pending.make());
            while !(first.is_awaited() && second.is_awaited()) {
                std::thread::yield_now();
            }
            drop(second);
            first.give(Arc::clone(&theirs));
            made.join().unwrap()
        });
        assert_eq!(made.meshes.len(), 3);
        let of = |b: &Built| &made.meshes.iter().find(|(h, _)| *h == b.hash).unwrap().1;
        assert!(Arc::ptr_eq(of(&bodies[0].1), &theirs), "the other's own");
        assert!(of(&bodies[1].1).mesh.is_ok());
        cache.put(made, usize::MAX);
        assert!(cache.pending(&items, Quality::Normal).is_none());
        assert!(matches!(making.claim(Vec::new()), Claim::Mine(_)));
    }

    #[test]
    fn an_inserted_solid_whose_source_isnt_held_makes_the_source_once() {
        let (_dir, mut s) = crate::insert::tests::boarded();
        // Off the identity: at the identity an insert shares its source's
        // `Arc` and moves nothing.
        crate::testing::call(
            &mut s,
            "feature.edit",
            serde_json::json!({"part": "enclosure",
            "id": "pcb", "placement": {"origin": ["0 mm", "0 mm", "5 mm"]}}),
        )
        .unwrap();
        let id = crate::assembly::tests::id;
        let r = s.rebuilt(&id("enclosure")).unwrap().clone();
        let ins = s.project().part(&id("enclosure")).unwrap().features[&id("pcb")]
            .as_ref()
            .unwrap()
            .clone();
        let bodies: Vec<Arc<Built>> = r
            .output(&id("pcb"))
            .unwrap()
            .solids()
            .iter()
            .map(|(_, b)| Arc::clone(b))
            .collect();
        assert_eq!(bodies.len(), 2, "the board and u1");
        let items: Vec<(&Feature, &Built)> = bodies.iter().map(|b| (&ins, b.as_ref())).collect();
        let mut cache = Cache::with_disk(None);
        let meshes = cache.get_all(&items, Quality::Normal, usize::MAX);
        assert_eq!(cache.made(), 2, "each source once");
        for (b, m) in bodies.iter().zip(&meshes) {
            let source = &b.moved.as_ref().unwrap().source;
            assert!(
                cache.has(&source.hash, Quality::Normal),
                "the source is kept"
            );
            assert!(cache.has(&b.hash, Quality::Normal));
            assert!(m.mesh.is_ok());
        }
        // Pending, away from the session: the sources only, then moved.
        let mut cache = Cache::with_disk(None);
        let pending = cache.pending(&items, Quality::Normal).unwrap();
        cache.put(pending.make(), usize::MAX);
        assert!(
            cache.pending(&items, Quality::Normal).is_none(),
            "the roots are held"
        );
        let before = cache.made();
        cache.get_all(&items, Quality::Normal, usize::MAX);
        assert_eq!(cache.made(), before, "only moved");
    }

    /// Design 698: an inserted solid's export mesh is its source's moved,
    /// as its display mesh is, made once.
    #[test]
    fn an_inserted_solids_export_mesh_is_its_sources_moved() {
        let (_dir, mut s) = crate::insert::tests::boarded();
        crate::testing::call(
            &mut s,
            "feature.edit",
            serde_json::json!({"part": "enclosure",
            "id": "pcb", "placement": {"origin": ["0 mm", "0 mm", "5 mm"]}}),
        )
        .unwrap();
        let id = crate::assembly::tests::id;
        let r = s.rebuilt(&id("enclosure")).unwrap().clone();
        let b = Arc::clone(&r.output(&id("pcb")).unwrap().solids()[0].1);
        let m = b.moved.as_ref().unwrap();
        let params = MeshParams::new(5e-5, 0.35);
        let mut cache = Cache::with_disk(None);
        let made = cache.export_all(&[&m.source, &b], &params, usize::MAX);
        assert_eq!(cache.made(), 1, "the source once");
        let (a, z) = (
            made[0].mesh.as_ref().unwrap(),
            made[1].mesh.as_ref().unwrap(),
        );
        assert_eq!(a.triangles, z.triangles);
        assert_eq!(z.positions[0], m.pose.apply_point(a.positions[0]));
        assert_eq!(made[1].params.chord.to_bits(), params.chord.to_bits());
    }

    #[test]
    fn an_inserted_solid_is_meshed_as_its_source_moved() {
        let (_dir, mut s) = crate::insert::tests::boarded();
        crate::testing::call(
            &mut s,
            "feature.edit",
            serde_json::json!({"part": "enclosure",
            "id": "pcb", "placement": {"origin": ["0 mm", "0 mm", "5 mm"]}}),
        )
        .unwrap();
        let src = s
            .rebuilt(&crate::assembly::tests::id("pcb"))
            .unwrap()
            .output(&crate::assembly::tests::id("board"))
            .unwrap()
            .solids()[0]
            .1
            .clone();
        let r = s
            .rebuilt(&crate::assembly::tests::id("enclosure"))
            .unwrap()
            .clone();
        let (_, b) = &r
            .output(&crate::assembly::tests::id("pcb"))
            .unwrap()
            .solids()[0];
        let mut cache = Cache::with_disk(None);
        let f = crate::doc::files::Feature::Insert(Box::new(
            s.project()
                .part(&crate::assembly::tests::id("enclosure"))
                .unwrap()
                .features[&crate::assembly::tests::id("pcb")]
                .as_ref()
                .unwrap()
                .insert()
                .unwrap()
                .clone(),
        ));
        let m = &b.moved.as_ref().unwrap();
        let source = cache.get(&m.feature, &src, Quality::Normal, usize::MAX);
        let before = cache.made();
        let moved = cache.get(&f, b, Quality::Normal, usize::MAX);
        assert_eq!(
            cache.made(),
            before,
            "the source's mesh is moved, not made again"
        );
        let (a, z) = (source.mesh.as_ref().unwrap(), moved.mesh.as_ref().unwrap());
        assert_eq!(a.triangles, z.triangles);
        assert_eq!(z.positions[0], m.pose.apply_point(a.positions[0]));
    }

    #[test]
    fn a_moved_mesh_is_evicted_before_its_source() {
        let (_dir, mut s) = crate::insert::tests::boarded();
        let id = crate::assembly::tests::id;
        let src = s
            .rebuilt(&id("pcb"))
            .unwrap()
            .output(&id("board"))
            .unwrap()
            .solids()[0]
            .1
            .clone();
        let ins = s.project().part(&id("enclosure")).unwrap().features[&id("pcb")]
            .as_ref()
            .unwrap()
            .clone();
        let at = |s: &mut crate::session::Session, z: &str| {
            crate::testing::call(
                s,
                "feature.edit",
                serde_json::json!({"part": "enclosure", "id": "pcb",
                "placement": {"origin": ["0 mm", "0 mm", z]}}),
            )
            .unwrap();
            let r = s.rebuilt(&id("enclosure")).unwrap().clone();
            r.output(&id("pcb")).unwrap().solids()[0].1.clone()
        };
        let (one, two) = (at(&mut s, "5 mm"), at(&mut s, "6 mm"));
        let feature = one.moved.as_ref().unwrap().feature.clone();
        let mut cache = Cache::with_disk(None);
        let source = cache.get(&feature, &src, Quality::Normal, usize::MAX);
        // A budget for the source alone: the moved mesh goes, the source stays.
        let budget = source.bytes();
        cache.get(&ins, &one, Quality::Normal, budget);
        assert!(cache.has(&src.hash, Quality::Normal));
        assert!(!cache.has(&one.hash, Quality::Normal));
        // So a placement moved again meshes nothing.
        let before = cache.made();
        cache.get(&ins, &two, Quality::Normal, budget);
        assert_eq!(cache.made(), before, "the source was meshed again");
    }

    #[test]
    fn a_references_unmeshed_faces_are_warned_of() {
        let (f, mut b) = sphere("10 mm");
        b.reference = true;
        let mut cache = Cache::default();
        let good = cache.get(&f, &b, Quality::Coarse, usize::MAX);
        let (p, r) = (
            Id::parse("p", "part").unwrap(),
            Id::parse("r", "feature").unwrap(),
        );
        assert!(unmeshed_warning(&p, &r, &b, &good).is_none());
        let mut m = good.mesh.as_ref().unwrap().as_ref().clone();
        let face = b.body.faces().next().unwrap();
        m.faults.push(ryukei::mesh::FaceFault {
            face,
            kind: ryukei::mesh::MeshFaultKind::BadDomain,
        });
        let mesh = DisplayMesh {
            params: good.params,
            mesh: Ok(Arc::new(m)),
        };
        let w = unmeshed_warning(&p, &r, &b, &mesh).unwrap();
        assert_eq!(w["code"], "reference_faces_unmeshed");
        assert_eq!(w["faces"].as_array().unwrap().len(), 1);
        assert!(
            w["faces"][0]["entity"]
                .as_str()
                .unwrap()
                .starts_with("p/r/")
        );
        // A solid's are said as `check` says them (#2360), and so is a
        // body with no mesh.
        b.reference = false;
        assert!(unmeshed_warning(&p, &r, &b, &good).is_none());
        let w = unmeshed_warning(&p, &r, &b, &mesh).unwrap();
        assert_eq!(w["code"], "mesh_faults");
        assert_eq!(w["faces"][0]["kind"], "BadDomain");
        // Its message names the first few, all the CLI shows of it.
        let one = |w: &Value| format!("{} (BadDomain)", w["faces"][0]["entity"].as_str().unwrap());
        assert!(w["message"].as_str().unwrap().ends_with(&one(&w)), "{w}");
        let mut many = mesh.mesh.as_ref().unwrap().as_ref().clone();
        many.faults = vec![many.faults[0]; UNMESHED_NAMED + 2];
        let many = DisplayMesh {
            params: good.params,
            mesh: Ok(Arc::new(many)),
        };
        let w = unmeshed_warning(&p, &r, &b, &many).unwrap();
        let said = w["message"].as_str().unwrap();
        assert_eq!(said.matches(&one(&w)).count(), UNMESHED_NAMED, "{said}");
        assert!(said.ends_with(" and 2 more"), "{said}");
        assert_eq!(w["faces"].as_array().unwrap().len(), UNMESHED_NAMED + 2);
        let none = DisplayMesh {
            params: good.params,
            mesh: Err(crate::error::Error::new(
                crate::error::Code::BooleanFailed,
                "no mesh",
            )),
        };
        let w = unmeshed_warning(&p, &r, &b, &none).unwrap();
        assert!(w["message"].as_str().unwrap().contains("isn't drawn"));
    }

    #[test]
    fn binary_carries_what_json_does() {
        let (f, b) = sphere("10 mm");
        let mut cache = Cache::default();
        let m = Meshed {
            field: None,
            body: b.body.clone(),
            hash: b.hash.clone(),
            mesh: cache.get(&f, &b, Quality::Coarse, usize::MAX),
            warning: None,
            shape: None,
        };
        let id = |s: &str| Id::parse(s, "feature").unwrap();
        let failed = Err(Error::new(Code::RebuildFailed, "no"));
        let bytes = encode(&[(id("s"), Ok(m.clone())), (id("t"), failed)]);
        let wire = decode(&bytes).unwrap();
        assert_eq!(wire.len(), 2);
        assert_eq!(
            (wire[0].feature.as_str(), wire[0].hash.as_str()),
            ("s", b.hash.as_str())
        );
        assert_eq!(wire[1].mesh.as_ref().unwrap_err()["code"], "rebuild_failed");
        let w = wire[0].mesh.as_ref().unwrap();
        let j = to_json(&m.body, &m.mesh);
        assert_eq!(w.triangles.len(), j["triangles"].as_array().unwrap().len());
        assert_eq!(json!(w.triangles), j["triangles"]);
        assert_eq!(name_hex(&w.faces[0].name), j["faces"][0]["name"]);
        // Positions agree to f32 precision around the body's centre.
        for (p, q) in w.positions.iter().zip(j["positions"].as_array().unwrap()) {
            for k in 0..3 {
                let exact = q[k].as_f64().unwrap();
                assert!((w.origin[k] + p[k] as f64 - exact).abs() < 1e-8);
            }
        }
        // Truncations are errors, never panics: the first and last bytes,
        // and cuts spread through the middle.
        let step = (bytes.len() / 300).max(1);
        let cuts = (0..64)
            .chain((0..bytes.len()).step_by(step))
            .chain(bytes.len() - 64..bytes.len());
        for n in cuts {
            assert!(decode(&bytes[..n]).is_err(), "{n}");
        }
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(decode(&bad).is_err());
    }

    /// `m`'s wire form both ways: `ryucad.mesh.1` and `ryucad.mesh.2`.
    fn both_ways(m: &Meshed) -> (Vec<u8>, WireMesh, Vec<u8>, WireMesh) {
        let id = Id::parse("s", "feature").unwrap();
        let bodies = [(id, Ok(m.clone()))];
        let (one, two) = (encode(&bodies), encode_compact(&bodies));
        let wire = |b: &[u8]| decode(b).unwrap().remove(0).mesh.unwrap();
        let (w1, w2) = (wire(&one), wire(&two));
        (one, w1, two, w2)
    }

    /// The compact encoding carries what `ryucad.mesh.1` does, bit for
    /// bit but for normals, which turn by at most 2e-4 rad.
    fn alike(w1: &WireMesh, w2: &WireMesh) {
        assert_eq!(w1.positions, w2.positions);
        assert_eq!(w1.triangles, w2.triangles);
        assert_eq!(w1.faces, w2.faces);
        assert_eq!(w1.edges, w2.edges);
        assert_eq!(w1.vertices, w2.vertices);
        assert_eq!(w1.faults, w2.faults);
        assert_eq!(
            (w1.origin, w1.chord, w1.angle),
            (w2.origin, w2.chord, w2.angle)
        );
        assert_eq!(w1.corners.len(), w2.corners.len());
        for ((p1, n1), (p2, n2)) in w1.corners.iter().zip(&w2.corners) {
            assert_eq!(p1, p2);
            let f = |n: &[f32; 3]| n.map(f64::from);
            assert!(turn(f(n1), f(n2)) < 2e-4, "{n1:?} {n2:?}");
            let len: f32 = n2.iter().map(|x| x * x).sum();
            assert!((len - 1.0).abs() < 1e-6);
        }
    }

    /// The angle between unit vectors, from their cross product: precise
    /// where a dot product's cosine isn't.
    fn turn(a: [f64; 3], b: [f64; 3]) -> f64 {
        let c = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()
    }

    #[test]
    fn the_compact_encoding_carries_the_same_mesh_in_about_half() {
        let (f, b) = sphere("10 mm");
        let m = Meshed {
            field: None,
            body: b.body.clone(),
            hash: b.hash.clone(),
            mesh: Cache::default().get(&f, &b, Quality::Normal, usize::MAX),
            warning: None,
            shape: None,
        };
        let (one, w1, two, w2) = both_ways(&m);
        alike(&w1, &w2);
        assert!(
            two.len() * 10 <= one.len() * 6,
            "{} bytes against {}",
            two.len(),
            one.len()
        );
        let step = (two.len() / 300).max(1);
        for n in (0..two.len()).step_by(step) {
            assert!(decode(&two[..n]).is_err(), "{n}");
        }
    }

    #[test]
    fn indices_widen_past_65536() {
        let (_, b) = sphere("10 mm");
        let params = MeshParams::new(2e-7, Quality::Normal.angle());
        let mesh = ryukei::mesh::tessellate(&b.body, &params).unwrap();
        assert!(wide(mesh.positions.len()) && wide(mesh.corners.len()));
        let m = Meshed {
            field: None,
            body: b.body.clone(),
            hash: b.hash.clone(),
            mesh: Arc::new(DisplayMesh {
                params,
                mesh: Ok(Arc::new(mesh)),
            }),
            warning: None,
            shape: None,
        };
        let (_, w1, _, w2) = both_ways(&m);
        alike(&w1, &w2);
        assert!(!wide(1 << 16) && wide((1 << 16) + 1));
    }

    #[test]
    fn octahedral_normals_round_trip() {
        let s = 1.0 / 3f64.sqrt();
        let mut normals = vec![
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [s, -s, -s],
            [-s, s, -s],
        ];
        // A spiral over the sphere.
        for i in 0..2000 {
            let z = 1.0 - (2 * i + 1) as f64 / 2000.0;
            let r = (1.0 - z * z).sqrt();
            let (sn, cs) = ryukei::math::sin_cos(i as f64 * 2.399_963);
            normals.push([r * cs, r * sn, z]);
        }
        for n in normals {
            let m = unoct(oct(n));
            let t = turn(n, m.map(f64::from));
            assert!(t < 1e-4, "{n:?} came back as {m:?}, {t:e} rad off");
        }
    }

    #[test]
    fn quality_scales_with_size() {
        let p = Quality::Normal.params(2.0);
        assert_eq!(p.chord, 1e-3);
        assert_eq!(Quality::Coarse.params(2.0).chord, 2e-2);
        assert_eq!(Quality::Fine.params(2.0).chord, 2.5e-4);
        // Tiny bodies stop at ryukei's floor.
        assert_eq!(
            Quality::Fine.params(1e-9).chord,
            10.0 * ryukei::tol::LINEAR_RESOLUTION
        );
        assert!(Quality::Fine.params(1.0).angle < Quality::Coarse.params(1.0).angle);
        assert_eq!(Quality::parse("fine").unwrap(), Quality::Fine);
        assert_eq!(
            Quality::parse("ultra").unwrap_err().code,
            Code::InvalidParam
        );
    }

    #[test]
    fn meshes_are_cached_by_hash_and_quality() {
        let (f, b) = sphere("10 mm");
        let mut cache = Cache::default();
        let a = cache.get(&f, &b, Quality::Normal, usize::MAX);
        let again = cache.get(&f, &b, Quality::Normal, usize::MAX);
        assert!(Arc::ptr_eq(&a, &again));
        let fine = cache.get(&f, &b, Quality::Fine, usize::MAX);
        assert!(!Arc::ptr_eq(&a, &fine));
        let (n, nf) = (
            a.mesh.as_ref().unwrap().triangles.len(),
            fine.mesh.as_ref().unwrap().triangles.len(),
        );
        assert!(nf > n, "{nf} > {n}");
        // Coarse is visibly coarse: a fraction of fine's triangles.
        let coarse = cache.get(&f, &b, Quality::Coarse, usize::MAX);
        let nc = coarse.mesh.as_ref().unwrap().triangles.len();
        assert!(4 * nc <= n, "coarse {nc}, normal {n}");
        assert!(16 * nc <= nf, "coarse {nc}, fine {nf}");
        // Over budget, the least recently used goes; the newest stays.
        let (f2, b2) = sphere("20 mm");
        cache.get(&f2, &b2, Quality::Normal, 1);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn meshes_come_from_the_disk_cache() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Arc::new(crate::cache::Disk::open(dir.path(), [5; 32]));
        let (f, b) = sphere("10 mm");
        let mut first = Cache::with_disk(Some(Arc::clone(&disk)));
        let made = first.get(&f, &b, Quality::Normal, usize::MAX);
        assert_eq!(disk.stats().kinds[2].1, 1, "one mesh written");
        let mut second = Cache::with_disk(Some(Arc::clone(&disk)));
        let read = second.get(&f, &b, Quality::Normal, usize::MAX);
        assert_eq!(read.mesh.as_ref().unwrap(), made.mesh.as_ref().unwrap());
        assert_eq!(read.params, made.params);
        // Another quality is another entry; a cleared cache makes it again.
        second.get(&f, &b, Quality::Coarse, usize::MAX);
        assert_eq!(disk.stats().kinds[2].1, 2);
        disk.clear();
        let again = Cache::default().get(&f, &b, Quality::Normal, usize::MAX);
        assert_eq!(again.mesh.as_ref().unwrap(), made.mesh.as_ref().unwrap());
    }

    #[test]
    fn export_meshes_are_kept_by_their_parameters() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Arc::new(crate::cache::Disk::open(dir.path(), [6; 32]));
        let (_, b) = sphere("10 mm");
        let (_, other) = sphere("20 mm");
        let params = MeshParams::new(1e-5, 0.26);
        let mut cache = Cache::with_disk(Some(Arc::clone(&disk)));
        // One body twice, one other: two meshes made, the first shared.
        let m = cache.export_all(&[&b, &other, &b], &params, usize::MAX);
        assert!(Arc::ptr_eq(&m[0], &m[2]));
        assert!(!Arc::ptr_eq(&m[0], &m[1]));
        assert_eq!(m[0].params, params);
        assert_eq!(disk.stats().kinds[2].1, 2, "both written to disk");
        // The same parameters again: from memory.
        let again = cache.export_all(&[&b], &params, usize::MAX);
        assert!(Arc::ptr_eq(&again[0], &m[0]));
        assert_eq!(cache.len(), 2);
        // Another chord is another mesh, finer here.
        let fine = cache.export_all(&[&b], &MeshParams::new(2.5e-6, 0.26), usize::MAX);
        let count = |d: &DisplayMesh| d.mesh.as_ref().unwrap().triangles.len();
        assert!(count(&fine[0]) > count(&m[0]));
        // A fresh cache over the disk reads it back.
        let read = Cache::with_disk(Some(disk)).export_all(&[&b], &params, usize::MAX);
        assert_eq!(read[0].mesh.as_ref().unwrap(), m[0].mesh.as_ref().unwrap());
        // Past the budget, the refusal says how many triangles it would take.
        let small = MeshParams {
            max_triangles: 10,
            ..params
        };
        let e = cache.export_all(&[&b], &small, usize::MAX)[0]
            .mesh
            .clone()
            .unwrap_err();
        assert_eq!(e.code, Code::MeshFailed);
        assert!(e.details["triangles"].as_u64().unwrap() > 10, "{e:?}");
    }

    /// A panic in the mesher is that body's `mesh_failed` (#2972).
    #[test]
    fn a_mesher_that_panics_fails_its_body() {
        let (_, mut built) = sphere("5");
        built.hash = "panics-in-mesh".to_owned();
        let m = make_with(None, &built, Quality::Normal.params(1.0), &Job::default());
        let e = m.mesh.unwrap_err();
        assert_eq!(e.code, Code::MeshFailed);
        assert_eq!(e.details["kernel"], "a panic for the tests");
    }

    #[test]
    fn a_cancelled_mesh_is_never_kept() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let (_, built) = sphere("5");
        let job = Job::new("t", "p", "mesh.get", Arc::new(AtomicBool::new(true)));
        // `job.check()` would stop before meshing: call the maker itself.
        let m = make_with(None, &built, Quality::Normal.params(1.0), &job);
        assert_eq!(m.mesh.as_ref().unwrap_err().code, Code::Cancelled);
        let mut cache = Cache::default();
        let r = cache.export_all_for(&[&built], &Quality::Normal.params(1.0), usize::MAX, &job);
        assert!(r.is_err());
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn json_names_every_face_edge_and_vertex() {
        let f = Feature::Primitive(Primitive {
            align: None,
            ty: PrimitiveType::Cylinder,
            params: [
                ("radius".to_owned(), Quantity::parse("5", Unit::Mm).unwrap()),
                (
                    "height".to_owned(),
                    Quantity::parse("10", Unit::Mm).unwrap(),
                ),
            ]
            .into(),
            placement: Placement::identity(Unit::Mm),
            combine: crate::doc::solid::Combine::NEW,
        });
        let id = Id::parse("c", "feature").unwrap();
        let b = build_feature(&id, &id, &f).unwrap();
        let m = make_with(
            None,
            &b,
            Quality::Coarse.params(diagonal(&f, &b.body)),
            &Job::default(),
        );
        let v = to_json(&b.body, &m);
        assert_eq!(v["ok"], true);
        let c = b.body.counts();
        assert_eq!(v["faces"].as_array().unwrap().len(), c.faces);
        assert_eq!(v["edges"].as_array().unwrap().len(), c.edges);
        assert_eq!(v["vertices"].as_array().unwrap().len(), c.vertices);
        assert_eq!(v["faults"], json!([]));
        let corners = v["corners"].as_array().unwrap().len() as u64;
        let max = v["triangles"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t.as_array().unwrap().iter().map(|i| i.as_u64().unwrap()))
            .max()
            .unwrap();
        assert!(max < corners);
        assert_eq!(v["faces"][0]["name"].as_str().unwrap().len(), 32);
    }
}
