//! Picking: which face, edge or vertex, or sketch point or curve, is
//! under the mouse. Faces are hit by a ray cast against their triangles,
//! through a box tree of the occurrences drawn and then each one's mesh
//! in its own frame;
//! edges, vertices and sketch entities by their distance on screen, so a
//! thin edge can be picked without pixel-perfect aim. Within reach, a
//! vertex or sketch point wins over an edge or sketch curve, and those
//! over a face; nothing hidden behind a face is picked. In a compare, a
//! face the working files no longer have is picked in the ghost, where
//! nothing of the model is nearer. With section planes, nothing they cut
//! away is picked, and a cap picks nothing and hides what is behind it:
//! where the sight line enters what they keep inside a solid, by that
//! solid's own faces, as it is drawn (#2551). A sheet (ryucad 18)
//! has no inside: its back faces pick as its front, and are never a cap.

use crate::core::compare::Compare;
use crate::core::datums::Mark;
use crate::core::glass::Glass;
use crate::core::model::{BodyKey, Model, Pose};
use crate::core::nav::{Projector, Sight};
use crate::core::sketch::Drawing;
use ryucad::entity::{EntityKind, Target};
use ryucad::mesh::{WireBody, WireMesh, name_hex};
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

/// How close, in pixels, the mouse must be to an edge or vertex.
pub const EDGE_REACH: f64 = 5.0;
pub const VERTEX_REACH: f64 = 7.0;

/// What is under the mouse.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// The entity reference: `<part>/<feature>/<name>`, or
    /// `<part>/<sketch>/<entity>`.
    pub entity: String,
    pub kind: Target,
    pub part: String,
    pub feature: String,
    /// The point picked, in meters: where an orbit turns and a zoom aims.
    pub point: [f64; 3],
    /// The revision it was picked at: a face gone from the working files,
    /// picked in a compare's ghost. `None` for the working model.
    pub rev: Option<String>,
}

/// A body ready for picking: its mesh in its part's frame, where it is,
/// and the box around it there.
struct Body {
    key: BodyKey,
    /// The same key, for what a frame draws to share.
    shared: Arc<BodyKey>,
    mesh: Arc<WireBody>,
    /// The mesh the window fetched first ([`Model::fetch_level`]): a
    /// large view draws it far off.
    first: Arc<WireBody>,
    pose: Pose,
    /// Its mesh's own box, in its part's frame: [`Picker::repose`]
    /// places it again without reading the mesh (#1515).
    local: Aabb,
    lo: [f64; 3],
    hi: [f64; 3],
    /// A sheet's body: its back faces pick (ryucad 18).
    sheet: bool,
    /// Which tint its cut faces take.
    tint: u8,
    /// Its mesh's trees ([`MeshTrees`]), fetched the first time a ray
    /// or the pointer comes near it.
    trees: OnceLock<Option<Arc<MeshTree>>>,
}

/// A box by its least and greatest corners.
type Aabb = ([f64; 3], [f64; 3]);

/// The box around a mesh in its part's frame.
fn local_box(m: &WireMesh) -> Aabb {
    bounds((0..m.positions.len()).map(|i| at(m, i as u32))).unwrap_or(([0.0; 3], [0.0; 3]))
}

impl Body {
    /// `mesh` at `pose`, with the box around it.
    fn new(key: BodyKey, mesh: Arc<WireBody>, pose: Pose) -> Option<Body> {
        let local = local_box(mesh_of(&mesh)?);
        let first = Arc::clone(&mesh);
        Body::placed(key, mesh, first, pose, local)
    }

    /// [`Body::new`], its mesh's own box `local` worked out already: the
    /// occurrences of one body share it.
    fn placed(
        key: BodyKey,
        mesh: Arc<WireBody>,
        first: Arc<WireBody>,
        pose: Pose,
        (lo, hi): ([f64; 3], [f64; 3]),
    ) -> Option<Body> {
        mesh_of(&mesh)?;
        let local = (lo, hi);
        // The box around the local box's corners, where they are.
        let corners = (0..8)
            .map(|c| pose.apply([0, 1, 2].map(|k| if c >> k & 1 == 0 { lo[k] } else { hi[k] })));
        let (lo, hi) = bounds(corners).expect("eight corners");
        Some(Body {
            shared: Arc::new(key.clone()),
            key,
            mesh,
            first,
            pose,
            local,
            lo,
            hi,
            sheet: false,
            tint: 0,
            trees: OnceLock::new(),
        })
    }

    fn mesh(&self) -> &WireMesh {
        mesh_of(&self.mesh).expect("only meshed bodies")
    }

    /// Position `i` of the mesh, where the body is.
    fn at(&self, i: u32) -> [f64; 3] {
        self.pose.apply(at(self.mesh(), i))
    }

    /// Its mesh's trees, from `cache` or built into it; `None` past
    /// [`TREE_MAX`] triangles, which are scanned.
    fn tree(&self, cache: &MeshTrees) -> Option<&MeshTree> {
        self.trees.get_or_init(|| cache.of(&self.mesh)).as_deref()
    }
}

/// Where an entity is in the picker: a body's face, edge or vertex by its
/// index in the mesh, or a sketch's curve or point by its index in the
/// drawing.
#[derive(Clone, Copy, Debug)]
enum Slot {
    Body(usize, EntityKind, usize),
    /// A sketch's curves `j..j + n` of one entity: one, or a text's
    /// contours.
    Curve(usize, usize, usize),
    Dot(usize, usize),
    /// A datum, path or helix, by its place among the marks.
    Datum(usize),
}

/// A box tree over bodies: each node holds the box around its bodies,
/// split at the middle body along its box's longest side, down to a few
/// bodies a leaf. A ray visits only the bodies whose boxes it meets.
#[derive(Debug, Default)]
struct Tree {
    nodes: Vec<Node>,
}

#[derive(Debug)]
struct Node {
    lo: [f64; 3],
    hi: [f64; 3],
    /// The bodies of a leaf, or the two children of a split.
    kind: NodeKind,
}

#[derive(Debug)]
enum NodeKind {
    Leaf(Vec<usize>),
    Split(usize, usize),
}

/// Bodies per leaf at most.
const LEAF: usize = 4;

/// A node by where a ray enters it ([`Tree::nearest`]).
struct Ahead(f64, usize);

impl Ord for Ahead {
    fn cmp(&self, other: &Ahead) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

impl PartialOrd for Ahead {
    fn partial_cmp(&self, other: &Ahead) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ahead {
    fn eq(&self, other: &Ahead) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Ahead {}

impl Tree {
    /// The tree over boxes `boxes`, by their indices.
    fn new(boxes: &[([f64; 3], [f64; 3])]) -> Tree {
        let mut t = Tree::default();
        if !boxes.is_empty() {
            t.build(boxes, (0..boxes.len()).collect());
        }
        t
    }

    /// Adds the node over `ids`; returns its index.
    fn build(&mut self, boxes: &[([f64; 3], [f64; 3])], mut ids: Vec<usize>) -> usize {
        let (lo, hi) = bounds(ids.iter().flat_map(|&i| [boxes[i].0, boxes[i].1]))
            .expect("a node holds a body");
        let at = self.nodes.len();
        if ids.len() <= LEAF {
            self.nodes.push(Node {
                lo,
                hi,
                kind: NodeKind::Leaf(ids),
            });
            return at;
        }
        let axis = (0..3)
            .max_by(|a, b| (hi[*a] - lo[*a]).total_cmp(&(hi[*b] - lo[*b])))
            .expect("three axes");
        let mid = |i: &usize| boxes[*i].0[axis] + boxes[*i].1[axis];
        ids.sort_by(|a, b| mid(a).total_cmp(&mid(b)).then(a.cmp(b)));
        let right = ids.split_off(ids.len() / 2);
        self.nodes.push(Node {
            lo,
            hi,
            kind: NodeKind::Leaf(Vec::new()),
        });
        let l = self.build(boxes, ids);
        let r = self.build(boxes, right);
        self.nodes[at].kind = NodeKind::Split(l, r);
        at
    }

    /// The bodies whose boxes may be in view, in index order: a node's
    /// whole subtree left out when its box is out of view, and taken
    /// without judging its bodies when its box is all in view.
    /// Works every node's box out again from `boxes`, keeping the tree's
    /// shape: children come after their parent, so one pass from the
    /// end has every child's box before its parent's.
    fn refit(&mut self, boxes: &[([f64; 3], [f64; 3])]) {
        for n in (0..self.nodes.len()).rev() {
            let (lo, hi) = match &self.nodes[n].kind {
                NodeKind::Leaf(ids) => bounds(ids.iter().flat_map(|&i| [boxes[i].0, boxes[i].1])),
                NodeKind::Split(l, r) => {
                    let (l, r) = (&self.nodes[*l], &self.nodes[*r]);
                    bounds([l.lo, l.hi, r.lo, r.hi])
                }
            }
            .expect("a node holds a body");
            (self.nodes[n].lo, self.nodes[n].hi) = (lo, hi);
        }
    }

    fn seen(
        &self,
        boxes: impl Fn(usize) -> ([f64; 3], [f64; 3]),
        sight: impl Fn([f64; 3], [f64; 3]) -> Sight,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        // Nodes, and whether their boxes are known to be all in view.
        let mut stack = if self.nodes.is_empty() {
            vec![]
        } else {
            vec![(0, false)]
        };
        while let Some((n, all)) = stack.pop() {
            let node = &self.nodes[n];
            let all = all
                || match sight(node.lo, node.hi) {
                    Sight::Out => continue,
                    Sight::Partly => false,
                    Sight::In => true,
                };
            match &node.kind {
                NodeKind::Leaf(ids) if all => out.extend(ids),
                NodeKind::Leaf(ids) => out.extend(ids.iter().filter(|&&i| {
                    let (lo, hi) = boxes(i);
                    sight(lo, hi) != Sight::Out
                })),
                NodeKind::Split(l, r) => stack.extend([(*r, all), (*l, all)]),
            }
        }
        out.sort_unstable();
        out
    }

    /// The bodies of every leaf whose box the ray `o + t d` (`t >= 0`)
    /// meets, each once: every body whose own box it meets is among them.
    fn along(&self, o: [f64; 3], d: [f64; 3], mut visit: impl FnMut(usize)) {
        let mut stack = if self.nodes.is_empty() {
            vec![]
        } else {
            vec![0]
        };
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            if !ray_box(o, d, node.lo, node.hi) {
                continue;
            }
            match &node.kind {
                NodeKind::Leaf(ids) => ids.iter().for_each(|&i| visit(i)),
                NodeKind::Split(l, r) => stack.extend([*r, *l]),
            }
        }
    }

    /// The bodies of the leaves the ray `o + t d` (`t >= 0`) enters no
    /// further than `until`, nearest first (#2537): one at a time, not a
    /// child and all below it, since a ray at a corner, as those that say
    /// whether a corner shows are, runs along the seam of what touches
    /// there and may meet none of one side however deep. `until` is
    /// asked again as the walk goes, so what `visit` meets leaves out
    /// everything behind it: only bodies whose boxes begin past it are
    /// missed. The boxes are [`padded`], so one that begins where the
    /// nearest hit is is visited, however rounded.
    fn nearest(
        &self,
        o: [f64; 3],
        d: [f64; 3],
        until: impl Fn() -> f64,
        mut visit: impl FnMut(usize),
    ) {
        let enters = |n: usize| {
            BOXES.with(|c| c.set(c.get() + 1));
            let (lo, hi) = padded((self.nodes[n].lo, self.nodes[n].hi));
            ray_enters(o, d, lo, hi).map(|t| Reverse(Ahead(t, n)))
        };
        let mut open = BinaryHeap::new();
        if !self.nodes.is_empty() {
            open.extend(enters(0));
        }
        while let Some(Reverse(Ahead(t, n))) = open.pop() {
            if t > until() {
                break;
            }
            match &self.nodes[n].kind {
                NodeKind::Leaf(ids) => ids.iter().for_each(|&i| visit(i)),
                NodeKind::Split(l, r) => open.extend(enters(*l).into_iter().chain(enters(*r))),
            }
        }
    }

    /// The bodies of every leaf whose box `enter` takes, in index order.
    fn within(&self, enter: impl Fn(Aabb) -> bool) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = if self.nodes.is_empty() {
            vec![]
        } else {
            vec![0]
        };
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            BOXES.with(|c| c.set(c.get() + 1));
            if !enter((node.lo, node.hi)) {
                continue;
            }
            match &node.kind {
                NodeKind::Leaf(ids) => out.extend(ids),
                NodeKind::Split(l, r) => stack.extend([*r, *l]),
            }
        }
        out.sort_unstable();
        out
    }
}

/// A box tree over one mesh's items (triangles, edge segments or
/// vertices) in the mesh's own frame (#1506): each node holds the box
/// around its items, split at the middle item along its box's longest
/// side, down to [`ITEMS_LEAF`] items a leaf. A node's first child is
/// the next node; `right` is its second, and 0 for a leaf (the root is
/// never a second child).
#[derive(Debug, Default)]
struct Items {
    nodes: Vec<ItemNode>,
    /// The items in leaf order: a leaf holds `order[start..start + len]`.
    order: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
struct ItemNode {
    lo: [f64; 3],
    hi: [f64; 3],
    start: u32,
    len: u32,
    right: u32,
}

/// Items per leaf at most.
const ITEMS_LEAF: usize = 8;

impl Items {
    /// The tree over `boxes`, by their indices.
    fn new(boxes: &[Aabb]) -> Items {
        let mut t = Items {
            nodes: Vec::with_capacity(boxes.len() / ITEMS_LEAF * 2 + 1),
            order: (0..boxes.len() as u32).collect(),
        };
        if !boxes.is_empty() {
            t.build(boxes, 0, boxes.len());
        }
        t
    }

    fn build(&mut self, boxes: &[Aabb], start: usize, end: usize) {
        let (lo, hi) = bounds(
            self.order[start..end]
                .iter()
                .flat_map(|&i| [boxes[i as usize].0, boxes[i as usize].1]),
        )
        .expect("a node holds an item");
        let at = self.nodes.len();
        self.nodes.push(ItemNode {
            lo,
            hi,
            start: start as u32,
            len: (end - start) as u32,
            right: 0,
        });
        if end - start <= ITEMS_LEAF {
            return;
        }
        let axis = (0..3)
            .max_by(|a, b| (hi[*a] - lo[*a]).total_cmp(&(hi[*b] - lo[*b])))
            .expect("three axes");
        let mid = |i: &u32| boxes[*i as usize].0[axis] + boxes[*i as usize].1[axis];
        let half = (end - start) / 2;
        self.order[start..end]
            .select_nth_unstable_by(half, |a, b| mid(a).total_cmp(&mid(b)).then(a.cmp(b)));
        self.build(boxes, start, start + half);
        let right = self.nodes.len() as u32;
        self.build(boxes, start + half, end);
        self.nodes[at].right = right;
    }

    /// Every item of every leaf `enter` takes, a node's subtree left out
    /// when `enter` refuses its box. `enter` is asked again as the walk
    /// goes, so it may tighten (a ray's nearest hit so far).
    fn visit(&self, mut enter: impl FnMut([f64; 3], [f64; 3]) -> bool, mut each: impl FnMut(u32)) {
        let mut stack: Vec<u32> = if self.nodes.is_empty() {
            vec![]
        } else {
            vec![0]
        };
        while let Some(n) = stack.pop() {
            let node = self.nodes[n as usize];
            if !enter(node.lo, node.hi) {
                continue;
            }
            if node.right == 0 {
                let (a, b) = (node.start as usize, (node.start + node.len) as usize);
                self.order[a..b].iter().for_each(|&i| each(i));
            } else {
                stack.extend([node.right, n + 1]);
            }
        }
    }
}

/// A mesh's trees, in its own frame: its triangles (each with its face),
/// its edges' segments and its vertices.
#[derive(Debug)]
pub struct MeshTree {
    triangles: Items,
    /// Each triangle's face, [`NO_FACE`] for one in none.
    face_of: Vec<u32>,
    segments: Items,
    /// Each segment's edge and its first point's place in the edge.
    segment_of: Vec<(u32, u32)>,
    vertices: Items,
}

const NO_FACE: u32 = u32::MAX;

/// Meshes past this many triangles build no tree and are scanned, as
/// before (design 1384: past any the app has seen).
pub const TREE_MAX: usize = 1 << 24;

/// A box grown by a hair: so a ray's slab test never misses what its
/// triangle test would hit by rounding.
fn padded((lo, hi): Aabb) -> Aabb {
    let r = (0..3).fold(1.0f64, |r, k| r.max(lo[k].abs()).max(hi[k].abs()));
    let e = r * 1e-9;
    (lo.map(|x| x - e), hi.map(|x| x + e))
}

impl MeshTree {
    /// `m`'s trees, or `None` past [`TREE_MAX`] triangles.
    pub fn new(m: &WireMesh) -> Option<MeshTree> {
        if m.triangles.len() > TREE_MAX {
            return None;
        }
        let mut face_of = vec![NO_FACE; m.triangles.len()];
        for (j, f) in m.faces.iter().enumerate() {
            for t in &mut face_of[f.triangles.0 as usize..f.triangles.1 as usize] {
                *t = j as u32;
            }
        }
        let boxes: Vec<Aabb> = m
            .triangles
            .iter()
            .map(|t| padded(bounds(t.map(|c| at(m, m.corners[c as usize].0))).expect("three")))
            .collect();
        let triangles = Items::new(&boxes);
        let mut segment_of = Vec::new();
        let mut boxes = Vec::new();
        for (e, (_, ps)) in m.edges.iter().enumerate() {
            for (s, w) in ps.windows(2).enumerate() {
                segment_of.push((e as u32, s as u32));
                boxes.push(padded(bounds([at(m, w[0]), at(m, w[1])]).expect("two")));
            }
        }
        let segments = Items::new(&boxes);
        let boxes: Vec<Aabb> = m
            .vertices
            .iter()
            .map(|(_, i)| padded((at(m, *i), at(m, *i))))
            .collect();
        let vertices = Items::new(&boxes);
        Some(MeshTree {
            triangles,
            face_of,
            segments,
            segment_of,
            vertices,
        })
    }
}

/// Every mesh's trees, kept across pickers (design 1384, #1506): built
/// on a thread of their own as the meshes come (#2474), or by the first
/// ray or pointer that comes near a mesh whose tree isn't there yet.
/// Shared by its occurrences, and dropped when nothing else holds the
/// mesh ([`MeshTrees::prune`]). Keyed by the mesh itself, which the entry
/// holds, so a key is never another mesh's.
#[derive(Clone, Default)]
pub struct MeshTrees(Arc<Mutex<KeptTrees>>);

/// A mesh's trees, or their place: `None` in it past [`TREE_MAX`].
type TreeCell = Arc<OnceLock<Option<Arc<MeshTree>>>>;

#[derive(Default)]
struct KeptTrees {
    /// Each mesh's trees by its address, with the mesh.
    of: HashMap<usize, (Arc<WireBody>, TreeCell)>,
    /// To the thread that builds them ahead, which ends with this.
    ahead: Option<Sender<(Weak<WireBody>, TreeCell)>>,
    /// How many it was sent and isn't done with.
    waiting: Arc<AtomicUsize>,
}

/// `mesh`'s trees in `cell`, built by this thread unless they are there
/// or another is building them, which it then waits for.
fn grown(mesh: &WireBody, cell: &OnceLock<Option<Arc<MeshTree>>>) -> Option<Arc<MeshTree>> {
    cell.get_or_init(|| {
        TREES.with(|n| n.set(n.get() + 1));
        mesh_of(mesh).and_then(MeshTree::new).map(Arc::new)
    })
    .clone()
}

impl MeshTrees {
    fn kept(&self) -> MutexGuard<'_, KeptTrees> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `mesh`'s trees, built now if they aren't kept. The others can be
    /// asked for meanwhile.
    fn of(&self, mesh: &Arc<WireBody>) -> Option<Arc<MeshTree>> {
        let cell = {
            let mut kept = self.kept();
            let entry = (kept.of)
                .entry(Arc::as_ptr(mesh) as usize)
                .or_insert_with(|| (Arc::clone(mesh), TreeCell::default()));
            Arc::clone(&entry.1)
        };
        grown(mesh, &cell)
    }

    /// Has the trees of every mesh in `meshes` it doesn't keep built on
    /// their own thread, once each, and doesn't wait: what a new picker
    /// asks for its bodies, so that neither the frame a mesh comes in nor,
    /// a moment later, a hover builds them. One thread, since the window
    /// and the daemon want the others while a model loads.
    fn build<'a>(&self, meshes: impl Iterator<Item = &'a Arc<WireBody>>) {
        let mut kept = self.kept();
        for m in meshes {
            let key = Arc::as_ptr(m) as usize;
            if kept.of.contains_key(&key) {
                continue;
            }
            let cell = TreeCell::default();
            let job = (Arc::downgrade(m), Arc::clone(&cell));
            kept.of.insert(key, (Arc::clone(m), cell));
            let waiting = Arc::clone(&kept.waiting);
            waiting.fetch_add(1, Ordering::Relaxed);
            let ahead = (kept.ahead).get_or_insert_with(|| tree_thread(Arc::clone(&waiting)));
            // With no thread to be had, picks build what they need.
            if ahead.send(job).is_err() {
                waiting.fetch_sub(1, Ordering::Release);
            }
        }
    }

    /// Drops the trees of meshes nothing but this holds any more. One
    /// being built at that moment stays until the next time.
    pub fn prune(&self) {
        self.kept().of.retain(|_, (m, _)| Arc::strong_count(m) > 1);
    }

    /// How many meshes it keeps trees for.
    pub fn len(&self) -> usize {
        self.kept().of.len()
    }

    /// How many meshes the thread that builds ahead isn't done with.
    pub fn waiting(&self) -> usize {
        self.kept().waiting.load(Ordering::Acquire)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A thread that builds the trees it is sent until nothing can send any:
/// a mesh gone meanwhile is passed over. Each is taken off `waiting` once
/// it is done with, its mesh let go.
fn tree_thread(waiting: Arc<AtomicUsize>) -> Sender<(Weak<WireBody>, TreeCell)> {
    let (send, jobs) = channel::<(Weak<WireBody>, TreeCell)>();
    let work = move || {
        for (mesh, cell) in jobs {
            if cell.get().is_none()
                && let Some(m) = mesh.upgrade()
            {
                grown(&m, &cell);
            }
            waiting.fetch_sub(1, Ordering::Release);
        }
    };
    let _ = std::thread::Builder::new()
        .name("pick-trees".into())
        .spawn(work);
    send
}

/// How many candidates, nearest first, the hover tries for visibility
/// (design 1384, #1514): past them, the face under the pointer.
pub const VISIBLE_TRIES: usize = 32;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// [`Picker::pick_with`]s run on this thread.
    static PICKS: Cell<u64> = const { Cell::new(0) };
    /// Meshes' trees this thread has built (#2466).
    static TREES: Cell<u64> = const { Cell::new(0) };
    /// Triangles tested by `face_along` on this thread (#1514's count).
    static TRIANGLE_TESTS: Cell<u64> = const { Cell::new(0) };
    /// Boxes of bodies, and of the tree over them, that picks on this
    /// thread have looked at (#2537).
    static BOXES: Cell<u64> = const { Cell::new(0) };
}

/// How many picks the hover (or anything) has run on this thread: what
/// the window tests and the frame bar count (a pointer at rest picks
/// nothing).
pub fn picks() -> u64 {
    PICKS.with(Cell::get)
}

/// How many meshes' trees this thread has built: the window's builds none
/// but those a ray or the pointer needs before they are ready (#2474).
pub fn trees_built() -> u64 {
    TREES.with(Cell::get)
}

/// How many triangles rays have been tested against on this thread.
pub fn triangle_tests() -> u64 {
    TRIANGLE_TESTS.with(Cell::get)
}

/// How many boxes, of bodies and of the tree over them, picks on this
/// thread have looked at: a few hundred, however many bodies there are.
pub fn boxes_looked_at() -> u64 {
    BOXES.with(Cell::get)
}

/// The model's meshes and sketches prepared for picking. Rebuild it when
/// the model's generation changes.
pub struct Picker {
    pub generation: u64,
    /// The [`Model::poses`] its bodies are placed at.
    pub poses: u64,
    /// This picker, apart from every other: made new on every build and
    /// on every [`Picker::refresh`] that takes a mesh, so the hover's
    /// cached pick can name what it was picked in.
    id: u64,
    /// The meshes' trees, shared with the pickers before and after it
    /// ([`Picker::with_trees`]).
    trees: MeshTrees,
    /// How much of [`Model::reindexed`] it has taken.
    reindexed: usize,
    bodies: Vec<Body>,
    /// A box tree over `bodies`.
    tree: Tree,
    sketches: Vec<(BodyKey, Arc<Drawing>)>,
    /// Each body's place in `bodies`, by key: a body's entities are found
    /// in its own mesh ([`Picker::slot`]), since naming every entity of
    /// 100,000 occurrences took seconds.
    by_key: HashMap<BodyKey, usize>,
    /// Every sketch entity's reference, and where it is.
    index: HashMap<String, Slot>,
    /// A compare's ghosts, each with the indices of its faces the working
    /// files no longer have: only those are picked.
    ghosts: Vec<(Body, Vec<usize>)>,
    /// The revision the ghosts are of.
    ghost_rev: Option<String>,
    /// The window's section planes.
    cut: Vec<ryucad::section::Plane>,
    /// The datums, paths and helices drawn ([`Picker::with_datums`]).
    marks: Vec<Mark>,
    /// Which bodies are drawn see-through ([`Picker::set_glass`]).
    glass: Arc<Glass>,
}

/// Whose entities a pick takes.
#[derive(Clone, Copy)]
enum Among {
    Every,
    /// None of the see-through bodies'.
    Solid,
    /// One body's alone, by its place among the picker's.
    Body(usize),
}

/// How far behind the front part's wall one inside begins, at least, as a
/// share of the front part's size: parts closer than this are stacked (a
/// washer under a bolt's head), not one inside the other.
const INSIDE_GAP: f64 = 0.005;

/// How large a part inside another is at most, as a share of the other's
/// size: twins turned differently have boxes a little apart.
const INSIDE_SIZE: f64 = 0.85;

/// A body in view ([`Picker::seen`]): its key, the mesh picking reads
/// and the one fetched first, where it is and the box around it there.
pub struct Seen<'a> {
    pub key: &'a Arc<BodyKey>,
    pub mesh: &'a Arc<WireBody>,
    pub first: &'a Arc<WireBody>,
    pub pose: Pose,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    /// A sheet's body, drawn two-sided (ryucad 18).
    pub sheet: bool,
    /// Which tint its cut faces take.
    pub tint: u8,
}

/// Where an entity is drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// A face: its body and index among the mesh's faces.
    Face(BodyKey, usize),
    /// An edge's or sketch curve's polyline.
    Edge(Vec<[f64; 3]>),
    /// A vertex or sketch point.
    Vertex([f64; 3]),
}

/// A mesh's points in its own frame, in meters.
pub fn mesh_points(b: &WireBody) -> Vec<[f64; 3]> {
    mesh_of(b).map_or_else(Vec::new, |m| {
        (0..m.positions.len()).map(|i| at(m, i as u32)).collect()
    })
}

fn mesh_of(b: &WireBody) -> Option<&WireMesh> {
    b.mesh.as_ref().ok()
}

fn at(m: &WireMesh, i: u32) -> [f64; 3] {
    let p = m.positions[i as usize];
    [0, 1, 2].map(|k| m.origin[k] + f64::from(p[k]))
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The viewport's pixel `q` in normalized device coordinates.
fn to_ndc(q: [f64; 2], size: [f64; 2]) -> [f64; 2] {
    [2.0 * q[0] / size[0] - 1.0, 1.0 - 2.0 * q[1] / size[1]]
}

/// Where the ray `o + t d` meets the triangle, as `t` (Möller-Trumbore).
fn ray_triangle(o: [f64; 3], d: [f64; 3], t: [[f64; 3]; 3]) -> Option<f64> {
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-30 {
        return None;
    }
    let s = sub(o, t[0]);
    let u = dot(s, p) / det;
    let q = cross(s, e1);
    let v = dot(d, q) / det;
    if !(0.0..=1.0).contains(&u) || v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(dot(e2, q) / det).filter(|t| *t >= 0.0)
}

/// How near a section plane a face lies in it, in metres, as it is drawn.
const IN_PLANE: f64 = 1e-7;

/// Whether `plane` cuts away a solid's face at `p`, its normal `n` there:
/// one lying in the plane goes with its solid, however rounded.
fn face_gone(plane: &ryucad::section::Plane, p: [f64; 3], n: impl Fn() -> [f64; 3]) -> bool {
    let far = plane.distance(p);
    if far.abs() > IN_PLANE {
        return far > 0.0;
    }
    let n = n();
    let along = dot(n, plane.normal);
    // A wall that only ends at the plane doesn't lie in it.
    if along.abs() < 0.9999 * dot(n, n).sqrt() {
        return far > 0.0;
    }
    along < 0.0
}

/// A ray that counts what it goes through: past an edge or a corner that
/// triangles share it meets one of them, or as many each way.
struct Along {
    o: [f64; 3],
    d: [f64; 3],
    /// The axis it runs along most, and the others, right-handed.
    axes: [usize; 3],
}

impl Along {
    fn new(o: [f64; 3], d: [f64; 3]) -> Along {
        let z = (0..3).fold(0, |a, k| if d[k].abs() > d[a].abs() { k } else { a });
        let axes = [(z + 1) % 3, (z + 2) % 3, z];
        Along { o, d, axes }
    }

    /// Where the ray meets the triangle, and whether at its back. Both are
    /// flattened along the ray, a corner to the same point in every
    /// triangle that has it; an edge crosses the flat axis by its ends'
    /// signs, on one side of the ray, so the same edge the other way round
    /// says the opposite, however rounded.
    fn meets(&self, tri: [[f64; 3]; 3]) -> Option<(f64, bool)> {
        let ([x, y, z], d) = (self.axes, self.d);
        let from = tri.map(|p| sub(p, self.o));
        let flat = from.map(|p| [p[x] - p[z] * (d[x] / d[z]), p[y] - p[z] * (d[y] / d[z])]);
        let mut round = 0;
        for k in 0..3 {
            let (a, b) = (flat[k], flat[(k + 1) % 3]);
            let side = a[0] * b[1] - a[1] * b[0];
            match (a[1] > 0.0, b[1] > 0.0) {
                (false, true) if side > 0.0 => round += 1,
                (true, false) if side < 0.0 => round -= 1,
                _ => {}
            }
        }
        if round == 0 {
            return None;
        }
        // Edge-on, the plane may say anything: no further than its corners.
        let n = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]));
        let reach = from.map(|p| dot(p, d));
        let least = reach.into_iter().fold(f64::INFINITY, f64::min);
        let most = reach.into_iter().fold(f64::NEG_INFINITY, f64::max);
        let t = dot(from[0], n) / dot(d, n);
        let t = if t.is_nan() {
            least
        } else {
            t.clamp(least, most)
        };
        Some((t, (round > 0) == (d[z] > 0.0))).filter(|(t, _)| *t >= 0.0)
    }
}

/// Whether the ray meets the box (slab test).
fn ray_box(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> bool {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for k in 0..3 {
        if d[k] == 0.0 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return false;
            }
            continue;
        }
        let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    t0 <= t1 && t1 >= 0.0
}

/// Where a ray `o + t d` first enters a box, if it meets it (`t >= 0`).
fn ray_enters(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> Option<f64> {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for k in 0..3 {
        if d[k] == 0.0 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t0 <= t1 && t1 >= 0.0).then_some(t0.max(0.0))
}

/// The distance from `p` to the segment `a`..`b` on screen, and how far
/// along it the nearest point is.
fn to_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> (f64, f64) {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let s = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0)
    };
    let q = [a[0] + ab[0] * s - p[0], a[1] + ab[1] * s - p[1]];
    ((q[0] * q[0] + q[1] * q[1]).sqrt(), s)
}

/// A candidate point or curve: its point, and what it is.
struct Near {
    point: [f64; 3],
    entity: String,
    key: BodyKey,
    kind: Target,
}

/// A candidate not named yet: how far from the mouse on screen, its point,
/// where that is on screen, and its place in the picker: the body, sketch
/// or datum, counted on in that order, and which of its vertices or edges.
struct Found {
    px: f64,
    point: [f64; 3],
    at: [f64; 2],
    of: (usize, usize),
}

impl Found {
    /// By how far from the mouse, among equals in the picker's order.
    fn cmp(&self, other: &Found) -> std::cmp::Ordering {
        (self.px.total_cmp(&other.px)).then(self.of.cmp(&other.of))
    }
}

/// What [`Picker::found`] holds: at least the nearest `most` so far, and how
/// far from the mouse a candidate may still be to be one of those.
struct Founds {
    kept: Vec<Found>,
    reach: f64,
    most: usize,
}

impl Founds {
    fn take(&mut self, f: Found) {
        self.kept.push(f);
        // Cut once it holds twice as many, so each costs little.
        if self.kept.len() / 2 >= self.most {
            self.cut();
        }
    }

    /// Lets go all but the nearest `most`, and closes the reach to the last
    /// of them: one as far may still come before it.
    fn cut(&mut self) {
        if self.kept.len() <= self.most {
            return;
        }
        self.kept.select_nth_unstable_by(self.most - 1, Found::cmp);
        self.kept.truncate(self.most);
        self.reach = self.kept[self.most - 1].px;
    }
}

/// Points or curves within reach, each with where on screen it is
/// nearest the mouse.
type Candidates = Vec<(Near, [f64; 2])>;

impl Near {
    fn hit(self, rev: Option<String>) -> Hit {
        // A datum, path or helix is its feature: `<part>/<feature>`.
        let entity = match self.kind {
            Target::Datum(_) => format!("{}/{}", self.key.0, self.key.1),
            _ => format!("{}/{}/{}", self.key.0, self.key.1, self.entity),
        };
        Hit {
            entity,
            kind: self.kind,
            part: self.key.0,
            feature: self.key.1,
            point: self.point,
            rev,
        }
    }
}

/// Which kinds a click picks (design 199, Viewport: the selection
/// filter): window state, all on but `bodies` at first. Picking keeps its
/// order (vertex over edge over face) among the kinds allowed. With
/// `bodies` on, a click picks whatever is under it for its body: the
/// window chooses that solid or occurrence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    pub faces: bool,
    pub edges: bool,
    pub vertices: bool,
    pub sketches: bool,
    pub bodies: bool,
    /// Datums, paths and helices.
    pub datums: bool,
}

impl Default for Filter {
    fn default() -> Filter {
        Filter {
            faces: true,
            edges: true,
            vertices: true,
            sketches: true,
            bodies: false,
            datums: true,
        }
    }
}

impl Filter {
    /// Faces alone: what the Markup tool's pen on faces draws on.
    pub fn faces() -> Filter {
        Filter {
            faces: true,
            edges: false,
            vertices: false,
            sketches: false,
            bodies: false,
            datums: false,
        }
    }

    /// What a mate's connector is picked on: faces, edges and vertices.
    pub fn connectors() -> Filter {
        Filter {
            faces: true,
            edges: true,
            vertices: true,
            sketches: false,
            bodies: false,
            datums: false,
        }
    }

    /// What a pick looks for: every kind when whole bodies are picked.
    fn effective(self) -> Filter {
        if self.bodies {
            Filter {
                bodies: true,
                ..Filter::default()
            }
        } else {
            self
        }
    }

    /// Whether a hit of `kind` may be picked.
    pub fn allows(self, kind: Target) -> bool {
        let f = self.effective();
        match kind {
            Target::Body(EntityKind::Face) => f.faces,
            Target::Body(EntityKind::Edge) => f.edges,
            Target::Body(EntityKind::Vertex) => f.vertices,
            Target::Sketch(_) => f.sketches,
            Target::Datum(_) => f.datums,
            _ => true,
        }
    }
}

/// The box around `points`, if there are any.
fn bounds(points: impl IntoIterator<Item = [f64; 3]>) -> Option<([f64; 3], [f64; 3])> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo[0] <= hi[0]).then_some((lo, hi))
}

/// A body drawn: its mesh, where it is, and its box there (which may be a
/// little larger than its points').
#[derive(Clone, Copy)]
pub struct Drawn<'a> {
    pub mesh: &'a Arc<WireBody>,
    pub pose: Pose,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

impl Picker {
    /// The model's meshes and sketches.
    pub fn new(model: &Model) -> Picker {
        Picker::of(model, true)
    }

    /// The model's meshes, and its sketches if `sketches` (they are
    /// drawn).
    pub fn of(model: &Model, sketches: bool) -> Picker {
        Picker::of_bodies(model, model.drawn(), sketches)
    }

    /// What the window hides of the parts it shows, to pick what is
    /// hidden under the mouse (Shift+Tab shows it again).
    pub fn of_hidden(model: &Model) -> Picker {
        Picker::of_bodies(model, model.hidden_drawn(), false)
    }

    fn of_bodies<'a>(
        model: &'a Model,
        drawn: impl Iterator<Item = (&'a BodyKey, &'a Arc<WireBody>, Pose)>,
        sketches: bool,
    ) -> Picker {
        // Each mesh's own box once, however many occurrences share it.
        let mut boxes: HashMap<*const WireBody, ([f64; 3], [f64; 3])> = HashMap::new();
        let bodies: Vec<Body> = drawn
            .filter_map(|(key, b, pose)| {
                let local = match boxes.get(&Arc::as_ptr(b)) {
                    Some(l) => *l,
                    None => {
                        let l = local_box(mesh_of(b)?);
                        boxes.insert(Arc::as_ptr(b), l);
                        l
                    }
                };
                let first = model.mesh_of(key).unwrap_or(b);
                let mut body =
                    Body::placed(key.clone(), Arc::clone(b), Arc::clone(first), pose, local)?;
                body.sheet = model.is_sheet(key);
                body.tint = model.tint(key);
                Some(body)
            })
            .collect();
        drop(boxes);
        let sketches: Vec<(BodyKey, Arc<Drawing>)> = if sketches {
            model
                .drawn_sketches()
                .map(|(k, d)| (k.clone(), Arc::clone(d)))
                .collect()
        } else {
            Vec::new()
        };
        let by_key = bodies
            .iter()
            .enumerate()
            .map(|(i, b)| (b.key.clone(), i))
            .collect();
        let mut index = HashMap::new();
        for (i, (key, d)) in sketches.iter().enumerate() {
            let named = |e: &str| format!("{}/{}/{e}", key.0, key.1);
            for (j, c) in d.curves.iter().enumerate() {
                // A text's contours lie side by side: one slot holds them.
                match index.get_mut(&named(&c.entity)) {
                    Some(Slot::Curve(si, s, n)) if *si == i && *s + *n == j => *n += 1,
                    _ => {
                        index.insert(named(&c.entity), Slot::Curve(i, j, 1));
                    }
                }
            }
            for (j, p) in d.dots.iter().enumerate() {
                index.insert(named(&p.entity), Slot::Dot(i, j));
            }
        }
        let boxes: Vec<([f64; 3], [f64; 3])> = bodies.iter().map(|b| (b.lo, b.hi)).collect();
        Picker {
            generation: model.generation,
            poses: model.poses,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            trees: MeshTrees::default(),
            reindexed: model.reindexed.len(),
            tree: Tree::new(&boxes),
            bodies,
            sketches,
            by_key,
            index,
            ghosts: Vec::new(),
            ghost_rev: None,
            cut: Vec::new(),
            marks: Vec::new(),
            glass: Arc::default(),
        }
    }

    /// Which bodies are see-through from now on (design 1838). Out of
    /// X-ray, a pick takes what is behind them first; in X-ray, where all
    /// is glass, what is inside them ([`Picker::inside`]). Neither hides a pin or a
    /// label ([`Picker::hidden`]), nor has a section's cap.
    pub fn set_glass(&mut self, glass: &Arc<Glass>) {
        if Arc::ptr_eq(&self.glass, glass) {
            return;
        }
        if self.glass != *glass {
            self.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        }
        self.glass = Arc::clone(glass);
    }

    /// Whether `model` has moved past what it was made from: its
    /// generation, or meshes at the display quality it hasn't taken
    /// ([`Picker::refresh`] takes those).
    pub fn stale(&self, model: &Model) -> bool {
        self.generation != model.generation || self.reindexed > model.reindexed.len()
    }

    /// Takes the meshes at the display quality that came since it was
    /// made or last refreshed ([`Model::reindexed`]): each body showing
    /// one picks in it from now on, its box is worked out again, and the
    /// box tree refitted in one pass. The bodies, their order and the
    /// tree's shape stay, so it is what a new picker would pick but for
    /// the tree's splits, which only order the search (#237: a new picker
    /// at 100,000 occurrences took 135 ms inside a frame).
    pub fn refresh(&mut self, model: &Model) {
        let Some(fresh) = model.reindexed.get(self.reindexed..) else {
            return;
        };
        self.reindexed = model.reindexed.len();
        if fresh.is_empty() {
            return;
        }
        let fresh: std::collections::HashSet<&str> = fresh.iter().map(String::as_str).collect();
        let mut boxes: HashMap<*const WireBody, Option<Aabb>> = HashMap::new();
        let mut taken = Vec::new();
        for b in &mut self.bodies {
            if !fresh.contains(b.first.hash.as_str()) {
                continue;
            }
            let mesh = model.indexed(&b.first);
            if Arc::ptr_eq(mesh, &b.mesh) {
                continue;
            }
            let Some(local) = *boxes
                .entry(Arc::as_ptr(mesh))
                .or_insert_with(|| mesh_of(mesh).map(local_box))
            else {
                continue;
            };
            let Some(placed) = Body::placed(
                b.key.clone(),
                Arc::clone(mesh),
                Arc::clone(&b.first),
                b.pose,
                local,
            ) else {
                continue;
            };
            (b.mesh, b.local, b.lo, b.hi) = (placed.mesh, placed.local, placed.lo, placed.hi);
            taken.push(Arc::clone(&b.mesh));
            b.trees = OnceLock::new();
        }
        if !taken.is_empty() {
            self.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            // The meshes it let go, and their trees, go now rather than
            // at the next picker.
            self.trees.prune();
            self.trees.build(taken.iter());
            let boxes: Vec<([f64; 3], [f64; 3])> =
                self.bodies.iter().map(|b| (b.lo, b.hi)).collect();
            self.tree.refit(&boxes);
        }
    }

    /// Places every body where `model` now puts it, from the boxes it
    /// holds, and refits its tree over bodies (the tree keeps its shape;
    /// a picker built again for new content builds a new one): what a
    /// playing motion or an explode moves (#1515). Reads no mesh. Datums
    /// are laid out again when `datums`, since their size follows the
    /// model's box. Debug builds check it against a fresh picker.
    pub fn repose(&mut self, model: &Model, datums: bool) {
        for b in &mut self.bodies {
            let pose = model.pose(&b.key);
            if pose == b.pose {
                continue;
            }
            let (lo, hi) = b.local;
            let corners = (0..8).map(|c| {
                pose.apply([0, 1, 2].map(|k| if c >> k & 1 == 0 { lo[k] } else { hi[k] }))
            });
            (b.lo, b.hi) = bounds(corners).expect("eight corners");
            b.pose = pose;
        }
        let boxes: Vec<Aabb> = self.bodies.iter().map(|b| (b.lo, b.hi)).collect();
        self.tree.refit(&boxes);
        if datums {
            self.index.retain(|_, s| !matches!(s, Slot::Datum(_)));
            self.marks = crate::core::datums::marks(model, self.bounds());
            for (i, m) in self.marks.iter().enumerate() {
                self.index.insert(m.reference.clone(), Slot::Datum(i));
            }
        }
        self.poses = model.poses;
        self.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if cfg!(debug_assertions) {
            let fresh = Picker::of(model, false);
            let mine: Vec<_> = self
                .bodies
                .iter()
                .map(|b| (&b.key, b.pose, b.lo, b.hi))
                .collect();
            let theirs: Vec<_> = fresh
                .bodies
                .iter()
                .map(|b| (&b.key, b.pose, b.lo, b.hi))
                .collect();
            assert_eq!(mine, theirs, "a re-posed picker differs from a fresh one");
        }
    }

    /// The same, every body scanned as before the trees: what tests
    /// compare the trees against.
    #[cfg(test)]
    fn scanning(self) -> Picker {
        for b in &self.bodies {
            b.trees.set(None).expect("no tree fetched yet");
        }
        self
    }

    /// This picker's id: another picker, or this one after a
    /// [`Picker::refresh`] took a mesh, has another.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The same, finding its meshes' trees in `trees`, which builds the
    /// ones it lacks on a thread of its own ([`MeshTrees::build`]): the
    /// window's, which outlive its pickers.
    pub fn with_trees(mut self, trees: &MeshTrees) -> Picker {
        self.trees = trees.clone();
        self.trees.build(self.bodies.iter().map(|b| &b.mesh));
        self
    }

    /// Its meshes' trees.
    pub fn trees(&self) -> &MeshTrees {
        &self.trees
    }

    /// The same, with the datums, paths and helices `model` draws when
    /// `on` (`display.datums`), sized to the box of its bodies and
    /// sketches ([`crate::core::datums::marks`]).
    pub fn with_datums(mut self, model: &Model, on: bool) -> Picker {
        if on {
            self.marks = crate::core::datums::marks(model, self.bounds());
            for (i, m) in self.marks.iter().enumerate() {
                self.index.insert(m.reference.clone(), Slot::Datum(i));
            }
        }
        self
    }

    /// The datums, paths and helices drawn, as [`Picker::with_datums`]
    /// laid them out: what the scene draws.
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// The same, cutting away what `planes` cut away.
    pub fn with_sections(mut self, planes: &[ryucad::section::Plane]) -> Picker {
        self.cut = planes.to_vec();
        self
    }

    /// Whether the planes cut `p` away.
    fn cut_away(&self, p: [f64; 3]) -> bool {
        !ryucad::section::Plane::keeps(&self.cut, p)
    }

    /// The same, with a compare's ghosts: the faces they have that the
    /// working files don't can be picked.
    pub fn with_compare(mut self, compare: Option<&Compare>) -> Picker {
        let Some(c) = compare else { return self };
        for (key, b) in &c.ghosts {
            let Some(m) = mesh_of(b) else { continue };
            let gone: Vec<usize> = (0..m.faces.len())
                .filter(|i| c.is_gone(key, &name_hex(&m.faces[*i].name)))
                .collect();
            if gone.is_empty() {
                continue;
            }
            let body = Body::new(key.clone(), Arc::clone(b), c.ghost_pose(key)).expect("meshed");
            self.ghosts.push((body, gone));
        }
        self.ghost_rev = Some(c.rev.clone());
        self
    }

    /// The nearest ghost face along the ray `o + t d`, of those that can
    /// be picked: its `t`, name and body.
    fn ghost_along(&self, o: [f64; 3], d: [f64; 3]) -> Option<(f64, String, BodyKey)> {
        let mut face: Option<(f64, String, BodyKey)> = None;
        for (b, gone) in &self.ghosts {
            if !ray_box(o, d, b.lo, b.hi) {
                continue;
            }
            let m = b.mesh();
            for f in gone.iter().map(|i| &m.faces[*i]) {
                for t in &m.triangles[f.triangles.0 as usize..f.triangles.1 as usize] {
                    let tri = t.map(|c| b.at(m.corners[c as usize].0));
                    if let Some(t) = ray_triangle(o, d, tri)
                        && face.as_ref().is_none_or(|(best, ..)| t < *best)
                        && !self.cut_away([0, 1, 2].map(|k| o[k] + d[k] * t))
                    {
                        face = Some((t, name_hex(&f.name), b.key.clone()));
                    }
                }
            }
        }
        face
    }

    /// The points that show where a slot is: a face's corners, an edge's
    /// or curve's polyline, a vertex or point.
    fn slot_points(&self, slot: Slot) -> Vec<[f64; 3]> {
        match slot {
            Slot::Body(i, kind, j) => {
                let b = &self.bodies[i];
                let m = b.mesh();
                match kind {
                    EntityKind::Face => {
                        let f = &m.faces[j];
                        m.corners[f.corners.0 as usize..f.corners.1 as usize]
                            .iter()
                            .map(|c| b.at(c.0))
                            .collect()
                    }
                    EntityKind::Edge => m.edges[j].1.iter().map(|p| b.at(*p)).collect(),
                    EntityKind::Vertex => vec![b.at(m.vertices[j].1)],
                }
            }
            Slot::Curve(i, j, n) => self.sketches[i].1.curves[j..j + n]
                .iter()
                .flat_map(|c| c.points.iter().copied())
                .collect(),
            Slot::Dot(i, j) => vec![self.sketches[i].1.dots[j].at],
            Slot::Datum(i) => self.marks[i].points().collect(),
        }
    }

    /// Where `reference` is: a sketch entity by its reference, else a
    /// body's face, edge or vertex, found by name in the mesh of the body
    /// the rest of the reference names (`<part>/<solid>/<name>`, or an
    /// occurrence's `<asm>/<path>/<solid>/<name>`).
    fn slot(&self, reference: &str) -> Option<Slot> {
        if let Some(s) = self.index.get(reference) {
            return Some(*s);
        }
        let (key, name) = reference.rsplit_once('/')?;
        let (part, solid) = key.split_once('/')?;
        if name.len() != 32 {
            return None;
        }
        let name = u128::from_str_radix(name, 16).ok()?.to_be_bytes();
        let i = *self.by_key.get(&(part.to_owned(), solid.to_owned()))?;
        let m = self.bodies[i].mesh();
        let found = |kind, j: Option<usize>| j.map(|j| Slot::Body(i, kind, j));
        found(
            EntityKind::Face,
            m.faces.iter().position(|f| f.name == name),
        )
        .or_else(|| {
            found(
                EntityKind::Edge,
                m.edges.iter().position(|(n, _)| *n == name),
            )
        })
        .or_else(|| {
            found(
                EntityKind::Vertex,
                m.vertices.iter().position(|(n, _)| *n == name),
            )
        })
    }

    /// Where the entity `reference` is drawn, if it is in the meshes or
    /// the sketches.
    pub fn place(&self, reference: &str) -> Option<Place> {
        let slot = self.slot(reference)?;
        Some(match slot {
            Slot::Body(i, EntityKind::Face, j) => Place::Face(self.bodies[i].key.clone(), j),
            Slot::Body(_, EntityKind::Edge, _) => Place::Edge(self.slot_points(slot)),
            // A text's first contour: [`Picker::places`] gives them all.
            Slot::Curve(i, j, _) => Place::Edge(self.sketches[i].1.curves[j].points.clone()),
            Slot::Body(_, EntityKind::Vertex, _) | Slot::Dot(..) => {
                Place::Vertex(self.slot_points(slot)[0])
            }
            // A point datum is its point; a plane its outline, an axis, a
            // path or a helix its line.
            Slot::Datum(i) => match (&self.marks[i].dot, self.marks[i].lines.first()) {
                (Some(q), _) => Place::Vertex(*q),
                (None, Some((points, _))) => Place::Edge(points.clone()),
                (None, None) => return None,
            },
        })
    }

    /// Every place the entity `reference` is drawn: each contour of a
    /// sketch text, else what [`Picker::place`] gives.
    pub fn places(&self, reference: &str) -> Vec<Place> {
        match self.slot(reference) {
            Some(Slot::Curve(i, j, n)) => self.sketches[i].1.curves[j..j + n]
                .iter()
                .map(|c| Place::Edge(c.points.clone()))
                .collect(),
            _ => self.place(reference).into_iter().collect(),
        }
    }

    /// The points of the given entities, those in the meshes and
    /// sketches: what a camera frames.
    pub fn points_of(&self, references: &[String]) -> Vec<[f64; 3]> {
        references
            .iter()
            .filter_map(|r| self.slot(r))
            .flat_map(|s| self.slot_points(s))
            .collect()
    }

    /// One body's mesh, as picking reads it, and where it is, found by
    /// its key (#1505).
    pub fn body_mesh(&self, key: &BodyKey) -> Option<(&Arc<WireBody>, Pose)> {
        self.by_key
            .get(key)
            .map(|i| (&self.bodies[*i].mesh, self.bodies[*i].pose))
    }

    /// Every body's mesh, as picking reads it, and where it is, in the
    /// model's order: what framing takes of each body (#1505), without
    /// asking the model again for 4,500 poses and meshes.
    pub fn body_meshes(&self) -> impl Iterator<Item = (&Arc<WireBody>, Pose)> {
        self.bodies.iter().map(|b| (&b.mesh, b.pose))
    }

    /// How many bodies [`Picker::drawn`] gives.
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    /// Whether it holds no body.
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// The `i`th of [`Picker::body_meshes`], with its box where it is.
    pub fn drawn(&self, i: usize) -> Drawn<'_> {
        let b = &self.bodies[i];
        Drawn {
            mesh: &b.mesh,
            pose: b.pose,
            lo: b.lo,
            hi: b.hi,
        }
    }

    /// The mesh points of one body, or the points of one sketch, or of
    /// them all.
    pub fn points(&self, body: Option<&BodyKey>) -> Vec<[f64; 3]> {
        let mut out = Vec::new();
        for b in self
            .bodies
            .iter()
            .filter(|b| body.is_none_or(|k| &b.key == k))
        {
            out.extend((0..b.mesh().positions.len()).map(|i| b.at(i as u32)));
        }
        for (_, d) in self
            .sketches
            .iter()
            .filter(|(k, _)| body.is_none_or(|b| k == b))
        {
            out.extend(d.points());
        }
        out
    }

    /// The box around the given entities, those in the meshes and
    /// sketches.
    pub fn bounds_of(&self, references: &[String]) -> Option<([f64; 3], [f64; 3])> {
        bounds(self.points_of(references))
    }

    /// What `reference` is, if it is in the meshes or the sketches.
    pub fn kind(&self, reference: &str) -> Option<Target> {
        Some(match self.slot(reference)? {
            Slot::Body(_, k, _) => Target::Body(k),
            Slot::Curve(i, j, _) => Target::Sketch(self.sketches[i].1.curves[j].ty),
            Slot::Dot(..) => Target::Sketch("point"),
            Slot::Datum(i) => Target::Datum(self.marks[i].kind),
        })
    }

    /// The faces of a body, by index: to paint it whole.
    pub fn faces(&self, key: &BodyKey) -> usize {
        self.by_key
            .get(key)
            .map_or(0, |i| self.bodies[*i].mesh().faces.len())
    }

    /// The box around one body, or one sketch.
    pub fn body_bounds(&self, key: &BodyKey) -> Option<([f64; 3], [f64; 3])> {
        match self.by_key.get(key).map(|i| &self.bodies[*i]) {
            Some(b) => Some((b.lo, b.hi)),
            None => bounds(self.points(Some(key))),
        }
    }

    /// Every body whose box `sees` keeps, culled through the box tree, in
    /// the order the model draws them: what levels of detail choose from,
    /// each with what they need, so a frame of 100,000 occurrences looks
    /// nothing up.
    pub fn seen(&self, sight: impl Fn([f64; 3], [f64; 3]) -> Sight) -> Vec<Seen<'_>> {
        self.tree
            .seen(|i| (self.bodies[i].lo, self.bodies[i].hi), sight)
            .into_iter()
            .map(|i| {
                let b = &self.bodies[i];
                Seen {
                    key: &b.shared,
                    mesh: &b.mesh,
                    first: &b.first,
                    pose: b.pose,
                    lo: b.lo,
                    hi: b.hi,
                    sheet: b.sheet,
                    tint: b.tint,
                }
            })
            .collect()
    }

    /// The box around every body and sketch, if there is any.
    pub fn bounds(&self) -> Option<([f64; 3], [f64; 3])> {
        let corners = self.bodies.iter().flat_map(|b| [b.lo, b.hi]);
        let sketched = self.sketches.iter().flat_map(|(_, d)| d.points());
        bounds(corners.chain(sketched))
    }

    /// Every body a face of which is under the pixel `px` of a viewport
    /// `size` pixels big, in body order: what Shift+Tab shows again.
    pub fn bodies_under(&self, pr: &Projector, size: [f64; 2], px: [f64; 2]) -> Vec<BodyKey> {
        let ndc = [2.0 * px[0] / size[0] - 1.0, 1.0 - 2.0 * px[1] / size[1]];
        let (o, d) = pr.ray(ndc);
        let mut hit = Vec::new();
        self.tree.along(o, d, |i| {
            let b = &self.bodies[i];
            let (o, d) = (b.pose.unapply(o), b.pose.unturn(d));
            let m = b.mesh();
            let any = m.triangles.iter().any(|t| {
                let tri = t.map(|c| at(m, m.corners[c as usize].0));
                ray_triangle(o, d, tri).is_some()
            });
            if any {
                hit.push(i);
            }
        });
        hit.sort_unstable();
        hit.into_iter()
            .map(|i| self.bodies[i].key.clone())
            .collect()
    }

    /// How far along the ray `o + t d` it enters what the section planes
    /// keep: `None` where it starts there or never does, or another plane
    /// has cut away where it would.
    fn entry(&self, o: [f64; 3], d: [f64; 3]) -> Option<f64> {
        let mut enters: Option<f64> = None;
        for p in &self.cut {
            let from = p.distance(o);
            if from > 0.0 {
                let to = -dot(p.normal, d);
                if to <= 0.0 {
                    return None;
                }
                enters = Some(enters.unwrap_or(0.0).max(from / to));
            }
        }
        let e = [0, 1, 2].map(|k| o[k] + d[k] * enters.unwrap_or(0.0));
        let kept = |p: &ryucad::section::Plane| p.distance(o) > 0.0 || p.distance(e) <= 0.0;
        enters.filter(|_| self.cut.iter().all(kept))
    }

    /// The cap along the ray `o + t d`: its `t` and body. Each solid is
    /// judged by its own faces, as it is drawn (`ui::scene`, #2538): where
    /// the ray meets more of its backs than its fronts past where it
    /// enters what is kept, it enters inside that solid. Which face is
    /// nearest can't say: a shaft's back and the bore it fills are as far.
    fn cap_along(&self, o: [f64; 3], d: [f64; 3], among: Among) -> Option<(f64, usize)> {
        let t = self.entry(o, d)?;
        let e = [0, 1, 2].map(|k| o[k] + d[k] * t);
        let mut cap: Option<usize> = None;
        self.tree.along(o, d, |i| {
            let b = &self.bodies[i];
            // It is inside a solid only inside its box. A sheet has no
            // inside, glass is cut with no cap, and a body with a face that
            // has no mesh bounds nothing.
            let within = (0..3).all(|k| b.lo[k] - IN_PLANE <= e[k] && e[k] <= b.hi[k] + IN_PLANE);
            let m = b.mesh();
            if within
                && cap.is_none_or(|c| i < c)
                && self.is_among(among, i)
                && !b.sheet
                && !self.glass.is(&b.key)
                && m.faults.is_empty()
                && self.solid_there(b, o, d) > 0
            {
                cap = Some(i);
            }
        });
        cap.map(|i| (t, i))
    }

    /// The backs of `b`'s faces the ray meets past where it enters what is
    /// kept, less their fronts.
    fn solid_there(&self, b: &Body, o: [f64; 3], d: [f64; 3]) -> i32 {
        let m = b.mesh();
        let (lo, ld) = (b.pose.unapply(o), b.pose.unturn(d));
        let along = Along::new(lo, ld);
        // The planes the ray starts on the cut side of: the others cut
        // away only what is past where it leaves, which still counts.
        let enters: Vec<_> = self.cut.iter().filter(|p| p.distance(o) > 0.0).collect();
        let (mut count, mut tested) = (0, 0u64);
        let mut test = |k: usize| {
            tested += 1;
            let tri = m.triangles[k].map(|c| at(m, m.corners[c as usize].0));
            let Some((t, back)) = along.meets(tri) else {
                return;
            };
            let p = [0, 1, 2].map(|k| o[k] + d[k] * t);
            let n = || b.pose.turn(cross(sub(tri[1], tri[0]), sub(tri[2], tri[0])));
            if !enters.iter().any(|plane| face_gone(plane, p, n)) {
                count += if back { 1 } else { -1 };
            }
        };
        match b.tree(&self.trees) {
            Some(tree) => tree.triangles.visit(
                |a, b| ray_enters(lo, ld, a, b).is_some(),
                |k| {
                    if tree.face_of[k as usize] != NO_FACE {
                        test(k as usize);
                    }
                },
            ),
            None => {
                for f in &m.faces {
                    (f.triangles.0 as usize..f.triangles.1 as usize).for_each(&mut test);
                }
            }
        }
        TRIANGLE_TESTS.with(|c| c.set(c.get() + tested));
        count
    }

    /// The nearest face along the ray `o + t d` that the section planes
    /// keep: its `t`, name and body, and whether the ray meets its front.
    /// A cap is none of them: its `t`, no name and its body
    /// ([`Picker::cap_along`]), as is a back face nearest. The bodies are
    /// met from the front, those behind the nearest hit left out
    /// ([`Tree::nearest`]). Each body is hit
    /// in its own frame, the ray taken there: a rigid move keeps `t`. Within a body, its
    /// mesh's triangle tree ([`MeshTree`]) visits only the triangles
    /// whose boxes the ray meets before the nearest hit so far. Among
    /// equal `t`, the first body, face and triangle win, as a scan in
    /// that order would choose: the trees' order mustn't. The bodies not
    /// `among` aren't there.
    fn face_along(
        &self,
        o: [f64; 3],
        d: [f64; 3],
        among: Among,
    ) -> Option<(f64, String, BodyKey, bool)> {
        if let Some((t, i)) = self.cap_along(o, d, among) {
            return Some((t, String::new(), self.bodies[i].key.clone(), false));
        }
        // The nearest: t, body, face, triangle, front.
        let mut face: Option<(f64, usize, usize, usize, bool)> = None;
        let nearest = Cell::new(f64::INFINITY);
        let mut tested = 0u64;
        let visit = |i: usize| {
            let b = &self.bodies[i];
            BOXES.with(|c| c.set(c.get() + 1));
            // One that begins behind the nearest hit has none nearer.
            let (lo, hi) = padded((b.lo, b.hi));
            if !ray_box(o, d, b.lo, b.hi)
                || ray_enters(o, d, lo, hi).is_none_or(|t| t > nearest.get())
                || !self.is_among(among, i)
            {
                return;
            }
            // A sheet has no inside, and glass is cut with no cap: their
            // backs are no caps.
            let uncapped = b.sheet || self.glass.is(&b.key);
            let (wo, wd) = (o, d);
            let (o, d) = (b.pose.unapply(o), b.pose.unturn(d));
            let seam = Along::new(o, d);
            let m = b.mesh();
            let mut test = |j: usize, k: usize| {
                tested += 1;
                let tri = m.triangles[k].map(|c| at(m, m.corners[c as usize].0));
                // On the very edge of two, rounding may miss both.
                let met = || seam.meets(tri).map(|(t, _)| t);
                let Some(t) = ray_triangle(o, d, tri).or_else(met) else {
                    return;
                };
                let nearer = face.as_ref().is_none_or(|(best, bi, bj, bk, _)| {
                    t < *best || (t == *best && (i, j, k) < (*bi, *bj, *bk))
                });
                // Counterclockwise from outside: its normal points out,
                // against a ray that meets its front.
                let n = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]));
                let p = [0, 1, 2].map(|k| wo[k] + wd[k] * t);
                let gone = |s| match uncapped {
                    true => ryucad::section::Plane::distance(s, p) > 0.0,
                    false => face_gone(s, p, || b.pose.turn(n)),
                };
                if nearer && !self.cut.iter().any(gone) {
                    let front = dot(n, d) < 0.0 || uncapped;
                    face = Some((t, i, j, k, front));
                    nearest.set(t);
                }
            };
            match b.tree(&self.trees) {
                Some(tree) => tree.triangles.visit(
                    |lo, hi| ray_enters(o, d, lo, hi).is_some_and(|t| t <= nearest.get()),
                    |k| {
                        let j = tree.face_of[k as usize];
                        if j != NO_FACE {
                            test(j as usize, k as usize);
                        }
                    },
                ),
                None => {
                    for (j, f) in m.faces.iter().enumerate() {
                        for k in f.triangles.0 as usize..f.triangles.1 as usize {
                            test(j, k);
                        }
                    }
                }
            }
        };
        match among {
            Among::Body(i) => [i].into_iter().for_each(visit),
            _ => self.tree.nearest(o, d, || nearest.get(), visit),
        }
        TRIANGLE_TESTS.with(|c| c.set(c.get() + tested));
        face.map(|(t, i, j, _, front)| {
            let b = &self.bodies[i];
            (t, name_hex(&b.mesh().faces[j].name), b.key.clone(), front)
        })
    }

    /// How far on screen the mouse at `px` is at least from anything in the
    /// box `lo`, `hi` (in the frame `pose` places, if any): from the box
    /// around its corners, projected, less a hair for rounding. Nothing for
    /// a box partly behind the eye.
    fn box_gap(
        (lo, hi): Aabb,
        pose: Option<&Pose>,
        screen: impl Fn([f64; 3]) -> Option<[f64; 2]>,
        px: [f64; 2],
    ) -> f64 {
        let mut slo = [f64::INFINITY; 2];
        let mut shi = [f64::NEG_INFINITY; 2];
        for c in 0..8 {
            let p = [0, 1, 2].map(|k| if c >> k & 1 == 0 { lo[k] } else { hi[k] });
            let p = pose.map_or(p, |pose| pose.apply(p));
            let Some(s) = screen(p) else {
                return 0.0;
            };
            for k in 0..2 {
                slo[k] = slo[k].min(s[k]);
                shi[k] = shi[k].max(s[k]);
            }
        }
        let [x, y] = [0, 1].map(|k| (slo[k] - px[k]).max(px[k] - shi[k]).max(0.0));
        ((x * x + y * y).sqrt() - 1e-6).max(0.0)
    }

    /// Whether a face hides `p` from the eye (or it is behind the eye):
    /// judged along its own sight line, as picking judges points. What is
    /// see-through hides nothing.
    pub fn hidden(&self, pr: &Projector, p: [f64; 3]) -> bool {
        let Some(n) = pr.ndc(p) else {
            return true;
        };
        let (o, d) = pr.ray(n);
        let (_, _, forward) = pr.camera.basis();
        let depth = |q: [f64; 3]| dot(sub(q, pr.camera.eye), forward);
        self.face_along(o, d, Among::Solid).is_some_and(|(t, ..)| {
            let f = depth([0, 1, 2].map(|k| o[k] + d[k] * t));
            depth(p) > f + 1e-3 * f.abs().max(pr.camera.distance())
        })
    }

    /// The nearest datum plane's square the ray from `o` along `d` meets,
    /// where nothing cuts it away.
    fn plane_along(&self, o: [f64; 3], d: [f64; 3]) -> Option<Near> {
        let mut best: Option<(f64, &Mark)> = None;
        for m in &self.marks {
            let Some(c) = m.square else {
                continue;
            };
            for tri in [[c[0], c[1], c[2]], [c[0], c[2], c[3]]] {
                if let Some(t) = ray_triangle(o, d, tri)
                    && best.is_none_or(|(b, _)| t < b)
                    && !self.cut_away([0, 1, 2].map(|k| o[k] + d[k] * t))
                {
                    best = Some((t, m));
                }
            }
        }
        let (t, m) = best?;
        Some(Near {
            point: [0, 1, 2].map(|k| o[k] + d[k] * t),
            entity: String::new(),
            key: (m.part.clone(), m.feature.clone()),
            kind: Target::Datum(m.kind),
        })
    }

    /// What is under the pixel `px` of a viewport `size` pixels big.
    pub fn pick(&self, pr: &Projector, size: [f64; 2], px: [f64; 2]) -> Option<Hit> {
        self.pick_with(pr, size, px, Filter::default())
    }

    /// The points and curves within reach of `px` that `filter` allows,
    /// each with where on screen it is nearest the mouse: vertices and
    /// sketch points, then edges and sketch curves. Visible or not; of the
    /// bodies, only those `among`, in the picker's order.
    fn near(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
        among: Among,
    ) -> (Candidates, Candidates) {
        let of = |curves| {
            let mut found = self.found(pr, size, px, filter, among, curves, usize::MAX);
            found.kept.sort_by_key(|f| f.of);
            self.named(found, curves)
        };
        (of(false), of(true))
    }

    /// The first `most` of [`Picker::near`]'s points, or of its curves, by
    /// how far from the mouse they are, among equals in its order: what it
    /// would give sorted and cut short. Once it holds so many, nothing
    /// further than the last of them is looked at (#2537): along a dense
    /// assembly thousands of edges lie within reach, each behind another,
    /// and only the nearest [`VISIBLE_TRIES`] are ever tried.
    fn nearest_of(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
        among: Among,
        curves: bool,
    ) -> Candidates {
        let mut found = self.found(pr, size, px, filter, among, curves, VISIBLE_TRIES);
        found.cut();
        found.kept.sort_by(Found::cmp);
        self.named(found, curves)
    }

    /// What was `found`, in its order, by its name.
    fn named(&self, found: Founds, curves: bool) -> Candidates {
        let (bodies, sketches) = (self.bodies.len(), self.sketches.len());
        let name = |(i, j): (usize, usize)| {
            if i < bodies {
                let b = &self.bodies[i];
                let (name, kind) = if curves {
                    (&b.mesh().edges[j].0, EntityKind::Edge)
                } else {
                    (&b.mesh().vertices[j].0, EntityKind::Vertex)
                };
                return (name_hex(name), b.key.clone(), Target::Body(kind));
            }
            if i < bodies + sketches {
                let (key, d) = &self.sketches[i - bodies];
                let (entity, kind) = if curves {
                    (&d.curves[j].entity, Target::Sketch(d.curves[j].ty))
                } else {
                    (&d.dots[j].entity, Target::Sketch("point"))
                };
                return (entity.clone(), key.clone(), kind);
            }
            let m = &self.marks[i - bodies - sketches];
            let key = (m.part.clone(), m.feature.clone());
            (String::new(), key, Target::Datum(m.kind))
        };
        (found.kept.into_iter())
            .map(|f| {
                let (entity, key, kind) = name(f.of);
                let n = Near {
                    point: f.point,
                    entity,
                    key,
                    kind,
                };
                (n, f.at)
            })
            .collect()
    }

    /// The points within reach of `px`, or the curves, of [`Picker::near`]:
    /// at least the nearest `most` of them.
    #[allow(clippy::too_many_arguments)]
    fn found(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
        among: Among,
        curves: bool,
        most: usize,
    ) -> Founds {
        let mut found = Founds {
            kept: Vec::new(),
            reach: if curves { EDGE_REACH } else { VERTEX_REACH },
            most,
        };
        let view = pr.cull();
        let screen = |p: [f64; 3]| {
            view.ndc(p)
                .map(|n| [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]])
        };
        let (_, _, forward) = pr.camera.basis();
        let depth = |p: [f64; 3]| dot(sub(p, pr.camera.eye), forward);
        // A point within reach of the mouse.
        let point_near = |p: [f64; 3], of: (usize, usize), reach: f64| {
            if self.cut_away(p) {
                return None;
            }
            let at = screen(p)?;
            let (dx, dy) = (at[0] - px[0], at[1] - px[1]);
            let px = (dx * dx + dy * dy).sqrt();
            let point = p;
            (px <= reach).then_some(Found { px, point, at, of })
        };
        // A segment `a`..`c` within reach of the mouse: how far, the
        // point along it under that pixel, and where on screen.
        let segment_near = |a: [f64; 3], c: [f64; 3], of: (usize, usize), reach: f64| {
            let (Some(sa), Some(sc)) = (screen(a), screen(c)) else {
                return None;
            };
            let (dist, s) = to_segment(px, sa, sc);
            if dist > reach {
                return None;
            }
            // The point along the curve under that pixel. In
            // perspective, a fraction across the screen is not the
            // same fraction along the curve: weigh by depth.
            let t = match pr.camera.projection {
                ryucad::view::Projection::Perspective { .. } => {
                    let (za, zc) = (depth(a), depth(c));
                    s * za / (s * za + (1.0 - s) * zc)
                }
                ryucad::view::Projection::Orthographic { .. } => s,
            };
            let point = [0, 1, 2].map(|k| a[k] + (c[k] - a[k]) * t);
            if self.cut_away(point) {
                return None;
            }
            let at = [sa[0] + (sc[0] - sa[0]) * s, sa[1] + (sc[1] - sa[1]) * s];
            let px = dist;
            Some(Found { px, point, at, of })
        };
        // A polyline's nearest segment within reach of the mouse: the
        // first of the nearest.
        let curve_near = |ps: &[[f64; 3]], of: (usize, usize), reach: f64| {
            let mut best: Option<Found> = None;
            for w in ps.windows(2) {
                if let Some(n) = segment_near(w[0], w[1], of, reach)
                    && best.as_ref().is_none_or(|b| n.px < b.px)
                {
                    best = Some(n);
                }
            }
            best
        };
        // Only the tree's nodes whose boxes come within reach (#2537): what
        // is in a box shows within what the box does. The nearest boxes
        // first, so that the reach soon closes in.
        let first = found.reach;
        let gap = |b: Aabb, pose: Option<&Pose>| Picker::box_gap(b, pose, screen, px);
        let wanted = if curves {
            filter.edges
        } else {
            filter.vertices
        };
        let mut bodies: Vec<(f64, usize)> = match among {
            _ if !wanted => Vec::new(),
            Among::Body(i) => vec![(0.0, i)],
            _ => (self
                .tree
                .within(|b| gap(padded(b), None) <= first)
                .into_iter())
            .filter(|i| self.is_among(among, *i))
            .map(|i| {
                BOXES.with(|c| c.set(c.get() + 1));
                (gap((self.bodies[i].lo, self.bodies[i].hi), None), i)
            })
            .collect(),
        };
        bodies.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (away, i) in bodies {
            if away > found.reach {
                break;
            }
            let b = &self.bodies[i];
            let m = b.mesh();
            let tree = b.tree(&self.trees);
            if !curves {
                let point = |v: usize, reach| point_near(b.at(m.vertices[v].1), (i, v), reach);
                match tree {
                    Some(t) => {
                        let all = Cell::new(found.reach);
                        t.vertices.visit(
                            |lo, hi| gap((lo, hi), Some(&b.pose)) <= all.get(),
                            |v| {
                                if let Some(f) = point(v as usize, found.reach) {
                                    found.take(f);
                                    all.set(found.reach);
                                }
                            },
                        );
                    }
                    None => (0..m.vertices.len()).for_each(|v| {
                        if let Some(f) = point(v, found.reach) {
                            found.take(f);
                        }
                    }),
                }
                continue;
            }
            match tree {
                Some(t) => {
                    // Each edge's nearest segment, the first of equals.
                    let mut best: Vec<(u32, Found)> = Vec::new();
                    t.segments.visit(
                        |lo, hi| gap((lo, hi), Some(&b.pose)) <= found.reach,
                        |s| {
                            let (e, k) = t.segment_of[s as usize];
                            let ps = &m.edges[e as usize].1;
                            let (a, c) = (ps[k as usize], ps[k as usize + 1]);
                            let of = (i, e as usize);
                            if let Some(n) = segment_near(b.at(a), b.at(c), of, found.reach) {
                                best.push((k, n));
                            }
                        },
                    );
                    best.sort_by(|x, y| {
                        (x.1.of.cmp(&y.1.of))
                            .then(x.1.px.total_cmp(&y.1.px))
                            .then(x.0.cmp(&y.0))
                    });
                    best.dedup_by_key(|x| x.1.of);
                    best.into_iter().for_each(|(_, f)| found.take(f));
                }
                None => {
                    for (e, (_, ps)) in m.edges.iter().enumerate() {
                        let ps: Vec<[f64; 3]> = ps.iter().map(|p| b.at(*p)).collect();
                        if let Some(f) = curve_near(&ps, (i, e), found.reach) {
                            found.take(f);
                        }
                    }
                }
            }
        }
        if filter.sketches {
            for (i, (_, d)) in self.sketches.iter().enumerate() {
                let i = self.bodies.len() + i;
                if curves {
                    for (j, c) in d.curves.iter().enumerate() {
                        let f = curve_near(&c.points, (i, j), found.reach);
                        f.into_iter().for_each(|f| found.take(f));
                    }
                } else {
                    for (j, p) in d.dots.iter().enumerate() {
                        let f = point_near(p.at, (i, j), found.reach);
                        f.into_iter().for_each(|f| found.take(f));
                    }
                }
            }
        }
        // A point datum as a vertex, every datum's, path's and helix's
        // lines (a plane's outline) as edges.
        if filter.datums {
            for (i, m) in self.marks.iter().enumerate() {
                let i = self.bodies.len() + self.sketches.len() + i;
                match m.dot {
                    Some(q) if !curves => {
                        let f = point_near(q, (i, 0), found.reach);
                        f.into_iter().for_each(|f| found.take(f));
                    }
                    None if curves => {
                        for (j, (ps, _)) in m.lines.iter().enumerate() {
                            let f = curve_near(ps, (i, j), found.reach);
                            f.into_iter().for_each(|f| found.take(f));
                        }
                    }
                    _ => {}
                }
            }
        }
        found
    }

    /// What is under `px` among the kinds `filter` allows: within reach,
    /// a vertex or sketch point wins over an edge or sketch curve, and
    /// those over a face; nothing hidden behind a face is picked, whatever
    /// the filter lets through (faces always hide). With `bodies` on,
    /// every kind is picked, for its body. What is behind a body made
    /// see-through comes before it, and in X-ray what is inside another
    /// ([`Picker::set_glass`]).
    pub fn pick_with(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
    ) -> Option<Hit> {
        PICKS.with(|c| c.set(c.get() + 1));
        self.pick_check(pr, size, px, filter)
    }

    /// [`Picker::pick_with`], not counted in [`picks`]: what the hover's
    /// cache checks itself against in debug builds.
    pub fn pick_check(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
    ) -> Option<Hit> {
        let first = if self.glass.all {
            let (o, d) = pr.ray(to_ndc(px, size));
            let along = self.along(o, d);
            // The front one is what a pick of everything takes, with an
            // edge of another beside it.
            (self.inside(&along, o, d))
                .filter(|i| *i != along[0].0)
                .map(Among::Body)
        } else {
            self.glass.any().then_some(Among::Solid)
        };
        first
            .and_then(|among| self.pick_among(pr, size, px, filter, among))
            .or_else(|| self.pick_among(pr, size, px, filter, Among::Every))
    }

    /// Whether it picks from `body`: one hidden or gone it doesn't.
    pub fn has(&self, body: &BodyKey) -> bool {
        self.by_key.contains_key(body)
    }

    /// What a pick takes of `body` alone, as if no other were there: a
    /// click again where the last one was ([`Picker::under`]).
    pub fn pick_body(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
        body: &BodyKey,
    ) -> Option<Hit> {
        let i = *self.by_key.get(body)?;
        self.pick_among(pr, size, px, filter, Among::Body(i))
    }

    /// The bodies under `px`, in the order clicking again there takes
    /// them in X-ray: the one a pick takes, those behind it, then from
    /// the front.
    pub fn under(&self, pr: &Projector, size: [f64; 2], px: [f64; 2]) -> Vec<BodyKey> {
        let (o, d) = pr.ray(to_ndc(px, size));
        let mut along = self.along(o, d);
        if let Some(i) = self.inside(&along, o, d) {
            let at = along.iter().position(|a| a.0 == i).expect("one of them");
            along.rotate_left(at);
        }
        (along.iter())
            .map(|a| self.bodies[a.0].key.clone())
            .collect()
    }

    /// Whether the body `i` is `among`.
    fn is_among(&self, among: Among, i: usize) -> bool {
        match among {
            Among::Every => true,
            Among::Solid => !self.glass.is(&self.bodies[i].key),
            Among::Body(one) => i == one,
        }
    }

    /// Every `t` where the ray `o + t d` crosses body `i`, in no order.
    fn crossings(&self, i: usize, o: [f64; 3], d: [f64; 3], mut each: impl FnMut(f64)) {
        let b = &self.bodies[i];
        let (lo, ld) = (b.pose.unapply(o), b.pose.unturn(d));
        let m = b.mesh();
        let mut tested = 0u64;
        let mut test = |k: usize| {
            tested += 1;
            let tri = m.triangles[k].map(|c| at(m, m.corners[c as usize].0));
            if let Some(t) = ray_triangle(lo, ld, tri)
                && !self.cut_away([0, 1, 2].map(|k| o[k] + d[k] * t))
            {
                each(t);
            }
        };
        match b.tree(&self.trees) {
            Some(tree) => (tree.triangles).visit(
                |a, b| ray_box(lo, ld, a, b),
                |k| {
                    if tree.face_of[k as usize] != NO_FACE {
                        test(k as usize);
                    }
                },
            ),
            None => (0..m.triangles.len()).for_each(test),
        }
        TRIANGLE_TESTS.with(|c| c.set(c.get() + tested));
    }

    /// The bodies the ray `o + t d` crosses, with the first and last `t`
    /// of each: nearest first, among equals in the picker's order.
    fn along(&self, o: [f64; 3], d: [f64; 3]) -> Vec<(usize, f64, f64)> {
        let mut out = Vec::new();
        self.tree.along(o, d, |i| {
            if !ray_box(o, d, self.bodies[i].lo, self.bodies[i].hi) {
                return;
            }
            let (mut first, mut last) = (f64::INFINITY, f64::NEG_INFINITY);
            self.crossings(i, o, d, |t| {
                (first, last) = (first.min(t), last.max(t));
            });
            if first <= last {
                out.push((i, first, last));
            }
        });
        out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        out
    }

    /// Which of the bodies `along` a ray a pick takes in X-ray (#2527):
    /// the nearest one between two clearly larger ones ([`INSIDE_SIZE`]),
    /// the front one and one that ends behind it (the same one, for a
    /// housing), with a gap behind the front one's wall ([`INSIDE_GAP`]);
    /// else the front one.
    /// One that isn't see-through, being selected or highlighted, is
    /// taken before anything behind it. Sizes are the boxes' diagonals.
    fn inside(&self, along: &[(usize, f64, f64)], o: [f64; 3], d: [f64; 3]) -> Option<usize> {
        let &(front, ..) = along.first()?;
        let solid = |i: usize| !self.glass.is(&self.bodies[i].key);
        if solid(front) || along.len() == 1 {
            return Some(front);
        }
        let length = |i: usize| {
            let b = &self.bodies[i];
            let v = sub(b.hi, b.lo);
            dot(v, v).sqrt()
        };
        let sizes: Vec<f64> = along.iter().map(|a| length(a.0)).collect();
        let mut walls = Vec::new();
        self.crossings(front, o, d, |t| walls.push(t));
        // Faces that touch are met a rounding apart, either first.
        let gap = |t: f64| {
            let wall = (walls.iter())
                .filter(|w| **w <= t + 1e-6 * t.abs())
                .fold(f64::NEG_INFINITY, |a, w| a.max(*w));
            t - wall
        };
        for (k, &(i, first, last)) in along.iter().enumerate().skip(1) {
            let ends = || {
                (along.iter().zip(&sizes)).any(|(a, s)| a.2 > last && sizes[k] < INSIDE_SIZE * s)
            };
            if solid(i)
                || (sizes[k] < INSIDE_SIZE * sizes[0]
                    && ends()
                    && gap(first) > INSIDE_GAP * sizes[0])
            {
                return Some(i);
            }
        }
        Some(front)
    }

    /// [`Picker::pick_check`] of the bodies `among`.
    fn pick_among(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
        among: Among,
    ) -> Option<Hit> {
        let filter = filter.effective();
        let (o, d) = pr.ray(to_ndc(px, size));
        let (_, _, forward) = pr.camera.basis();
        let depth = |p: [f64; 3]| dot(sub(p, pr.camera.eye), forward);
        // The nearest face along the ray.
        let face = self.face_along(o, d, among);
        // Is `p`, at screen position `s`, in front of whatever face is
        // there? Judged at its own pixel, not the mouse's: beside an edge
        // the mouse is over a face that may slope well away from it.
        let visible = |p: [f64; 3], s: [f64; 2]| {
            let (o, d) = pr.ray(to_ndc(s, size));
            self.face_along(o, d, among).is_none_or(|(t, ..)| {
                let f = depth([0, 1, 2].map(|k| o[k] + d[k] * t));
                depth(p) <= f + 1e-3 * f.abs().max(pr.camera.distance())
            })
        };
        // Points, then curves, within reach, nearest first; the first
        // visible one wins.
        // Only the nearest [`VISIBLE_TRIES`] are tried (#1514): past
        // them, the face under the pointer.
        for curves in [false, true] {
            let near = self.nearest_of(pr, size, px, filter, among, curves);
            if let Some((n, _)) = (near.into_iter()).find(|(n, s)| visible(n.point, *s)) {
                return Some(n.hit(None));
            }
        }
        // Inside a datum plane's square, where no face is under the
        // pointer: a plane never takes a face's click, a see-through
        // one's neither.
        if filter.datums
            && face.is_none()
            && !(matches!(among, Among::Solid) && self.face_along(o, d, Among::Every).is_some())
            && let Some(near) = self.plane_along(o, d)
        {
            return Some(near.hit(None));
        }
        if !filter.faces {
            return None;
        }
        // A gone face in the ghost, where the model has nothing nearer.
        if let Some((t, name, key)) = self.ghost_along(o, d)
            && face.as_ref().is_none_or(|(best, ..)| t < *best)
        {
            let point = [0, 1, 2].map(|k| o[k] + d[k] * t);
            let near = Near {
                point,
                entity: name,
                key,
                kind: Target::Body(EntityKind::Face),
            };
            return Some(near.hit(self.ghost_rev.clone()));
        }
        let (t, name, key, front) = face?;
        // A cap is no face of the model.
        if !front {
            return None;
        }
        let point = [0, 1, 2].map(|k| o[k] + d[k] * t);
        let near = Near {
            point,
            entity: name,
            key,
            kind: Target::Body(EntityKind::Face),
        };
        Some(near.hit(None))
    }

    /// Every face the ray through `px` meets (each once, where the ray
    /// first meets it), and every edge, vertex and sketch entity within
    /// reach of `px`, hidden or not, among the kinds `filter` allows:
    /// nearest the eye first. What Select other… lists.
    pub fn pick_all(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
    ) -> Vec<Hit> {
        let filter = filter.effective();
        let (o, d) = pr.ray([2.0 * px[0] / size[0] - 1.0, 1.0 - 2.0 * px[1] / size[1]]);
        let (_, _, forward) = pr.camera.basis();
        let depth = |p: [f64; 3]| dot(sub(p, pr.camera.eye), forward);
        let (points, curves) = self.near(pr, size, px, filter, Among::Every);
        let mut all: Vec<(f64, usize, Hit)> = Vec::new();
        for (rank, list) in [(0, points), (1, curves)] {
            for (n, _) in list {
                all.push((depth(n.point), rank, n.hit(None)));
            }
        }
        if filter.datums
            && let Some(near) = self.plane_along(o, d)
        {
            all.push((depth(near.point), 2, near.hit(None)));
        }
        if filter.faces {
            let mut faces: Vec<(f64, String, BodyKey)> = Vec::new();
            self.tree.along(o, d, |i| {
                let b = &self.bodies[i];
                if !ray_box(o, d, b.lo, b.hi) {
                    return;
                }
                let (lo, ld) = (b.pose.unapply(o), b.pose.unturn(d));
                let m = b.mesh();
                for f in &m.faces {
                    let mut best: Option<f64> = None;
                    for t in &m.triangles[f.triangles.0 as usize..f.triangles.1 as usize] {
                        let tri = t.map(|c| at(m, m.corners[c as usize].0));
                        if let Some(t) = ray_triangle(lo, ld, tri)
                            && best.is_none_or(|b| t < b)
                            && !self.cut_away([0, 1, 2].map(|k| o[k] + d[k] * t))
                        {
                            best = Some(t);
                        }
                    }
                    if let Some(t) = best {
                        faces.push((t, name_hex(&f.name), b.key.clone()));
                    }
                }
            });
            for (t, name, key) in faces {
                let point = [0, 1, 2].map(|k| o[k] + d[k] * t);
                let near = Near {
                    point,
                    entity: name,
                    key,
                    kind: Target::Body(EntityKind::Face),
                };
                all.push((depth(point), 2, near.hit(None)));
            }
        }
        // Nearest first; at one depth a vertex before an edge before a
        // face, then by reference, so the list never depends on order.
        all.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then_with(|| a.2.entity.cmp(&b.2.entity))
        });
        let mut seen = std::collections::BTreeSet::new();
        all.into_iter()
            .filter(|(.., h)| seen.insert(h.entity.clone()))
            .map(|(.., h)| h)
            .collect()
    }
}

/// Scratch: main's own search, to compare with.
#[cfg(test)]
struct OldNear {
    px: f64,
    point: [f64; 3],
    entity: String,
    key: BodyKey,
    kind: Target,
}
#[cfg(test)]
type OldSeg = (f64, [f64; 3], [f64; 2]);
#[cfg(test)]
type OldCands = Vec<(OldNear, [f64; 2])>;
#[cfg(test)]
impl Picker {
    fn old_box(
        (lo, hi): Aabb,
        pose: Option<&Pose>,
        screen: impl Fn([f64; 3]) -> Option<[f64; 2]>,
        px: [f64; 2],
    ) -> bool {
        let mut slo = [f64::INFINITY; 2];
        let mut shi = [f64::NEG_INFINITY; 2];
        for c in 0..8 {
            let p = [0, 1, 2].map(|k| if c >> k & 1 == 0 { lo[k] } else { hi[k] });
            let p = pose.map_or(p, |pose| pose.apply(p));
            let Some(s) = screen(p) else {
                return true;
            };
            for k in 0..2 {
                slo[k] = slo[k].min(s[k]);
                shi[k] = shi[k].max(s[k]);
            }
        }
        let r = VERTEX_REACH.max(EDGE_REACH);
        (0..2).all(|k| px[k] >= slo[k] - r && px[k] <= shi[k] + r)
    }

    fn old_within(b: &Body, screen: impl Fn([f64; 3]) -> Option<[f64; 2]>, px: [f64; 2]) -> bool {
        Picker::old_box((b.lo, b.hi), None, screen, px)
    }

    fn near_main(
        &self,
        pr: &Projector,
        size: [f64; 2],
        px: [f64; 2],
        filter: Filter,
        among: Among,
    ) -> (OldCands, OldCands) {
        let view = pr.cull();
        let screen = |p: [f64; 3]| {
            view.ndc(p)
                .map(|n| [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]])
        };
        let (_, _, forward) = pr.camera.basis();
        let depth = |p: [f64; 3]| dot(sub(p, pr.camera.eye), forward);
        // A point within reach of the mouse.
        let point_near = |p: [f64; 3], entity: String, key: &BodyKey, kind: Target| {
            if self.cut_away(p) {
                return None;
            }
            let s = screen(p)?;
            let (dx, dy) = (s[0] - px[0], s[1] - px[1]);
            let dist = (dx * dx + dy * dy).sqrt();
            (dist <= VERTEX_REACH).then(|| {
                let n = OldNear {
                    px: dist,
                    point: p,
                    entity,
                    key: key.clone(),
                    kind,
                };
                (n, s)
            })
        };
        // A segment `a`..`c` within reach of the mouse: how far, the
        // point along it under that pixel, and where on screen.
        let segment_near = |a: [f64; 3], c: [f64; 3]| {
            let (Some(sa), Some(sc)) = (screen(a), screen(c)) else {
                return None;
            };
            let (dist, s) = to_segment(px, sa, sc);
            if dist > EDGE_REACH {
                return None;
            }
            // The point along the curve under that pixel. In
            // perspective, a fraction across the screen is not the
            // same fraction along the curve: weigh by depth.
            let t = match pr.camera.projection {
                ryucad::view::Projection::Perspective { .. } => {
                    let (za, zc) = (depth(a), depth(c));
                    s * za / (s * za + (1.0 - s) * zc)
                }
                ryucad::view::Projection::Orthographic { .. } => s,
            };
            let p = [0, 1, 2].map(|k| a[k] + (c[k] - a[k]) * t);
            if self.cut_away(p) {
                return None;
            }
            let at_s = [sa[0] + (sc[0] - sa[0]) * s, sa[1] + (sc[1] - sa[1]) * s];
            Some((dist, p, at_s))
        };
        let near_of = |(dist, p, at_s): OldSeg, entity: &str, key: &BodyKey, kind: Target| {
            let n = OldNear {
                px: dist,
                point: p,
                entity: entity.to_owned(),
                key: key.clone(),
                kind,
            };
            (n, at_s)
        };
        // A polyline's nearest segment within reach of the mouse: the
        // first of the nearest.
        let curve_near = |ps: &[[f64; 3]], entity: &str, key: &BodyKey, kind: Target| {
            let mut best: Option<OldSeg> = None;
            for w in ps.windows(2) {
                if let Some(n) = segment_near(w[0], w[1])
                    && best.is_none_or(|b| n.0 < b.0)
                {
                    best = Some(n);
                }
            }
            best.map(|n| near_of(n, entity, key, kind))
        };
        let mut points: OldCands = Vec::new();
        let mut curves: OldCands = Vec::new();
        // Only the tree's nodes whose boxes come within reach (#2537): what
        // is in a box shows within what the box does. In index order, which
        // decides among equals.
        let bodies = match among {
            Among::Body(i) => vec![i],
            _ => (self.tree).within(|b| Picker::old_box(padded(b), None, screen, px)),
        };
        for i in bodies {
            let b = &self.bodies[i];
            BOXES.with(|c| c.set(c.get() + 1));
            if !self.is_among(among, i) || !Picker::old_within(b, screen, px) {
                continue;
            }
            let m = b.mesh();
            let tree = b.tree(&self.trees);
            // Only the tree's nodes whose boxes come within reach.
            let reach = |lo, hi| Picker::old_box((lo, hi), Some(&b.pose), screen, px);
            if filter.vertices {
                let vertex = Target::Body(EntityKind::Vertex);
                let mut ids: Vec<u32> = Vec::new();
                match tree {
                    Some(t) => t.vertices.visit(reach, |v| ids.push(v)),
                    None => ids.extend(0..m.vertices.len() as u32),
                }
                ids.sort_unstable();
                for v in ids {
                    let (name, i) = &m.vertices[v as usize];
                    points.extend(point_near(b.at(*i), name_hex(name), &b.key, vertex));
                }
            }
            if filter.edges {
                let edge = Target::Body(EntityKind::Edge);
                match tree {
                    Some(t) => {
                        // Each edge's nearest segment, the first of equals.
                        let mut best: Vec<(u32, u32, OldSeg)> = Vec::new();
                        t.segments.visit(reach, |s| {
                            let (e, i) = t.segment_of[s as usize];
                            let ps = &m.edges[e as usize].1;
                            let (a, c) = (ps[i as usize], ps[i as usize + 1]);
                            if let Some(n) = segment_near(b.at(a), b.at(c)) {
                                best.push((e, i, n));
                            }
                        });
                        best.sort_by(|x, y| {
                            x.0.cmp(&y.0)
                                .then(x.2.0.total_cmp(&y.2.0))
                                .then(x.1.cmp(&y.1))
                        });
                        best.dedup_by_key(|x| x.0);
                        for (e, _, n) in best {
                            let name = name_hex(&m.edges[e as usize].0);
                            curves.push(near_of(n, &name, &b.key, edge));
                        }
                    }
                    None => {
                        for (name, ps) in &m.edges {
                            let ps: Vec<[f64; 3]> = ps.iter().map(|p| b.at(*p)).collect();
                            curves.extend(curve_near(&ps, &name_hex(name), &b.key, edge));
                        }
                    }
                }
            }
        }
        if filter.sketches {
            for (key, d) in &self.sketches {
                for p in &d.dots {
                    points.extend(point_near(
                        p.at,
                        p.entity.clone(),
                        key,
                        Target::Sketch("point"),
                    ));
                }
                for c in &d.curves {
                    curves.extend(curve_near(&c.points, &c.entity, key, Target::Sketch(c.ty)));
                }
            }
        }
        // A point datum as a vertex, every datum's, path's and helix's
        // lines (a plane's outline) as edges.
        if filter.datums {
            for m in &self.marks {
                let key = (m.part.clone(), m.feature.clone());
                let kind = Target::Datum(m.kind);
                match m.dot {
                    Some(q) => points.extend(point_near(q, String::new(), &key, kind)),
                    None => {
                        for (ps, _) in &m.lines {
                            curves.extend(curve_near(ps, "", &key, kind));
                        }
                    }
                }
            }
        }
        (points, curves)
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use ryucad::mesh::WireFace;

    /// A 1 cm cube at the origin: six faces of two triangles.
    fn cube_mesh() -> WireMesh {
        let p = |i: u32| [0, 1, 2].map(|k| if i >> k & 1 == 1 { 0.01f32 } else { 0.0 });
        let faces: [([f32; 3], [u32; 4]); 6] = [
            ([-1.0, 0.0, 0.0], [0, 4, 6, 2]),
            ([1.0, 0.0, 0.0], [1, 3, 7, 5]),
            ([0.0, -1.0, 0.0], [0, 1, 5, 4]),
            ([0.0, 1.0, 0.0], [2, 6, 7, 3]),
            ([0.0, 0.0, -1.0], [0, 2, 3, 1]),
            ([0.0, 0.0, 1.0], [4, 5, 7, 6]),
        ];
        let mut m = WireMesh {
            origin: [0.0; 3],
            chord: 0.0,
            angle: 0.0,
            positions: (0..8).map(p).collect(),
            corners: Vec::new(),
            triangles: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            faults: Vec::new(),
        };
        for (i, (n, c)) in faces.iter().enumerate() {
            let (base, t) = (m.corners.len() as u32, m.triangles.len() as u32);
            m.corners.extend(c.iter().map(|&k| (k, *n)));
            m.triangles.push([base, base + 1, base + 2]);
            m.triangles.push([base, base + 2, base + 3]);
            m.faces.push(WireFace {
                name: [i as u8; 16],
                corners: (base, base + 4),
                triangles: (t, t + 2),
            });
        }
        m
    }

    #[test]
    fn what_is_hidden_under_the_mouse_is_found() {
        use serde_json::json;
        let occurrences: Vec<serde_json::Value> = [0.0, 0.04]
            .iter()
            .enumerate()
            .map(|(i, x)| {
                json!({"path": format!("c{i}"), "part": "cube",
                       "solids": [{"solid": "s", "hash": "h"}],
                       "pose": {"origin_m": [x, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
            })
            .collect();
        let mut model = Model::default();
        let want = model.apply_part(&json!({"part": "row", "revision": "r", "kind": "assembly",
            "features": [], "solids": [], "occurrences": occurrences}));
        model.ask(want);
        let body = WireBody {
            feature: "c0/s".into(),
            hash: "h".into(),
            mesh: Ok(cube_mesh()),
        };
        assert!(model.take_mesh("row", body));
        let camera = view::frame(
            [0.0; 3],
            [0.05, 0.01, 0.01],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.025, 0.005, 0.005], 0.03);
        let size = [400.0, 400.0];
        let n = pr.ndc([0.045, 0.005, 0.01]).unwrap();
        let px = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        assert_eq!(Picker::new(&model).bodies_under(&pr, size, px).len(), 1);
        model.hidden.insert("row/c1".into());
        assert_eq!(
            Picker::new(&model).bodies_under(&pr, size, px),
            Vec::<BodyKey>::new()
        );
        let under = Picker::of_hidden(&model).bodies_under(&pr, size, px);
        assert_eq!(under, [("row".to_owned(), "c1/s".to_owned())]);
    }

    #[test]
    fn a_mesh_at_the_display_quality_is_taken_in_place() {
        use ryucad::mesh::Quality;
        use serde_json::json;
        let occurrences: Vec<serde_json::Value> = [0.0, 0.04]
            .iter()
            .enumerate()
            .map(|(i, x)| {
                json!({"path": format!("c{i}"), "part": "cube",
                       "solids": [{"solid": "s", "hash": "h"}],
                       "pose": {"origin_m": [x, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
            })
            .collect();
        let mut model = Model::default();
        model.base = Quality::Normal;
        let want = model.apply_part(&json!({"part": "row", "revision": "r", "kind": "assembly",
            "features": [], "solids": [], "occurrences": occurrences}));
        model.ask(want);
        // Fetched coarse first, then the display quality's mesh: here
        // twice the size, so picking in it finds more.
        let at = |q: Quality, scale: f32| {
            let mut m = cube_mesh();
            m.angle = q.angle();
            m.positions.iter_mut().flatten().for_each(|v| *v *= scale);
            WireBody {
                feature: "c0/s".into(),
                hash: "h".into(),
                mesh: Ok(m),
            }
        };
        assert!(model.take_mesh("row", at(Quality::Coarse, 1.0)));
        let mut picker = Picker::new(&model);
        let generation = model.generation;
        assert!(model.take_level(at(Quality::Normal, 2.0), Quality::Normal));
        assert_eq!(
            model.generation, generation,
            "no new picker over everything"
        );
        assert!(!picker.stale(&model));
        let camera = view::frame(
            [0.0; 3],
            [0.06, 0.02, 0.02],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.03, 0.01, 0.01], 0.04);
        let size = [400.0, 400.0];
        // Inside the larger cube of the first occurrence, outside the small.
        let n = pr.ndc([0.015, 0.015, 0.02]).unwrap();
        let px = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        assert!(picker.bodies_under(&pr, size, px).is_empty());
        picker.refresh(&model);
        let fresh = Picker::new(&model);
        assert_eq!(picker.bounds(), fresh.bounds());
        assert_eq!(
            picker.bodies_under(&pr, size, px),
            [("row".to_owned(), "c0/s".to_owned())]
        );
        assert_eq!(
            picker.bodies_under(&pr, size, px),
            fresh.bodies_under(&pr, size, px)
        );
        // Taken once: another refresh changes nothing.
        picker.refresh(&model);
        assert_eq!(picker.bounds(), fresh.bounds());
        // A display mesh that comes again supersedes the last: its trees
        // go with the refresh that lets it go, not at the next picker.
        let trees = MeshTrees::default();
        let mut picker = picker.with_trees(&trees);
        drop(fresh);
        assert_eq!(trees.len(), 1, "the display mesh's");
        until("built ahead", || trees.waiting() == 0);
        assert!(model.take_level(at(Quality::Normal, 3.0), Quality::Normal));
        picker.refresh(&model);
        assert_eq!(trees.len(), 1, "the new display mesh's alone");
        // Dropping every mesh is a new generation: a new picker.
        model.clear_meshes();
        assert!(picker.stale(&model));
    }

    #[test]
    fn a_field_body_picks_whole_by_its_name() {
        // A field body's mesh (ryufield 1.B) is one face spanning every
        // triangle, named by the body, with no edges or vertices: a pick
        // anywhere on it names the body.
        let mut model = square_model();
        let wire = {
            let m = model.meshes[&("p".to_owned(), "f".to_owned())].clone();
            let mut mesh = m.mesh.clone().unwrap();
            mesh.faces[0].name = [7; 16];
            mesh.edges.clear();
            mesh.vertices.clear();
            WireBody {
                feature: "infill".into(),
                hash: "h".into(),
                mesh: Ok(mesh),
            }
        };
        model.meshes.clear();
        model
            .meshes
            .insert(("p".into(), "infill".into()), Arc::new(wire));
        model.parts.insert(
            "p".into(),
            crate::core::model::Part::from_report(&serde_json::json!({"part": "p",
                "solids": [{"solid": "infill", "ok": true, "features": ["infill"],
                            "hash": "h", "kind": "field", "shown": true}]})),
        );
        let camera = view::frame(
            [0.0; 3],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, 0.0], 1.0);
        let size = [400.0, 400.0];
        for at in [[0.7, 0.2, 0.0], [0.2, 0.7, 0.0]] {
            let n = pr.ndc(at).unwrap();
            let px = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
            let h = Picker::new(&model).pick(&pr, size, px).expect("a hit");
            assert_eq!(h.entity, format!("p/infill/{}", "07".repeat(16)));
            assert_eq!(
                (h.kind, h.feature.as_str()),
                (Target::Body(EntityKind::Face), "infill")
            );
        }
    }

    #[test]
    fn a_sheets_back_faces_pick_and_are_never_caps() {
        // The unit square seen from below: a solid's face is a cap there,
        // a sheet's is its face.
        let face = format!("p/f/{}", "01".repeat(16));
        let camera = view::frame(
            [0.0; 3],
            [1.0, 1.0, 0.0],
            StandardView::Bottom,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, 0.0], 1.0);
        let size = [400.0, 400.0];
        let n = pr.ndc([0.5, 0.5, 0.0]).unwrap();
        let px = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        let picked = |model: &Model| Picker::new(model).pick(&pr, size, px).map(|h| h.entity);
        let solid = square_model();
        assert_eq!(picked(&solid), None);
        let mut sheet = square_model();
        sheet.parts.insert(
            "p".into(),
            crate::core::model::Part::from_report(&serde_json::json!({"part": "p",
                "solids": [{"solid": "f", "ok": true, "features": ["f"], "hash": "h",
                            "kind": "sheet", "boundaries": 1}]})),
        );
        assert_eq!(picked(&sheet), Some(face.clone()));
        let picker = Picker::new(&sheet);
        assert!(picker.seen(|_, _| Sight::In).iter().all(|b| b.sheet));
        // Cut away above z = 0.5: the sheet below still picks, uncapped.
        let above = ryucad::section::Plane::new([0.0, 0.0, 0.5], [0.0, 0.0, 1.0]).unwrap();
        assert_eq!(
            Picker::new(&sheet)
                .with_sections(&[above])
                .pick(&pr, size, px)
                .map(|h| h.entity),
            Some(face)
        );
    }

    /// A ray along a cube's face's diagonal, or into its very corner, goes
    /// in once and out once.
    #[test]
    fn a_ray_through_an_edge_or_a_corner_counts_once() {
        let m = cube_mesh();
        let through = |o: [f64; 3], d: [f64; 3]| {
            let n = dot(d, d).sqrt();
            let along = Along::new(o, d.map(|x| x / n));
            let met = (m.triangles.iter())
                .filter_map(|t| along.meets(t.map(|c| at(&m, m.corners[c as usize].0))))
                .collect::<Vec<_>>();
            let backs = met.iter().filter(|(_, back)| *back).count();
            [met.len() - backs, backs]
        };
        // Its side as the mesh has it.
        let s = f64::from(0.01f32);
        for k in 0..3 {
            for way in [1.0, -1.0] {
                for at in [0.25 * s, 0.5 * s, 0.7 * s] {
                    let (mut o, mut d) = ([at; 3], [0.0; 3]);
                    (o[k], d[k]) = (0.5 * s - way, way);
                    assert_eq!(through(o, d), [1, 1], "{k} {way} {at}");
                    o[(k + 1) % 3] = 2.0 * s;
                    assert_eq!(through(o, d), [0, 0], "{k} {way} {at}");
                }
            }
        }
        assert_eq!(through([-s; 3], [1.0; 3]), [1, 1], "corner to corner");
        assert_eq!(through([2.0 * s; 3], [-1.0; 3]), [1, 1]);
    }

    #[test]
    fn what_a_section_cuts_away_is_not_picked_and_caps_pick_nothing() {
        use ryucad::section::Plane;
        let mut model = Model::default();
        model.parts.insert(
            "p".into(),
            crate::core::model::Part::from_report(&serde_json::json!({"part": "p"})),
        );
        let body = WireBody {
            feature: "f".into(),
            hash: "h".into(),
            mesh: Ok(cube_mesh()),
        };
        model
            .meshes
            .insert(("p".into(), "f".into()), Arc::new(body));
        let camera = view::frame(
            [0.0; 3],
            [0.01; 3],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.005; 3], 0.01);
        let size = [400.0, 400.0];
        let at = |x: f64, y: f64| {
            let n = pr.ndc([x, y, 0.01]).unwrap();
            [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]]
        };
        let top = format!("p/f/{}", "05".repeat(16));
        let picked = |planes: &[Plane], px| {
            Picker::new(&model)
                .with_sections(planes)
                .pick(&pr, size, px)
                .map(|h| h.entity)
        };
        assert_eq!(picked(&[], at(0.005, 0.005)), Some(top.clone()));
        // Cut away above z = 5 mm: looking down into the cube is a cap.
        let half = Plane::new([0.0, 0.0, 0.005], [0.0, 0.0, 1.0]).unwrap();
        assert_eq!(picked(&[half], at(0.005, 0.005)), None);
        // The other half kept: the top is there to pick.
        assert_eq!(
            picked(&[half.flipped()], at(0.005, 0.005)),
            Some(top.clone())
        );
        // Cut away x > 5 mm: only that side is a cap.
        let side = Plane::new([0.005, 0.0, 0.0], [1.0, 0.0, 0.0]).unwrap();
        assert_eq!(picked(&[side], at(0.0075, 0.005)), None);
        assert_eq!(picked(&[side], at(0.0025, 0.005)), Some(top));
    }

    #[test]
    fn the_tree_visits_what_every_box_test_would() {
        // A 20 × 20 × 3 grid of unit boxes, every other one along x.
        let boxes: Vec<([f64; 3], [f64; 3])> = (0..1200)
            .map(|i| {
                let p = [
                    f64::from(i % 20) * 2.0,
                    f64::from(i / 20 % 20),
                    f64::from(i / 400),
                ];
                (p, [p[0] + 1.0, p[1] + 1.0, p[2] + 1.0])
            })
            .collect();
        let tree = Tree::new(&boxes);
        // A fixed sequence (Knuth's MMIX constants).
        let mut state = 7u64;
        let mut r = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..200 {
            let o = [r() * 50.0 - 5.0, r() * 30.0 - 5.0, r() * 10.0 - 3.0];
            let d = [r() - 0.5, r() - 0.5, r() - 0.5];
            let mut seen = Vec::new();
            tree.along(o, d, |i| seen.push(i));
            seen.sort_unstable();
            let visited = seen.len();
            seen.dedup();
            assert_eq!(seen.len(), visited, "each once");
            seen.retain(|i| ray_box(o, d, boxes[*i].0, boxes[*i].1));
            let all: Vec<usize> = (0..boxes.len())
                .filter(|i| ray_box(o, d, boxes[*i].0, boxes[*i].1))
                .collect();
            assert_eq!(seen, all);
            assert!(
                visited <= all.len() + 4 * LEAF * 40,
                "{visited} for {}",
                all.len()
            );
        }
        assert!(Tree::new(&[]).nodes.is_empty());
    }
    use ryucad::view::{self, StandardView};

    /// A unit square face in the plane z = 0 (two triangles), its four
    /// edges, and its corners, as one body of part `p`, feature `f`.
    fn square_model() -> Model {
        let positions = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let corners = (0..4).map(|i| (i, [0.0, 0.0, 1.0])).collect();
        let name = |n: u8| [n; 16];
        let mesh = WireMesh {
            origin: [0.0; 3],
            chord: 0.0,
            angle: 0.0,
            positions,
            corners,
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            faces: vec![WireFace {
                name: name(1),
                corners: (0, 4),
                triangles: (0, 2),
            }],
            edges: (0..4u32)
                .map(|i| (name(10 + i as u8), vec![i, (i + 1) % 4]))
                .collect(),
            vertices: (0..4u32).map(|i| (name(20 + i as u8), i)).collect(),
            faults: Vec::new(),
        };
        let mut model = Model::default();
        // The part is in the model, so the window shows it.
        model.parts.insert(
            "p".into(),
            crate::core::model::Part::from_report(&serde_json::json!({"part": "p"})),
        );
        let body = WireBody {
            feature: "f".into(),
            hash: "h".into(),
            mesh: Ok(mesh),
        };
        model
            .meshes
            .insert(("p".into(), "f".into()), Arc::new(body));
        model
    }

    #[test]
    fn datums_pick_by_their_lines_points_and_a_planes_inside_off_faces() {
        // The unit square, with a plane at z = 0.5 about its middle (its
        // square 0.71 each way: past the face's sides) and a point.
        let mut model = square_model();
        model.parts.insert(
            "p".into(),
            crate::core::model::Part::from_report(&serde_json::json!({"part": "p",
                "features": [
                    {"id": "d1", "type": "plane", "ok": true,
                     "datum": {"kind": "plane", "origin_m": [0.5, 0.5, 0.5],
                               "normal": [0.0, 0.0, 1.0], "x": [1.0, 0.0, 0.0]}},
                    {"id": "q1", "type": "point", "ok": true,
                     "datum": {"kind": "point", "origin_m": [1.1, 0.5, 0.5]}}]})),
        );
        let picker = Picker::new(&model).with_datums(&model, true);
        let camera = view::frame(
            [-0.5, -0.5, 0.0],
            [1.5, 1.5, 0.5],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, 0.25], 2.0);
        let size = [400.0, 400.0];
        let at = |p: [f64; 3]| {
            let n = pr.ndc(p).unwrap();
            [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]]
        };
        let pick = |f: Filter, p| {
            picker
                .pick_with(&pr, size, at(p), f)
                .map(|h| (h.entity, h.kind))
        };
        let all = Filter::default();
        let h = 0.5 * 2.0f64.sqrt();
        let plane = Some(("p/d1".to_owned(), Target::Datum("plane")));
        // Its outline, like an edge; its inside off the face; never over
        // the face, which keeps its click.
        assert_eq!(pick(all, [0.5 - h, 0.5, 0.5]), plane);
        assert_eq!(pick(all, [1.15, 1.15, 0.5]), plane);
        assert_eq!(
            pick(all, [0.3, 0.3, 0.5]).map(|h| h.1),
            Some(Target::Body(EntityKind::Face))
        );
        // The point, like a vertex.
        assert_eq!(
            pick(all, [1.1, 0.5, 0.5]),
            Some(("p/q1".to_owned(), Target::Datum("point")))
        );
        // The filter leaves them out.
        let no_datums = Filter {
            datums: false,
            ..all
        };
        assert_eq!(pick(no_datums, [1.15, 1.15, 0.5]), None);
        assert!(!no_datums.allows(Target::Datum("plane")) && all.allows(Target::Datum("axis")));
        // Where they are, what they are, and Select other lists the plane.
        assert_eq!(picker.kind("p/d1"), Some(Target::Datum("plane")));
        assert!(matches!(picker.place("p/q1"), Some(Place::Vertex(_))));
        assert!(matches!(picker.place("p/d1"), Some(Place::Edge(ps)) if ps.len() == 5));
        assert_eq!(picker.points_of(&["p/d1".to_owned()]).len(), 9);
        let others = picker.pick_all(&pr, size, at([0.3, 0.3, 0.5]), all);
        assert!(others.iter().any(|h| h.entity == "p/d1"));
        // Off, there are none, and the bounds never grow by them.
        let off = Picker::new(&model).with_datums(&model, false);
        assert!(off.marks().is_empty() && off.kind("p/d1").is_none());
        assert_eq!(off.bounds(), picker.bounds());
    }

    #[test]
    fn vertices_beat_edges_beat_faces() {
        let model = square_model();
        let picker = Picker::new(&model);
        assert_eq!(picker.bounds(), Some(([0.0; 3], [1.0, 1.0, 0.0])));
        let camera = view::frame(
            [0.0; 3],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, 0.0], 1.0);
        let size = [400.0, 400.0];
        let px = |p: [f64; 3]| {
            let n = pr.ndc(p).unwrap();
            [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]]
        };
        let pick = |p: [f64; 3], nudge: [f64; 2]| {
            let s = px(p);
            picker.pick(&pr, size, [s[0] + nudge[0], s[1] + nudge[1]])
        };
        let hex = |n: u8| name_hex(&[n; 16]);
        // The middle of the square is the face, at the point picked.
        let h = pick([0.5, 0.5, 0.0], [0.0, 0.0]).unwrap();
        assert_eq!(
            (h.kind, h.entity.clone()),
            (Target::Body(EntityKind::Face), format!("p/f/{}", hex(1)))
        );
        assert!(
            h.point
                .iter()
                .zip([0.5, 0.5, 0.0])
                .all(|(a, b)| (a - b).abs() < 1e-9)
        );
        // Near the middle of the bottom edge, the edge.
        let h = pick([0.5, 0.0, 0.0], [0.0, -3.0]).unwrap();
        assert_eq!(
            (h.kind, h.entity),
            (Target::Body(EntityKind::Edge), format!("p/f/{}", hex(10)))
        );
        // Near a corner, the vertex, even though an edge is nearer still.
        let h = pick([1.0, 1.0, 0.0], [-4.0, 0.0]).unwrap();
        assert_eq!(
            (h.kind, h.entity),
            (Target::Body(EntityKind::Vertex), format!("p/f/{}", hex(22)))
        );
        // Off the model, nothing.
        assert_eq!(pick([2.0, 2.0, 0.0], [0.0, 0.0]), None);
        // Every entity can be found by reference.
        let key = ("p".to_owned(), "f".to_owned());
        assert_eq!(
            picker.place(&format!("p/f/{}", hex(1))),
            Some(Place::Face(key.clone(), 0))
        );
        assert_eq!(
            picker.place(&format!("p/f/{}", hex(11))),
            Some(Place::Edge(vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]))
        );
        assert_eq!(
            picker.place(&format!("p/f/{}", hex(23))),
            Some(Place::Vertex([0.0, 1.0, 0.0]))
        );
        assert_eq!(
            picker.kind(&format!("p/f/{}", hex(23))),
            Some(Target::Body(EntityKind::Vertex))
        );
        assert_eq!(picker.place("p/f/00"), None);
        let edge = format!("p/f/{}", hex(11));
        assert_eq!(
            picker.bounds_of(&[edge]),
            Some(([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]))
        );
        assert_eq!(picker.bounds_of(&["p/f/00".into()]), None);
        assert_eq!(picker.faces(&key), 1);
        assert_eq!(picker.body_bounds(&key), Some(([0.0; 3], [1.0, 1.0, 0.0])));
    }

    #[test]
    fn the_filter_picks_only_the_kinds_it_allows() {
        let model = square_model();
        let picker = Picker::new(&model);
        let camera = view::frame(
            [0.0; 3],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, 0.0], 1.0);
        let size = [400.0, 400.0];
        let at = |p: [f64; 3], nudge: [f64; 2]| {
            let n = pr.ndc(p).unwrap();
            [
                (n[0] + 1.0) / 2.0 * size[0] + nudge[0],
                (1.0 - n[1]) / 2.0 * size[1] + nudge[1],
            ]
        };
        let corner = at([1.0, 1.0, 0.0], [-4.0, 0.0]);
        let kind = |f: Filter, px| picker.pick_with(&pr, size, px, f).map(|h| h.kind);
        let all = Filter::default();
        assert_eq!(kind(all, corner), Some(Target::Body(EntityKind::Vertex)));
        let no_vertices = Filter {
            vertices: false,
            ..all
        };
        assert_eq!(
            kind(no_vertices, corner),
            Some(Target::Body(EntityKind::Edge))
        );
        let faces_only = Filter {
            vertices: false,
            edges: false,
            sketches: false,
            ..all
        };
        assert_eq!(
            kind(faces_only, corner),
            Some(Target::Body(EntityKind::Face))
        );
        let middle = at([0.5, 0.5, 0.0], [0.0, 0.0]);
        let no_faces = Filter {
            faces: false,
            ..all
        };
        assert_eq!(kind(no_faces, middle), None);
        // Whole bodies pick whatever is under the pointer, for its body.
        let bodies = Filter {
            faces: false,
            edges: false,
            vertices: false,
            sketches: false,
            bodies: true,
            datums: false,
        };
        assert_eq!(kind(bodies, corner), Some(Target::Body(EntityKind::Vertex)));
        assert!(bodies.allows(Target::Body(EntityKind::Face)));
        assert!(!no_faces.allows(Target::Body(EntityKind::Face)));
        assert!(all.allows(Target::Sketch("line")) && !faces_only.allows(Target::Sketch("line")));
    }

    #[test]
    fn select_other_lists_everything_along_the_ray_nearest_first() {
        let mut model = square_model();
        // A second square half a unit below the first, seen through it.
        let mut below = model.meshes[&("p".to_owned(), "f".to_owned())]
            .as_ref()
            .clone();
        if let Ok(m) = &mut below.mesh {
            for p in &mut m.positions {
                p[2] = -0.5;
            }
            m.faces[0].name = [2; 16];
            for (n, _) in &mut m.edges {
                n[0] += 30;
            }
            for (n, _) in &mut m.vertices {
                n[0] += 30;
            }
        }
        below.feature = "g".into();
        model
            .meshes
            .insert(("p".into(), "g".into()), Arc::new(below));
        let picker = Picker::new(&model);
        // Square on, so both squares' corners are under one pixel.
        let camera = view::frame(
            [0.0, 0.0, -0.5],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            ryucad::view::Projection::Orthographic { height: 1.5 },
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, -0.25], 1.0);
        let size = [400.0, 400.0];
        let n = pr.ndc([0.5, 0.5, 0.0]).unwrap();
        let middle = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        let hex = |n: u8| name_hex(&[n; 16]);
        let list: Vec<String> = picker
            .pick_all(&pr, size, middle, Filter::default())
            .into_iter()
            .map(|h| h.entity)
            .collect();
        // The near face, then the one behind it, which a click can't reach.
        assert_eq!(list, [format!("p/f/{}", hex(1)), format!("p/g/{}", hex(2))]);
        assert_eq!(
            picker.pick(&pr, size, middle).map(|h| h.entity),
            Some(format!("p/f/{}", hex(1)))
        );
        // Near a corner: both squares' vertices and edges there, hidden
        // ones too, nearest first, each once.
        let n = pr.ndc([1.0, 1.0, 0.0]).unwrap();
        let corner = [
            (n[0] + 1.0) / 2.0 * size[0] - 3.0,
            (1.0 - n[1]) / 2.0 * size[1] + 3.0,
        ];
        let all = picker.pick_all(&pr, size, corner, Filter::default());
        let kinds: Vec<Target> = all.iter().map(|h| h.kind).collect();
        assert_eq!(all[0].entity, format!("p/f/{}", hex(22)));
        assert!(all.iter().any(|h| h.entity.starts_with("p/g/")));
        assert_eq!(
            kinds
                .iter()
                .filter(|k| **k == Target::Body(EntityKind::Vertex))
                .count(),
            2
        );
        let mut unique: Vec<&String> = all.iter().map(|h| &h.entity).collect();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
        // The filter applies here too.
        let faces_only = Filter {
            edges: false,
            vertices: false,
            sketches: false,
            ..Filter::default()
        };
        assert!(
            picker
                .pick_all(&pr, size, corner, faces_only)
                .iter()
                .all(|h| h.kind == Target::Body(EntityKind::Face))
        );
    }

    #[test]
    fn sketch_points_and_curves_pick_like_vertices_and_edges() {
        use crate::core::sketch::{Curve, Dot, Drawing};
        use ryucad::sketch_view::EntityState;
        let mut model = square_model();
        // A sketch just above the square: a line across its middle and a
        // point on it; and one below it, hidden.
        let sketch = |z: f64| Drawing {
            revision: "r".into(),
            curves: vec![Curve {
                entity: "l1".into(),
                ty: "line",
                construction: false,
                state: EntityState::Under,
                points: vec![[0.1, 0.5, z], [0.9, 0.5, z]],
            }],
            dots: vec![Dot {
                entity: "p1".into(),
                state: EntityState::Under,
                at: [0.3, 0.5, z],
            }],
            labels: Vec::new(),
        };
        model
            .sketches
            .insert(("p".into(), "s".into()), Arc::new(sketch(1e-4)));
        model
            .sketches
            .insert(("p".into(), "u".into()), Arc::new(sketch(-0.5)));
        let picker = Picker::new(&model);
        let camera = view::frame(
            [0.0, 0.0, -0.5],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, -0.25], 1.0);
        let size = [400.0, 400.0];
        let pick = |picker: &Picker, p: [f64; 3], nudge: f64| {
            let n = pr.ndc(p).unwrap();
            let s = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
            picker.pick(&pr, size, [s[0], s[1] + nudge])
        };
        let h = pick(&picker, [0.3, 0.5, 0.0], 2.0).unwrap();
        assert_eq!(
            (h.kind, h.entity.as_str()),
            (Target::Sketch("point"), "p/s/p1")
        );
        let h = pick(&picker, [0.7, 0.5, 0.0], 2.0).unwrap();
        assert_eq!(
            (h.kind, h.entity.as_str()),
            (Target::Sketch("line"), "p/s/l1")
        );
        assert!((h.point[0] - 0.7).abs() < 0.01, "{:?}", h.point);
        // Placed and framed by reference; the hidden sketch is never picked.
        assert_eq!(
            picker.place("p/s/p1"),
            Some(Place::Vertex([0.3, 0.5, 1e-4]))
        );
        assert_eq!(picker.kind("p/u/l1"), Some(Target::Sketch("line")));
        assert_eq!(picker.points(Some(&("p".into(), "s".into()))).len(), 3);
        assert_eq!(picker.bounds().unwrap().0[2], -0.5);
        // Not drawn, not picked.
        let bare = Picker::of(&model, false);
        let h = pick(&bare, [0.3, 0.5, 0.0], 2.0).unwrap();
        assert_eq!(h.kind, Target::Body(EntityKind::Face));
        assert_eq!(bare.place("p/s/p1"), None);
    }

    #[test]
    fn a_text_is_picked_placed_and_framed_whole() {
        use crate::core::sketch::{Curve, Drawing};
        use ryucad::sketch_view::EntityState;
        let mut model = square_model();
        // Two contours of one text just above the square, apart.
        let contour = |x: f64| Curve {
            entity: "t1".into(),
            ty: "text",
            construction: false,
            state: EntityState::Under,
            points: vec![
                [x, 0.4, 1e-4],
                [x + 0.1, 0.4, 1e-4],
                [x + 0.1, 0.6, 1e-4],
                [x, 0.6, 1e-4],
                [x, 0.4, 1e-4],
            ],
        };
        let d = Drawing {
            revision: "r".into(),
            curves: vec![contour(0.2), contour(0.6)],
            dots: Vec::new(),
            labels: Vec::new(),
        };
        model.sketches.insert(("p".into(), "s".into()), Arc::new(d));
        let picker = Picker::new(&model);
        let camera = view::frame(
            [0.0, 0.0, -0.5],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, -0.25], 1.0);
        let size = [400.0, 400.0];
        let pick = |p: [f64; 3]| {
            let n = pr.ndc(p).unwrap();
            let s = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
            picker.pick(&pr, size, [s[0], s[1] + 2.0])
        };
        // Either contour picks the one text.
        for at in [[0.25, 0.4, 0.0], [0.65, 0.4, 0.0]] {
            let h = pick(at).unwrap();
            assert_eq!(
                (h.kind, h.entity.as_str()),
                (Target::Sketch("text"), "p/s/t1")
            );
        }
        // Painted, placed and framed whole: every contour.
        let t = ["p/s/t1".to_owned()];
        assert_eq!(picker.places(&t[0]).len(), 2);
        assert!(
            picker
                .places(&t[0])
                .iter()
                .all(|p| matches!(p, Place::Edge(ps) if ps.len() == 5))
        );
        assert_eq!(picker.points_of(&t).len(), 10);
        let (lo, hi) = picker.bounds_of(&t).unwrap();
        assert_eq!((lo[0], hi[0]), (0.2, 0.7));
        assert_eq!(picker.kind(&t[0]), Some(Target::Sketch("text")));
        // A line's places are its one place.
        assert_eq!(picker.places("p/s/none"), Vec::new());
    }

    #[test]
    fn gone_faces_are_picked_in_the_ghost() {
        let model = square_model();
        let key = ("p".to_owned(), "f".to_owned());
        // The square as the revision had it, a little above: its face is
        // gone from the working files, so it is picked over the model's.
        let mut above = model.meshes[&key].as_ref().clone();
        above.hash = "old".into();
        above.mesh.as_mut().unwrap().origin = [0.0, 0.0, 0.25];
        let mut c = Compare::new("HEAD~1");
        c.wanted.insert(key.clone(), "old".into());
        c.take_ghost("p", above);
        let camera = view::frame(
            [0.0; 3],
            [1.0, 1.0, 0.25],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, 0.1], 1.0);
        let size = [400.0, 400.0];
        let middle = |p: &Picker| p.pick(&pr, size, [200.0, 200.0]).unwrap();
        let plain = Picker::new(&model).with_compare(Some(&c));
        assert_eq!(middle(&plain).rev, None);
        c.gone_bodies.insert(key.clone());
        let ghosted = Picker::new(&model).with_compare(Some(&c));
        let h = middle(&ghosted);
        assert_eq!(h.rev.as_deref(), Some("HEAD~1"));
        assert_eq!(h.kind, Target::Body(EntityKind::Face));
        assert!((h.point[2] - 0.25).abs() < 1e-9);
        // Its edges and corners are never picked: the model's are.
        let n = pr.ndc([1.0, 1.0, 0.0]).unwrap();
        let s = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        let h = ghosted.pick(&pr, size, s).unwrap();
        assert_eq!((h.kind, h.rev), (Target::Body(EntityKind::Vertex), None));
    }

    #[test]
    fn hidden_edges_cant_be_picked() {
        let mut model = square_model();
        // A second square, a little below the first: its edges are hidden
        // behind the first square's face from above.
        let mut lower = model.meshes[&("p".to_owned(), "f".to_owned())]
            .as_ref()
            .clone();
        let m = lower.mesh.as_mut().unwrap();
        m.origin = [0.0, 0.0, -0.5];
        m.positions = vec![
            [0.2, 0.2, 0.0],
            [0.8, 0.2, 0.0],
            [0.8, 0.8, 0.0],
            [0.2, 0.8, 0.0],
        ];
        lower.feature = "g".into();
        model
            .meshes
            .insert(("p".into(), "g".into()), Arc::new(lower));
        let picker = Picker::new(&model);
        let camera = view::frame(
            [0.0, 0.0, -0.5],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, -0.25], 1.0);
        let size = [400.0, 400.0];
        let n = pr.ndc([0.5, 0.2, -0.5]).unwrap();
        let s = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        let h = picker.pick(&pr, size, s).unwrap();
        assert_eq!(
            (h.kind, h.feature.as_str()),
            (Target::Body(EntityKind::Face), "f")
        );
    }

    /// The model of one body of part `p`, feature `f`: `mesh`.
    fn model_of(mesh: WireMesh) -> Model {
        let mut model = Model::default();
        model.parts.insert(
            "p".into(),
            crate::core::model::Part::from_report(&serde_json::json!({"part": "p"})),
        );
        let body = WireBody {
            feature: "f".into(),
            hash: "h".into(),
            mesh: Ok(mesh),
        };
        model
            .meshes
            .insert(("p".into(), "f".into()), Arc::new(body));
        model
    }

    /// A fixed sequence in [0, 1) (Knuth's MMIX constants).
    fn seeded(seed: u64) -> impl FnMut() -> f64 {
        let mut state = seed;
        move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A seeded soup in the unit cube: `n` triangles in faces of up to
    /// ten, `n / 4` edges of two to five points, `n / 4` vertices.
    fn soup(seed: u64, n: usize) -> WireMesh {
        let mut r = seeded(seed);
        let mut m = WireMesh {
            origin: [0.0; 3],
            chord: 0.0,
            angle: 0.0,
            positions: Vec::new(),
            corners: Vec::new(),
            triangles: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            faults: Vec::new(),
        };
        let point = |m: &mut WireMesh, r: &mut dyn FnMut() -> f64| {
            m.positions.push([r() as f32, r() as f32, r() as f32]);
            m.positions.len() as u32 - 1
        };
        let name = |i: usize, tag: u8| {
            let mut n = [tag; 16];
            n[..8].copy_from_slice(&(i as u64).to_be_bytes());
            n
        };
        while m.triangles.len() < n {
            let (c, t) = (m.corners.len() as u32, m.triangles.len() as u32);
            let k = (1 + (r() * 10.0) as u32).min(n as u32 - t);
            for _ in 0..k {
                // Small triangles, so a ray meets few.
                let a = point(&mut m, &mut r);
                let p = m.positions[a as usize];
                let near = |r: &mut dyn FnMut() -> f64| p.map(|x| x + (r() as f32 - 0.5) * 0.1);
                let b = near(&mut r);
                let e = near(&mut r);
                m.positions.extend([b, e]);
                let base = m.corners.len() as u32;
                m.corners
                    .extend([(a, [0.0; 3]), (a + 1, [0.0; 3]), (a + 2, [0.0; 3])]);
                m.triangles.push([base, base + 1, base + 2]);
            }
            let face = m.faces.len();
            m.faces.push(WireFace {
                name: name(face, 1),
                corners: (c, m.corners.len() as u32),
                triangles: (t, t + k),
            });
        }
        for e in 0..n / 4 {
            let k = 2 + (r() * 4.0) as usize;
            let ps = (0..k).map(|_| point(&mut m, &mut r)).collect();
            m.edges.push((name(e, 2), ps));
        }
        for v in 0..n / 4 {
            let i = point(&mut m, &mut r);
            m.vertices.push((name(v, 3), i));
        }
        m
    }

    #[test]
    fn a_bodys_mesh_is_found_by_its_key() {
        let model = model_of(soup(3, 50));
        let picker = Picker::new(&model);
        let key = ("p".to_owned(), "f".to_owned());
        let (mesh, pose) = picker.body_mesh(&key).unwrap();
        assert!(Arc::ptr_eq(mesh, &model.meshes[&key]));
        let placed: Vec<[f64; 3]> = mesh_points(mesh).iter().map(|p| pose.apply(*p)).collect();
        assert_eq!(placed, picker.points(Some(&key)));
        assert!(picker.body_mesh(&("p".into(), "g".into())).is_none());
        // All of them: the drawn bodies with meshes, in the model's order.
        let all: Vec<(*const WireBody, Pose)> = picker
            .body_meshes()
            .map(|(m, pose)| (Arc::as_ptr(m), pose))
            .collect();
        let drawn: Vec<(*const WireBody, Pose)> = model
            .drawn()
            .filter_map(|(k, ..)| picker.body_mesh(k))
            .map(|(m, pose)| (Arc::as_ptr(m), pose))
            .collect();
        assert_eq!(all, drawn);
    }

    /// A 1 cm cube of named edges and vertices, its corner at `lo` and
    /// `size` times as big.
    fn block(lo: f64, size: f32) -> WireMesh {
        let mut m = cube_mesh();
        m.origin = [lo; 3];
        m.positions.iter_mut().flatten().for_each(|x| *x *= size);
        for a in 0..8u32 {
            m.vertices.push(([0x40 + a as u8; 16], a));
            for k in (0..3).filter(|k| a >> k & 1 == 0) {
                m.edges
                    .push(([0x80 + (a << 2 | k) as u8; 16], vec![a, a | 1 << k]));
            }
        }
        m
    }

    /// Design 1838: a peg in a see-through case is picked as if the case
    /// weren't there, and the case where it is all there is; in X-ray the
    /// nearest is, as ever.
    #[test]
    fn a_pick_goes_through_what_is_see_through() {
        // A 2 cm case round a 1 cm peg, and the case or the peg alone.
        let mut both = model_of(block(-0.005, 2.0));
        let peg = WireBody {
            feature: "peg".into(),
            hash: "h".into(),
            mesh: Ok(block(0.0, 1.0)),
        };
        (both.meshes).insert(("p".into(), "peg".into()), Arc::new(peg));
        let mut alone = model_of(block(-0.005, 2.0));
        alone.meshes = both.meshes.clone();
        alone.meshes.remove(&("p".to_owned(), "f".to_owned()));
        let glass = |through: bool, all: bool| {
            let mut p = Picker::new(&both);
            let was = p.id();
            let case = ("p".to_owned(), "f".to_owned());
            p.set_glass(&Arc::new(Glass {
                all,
                solid: Default::default(),
                through: through.then_some(case).into_iter().collect(),
            }));
            assert_eq!(p.id() != was, through || all, "the hover's kept pick goes");
            let now = p.id();
            p.set_glass(&Arc::new((*p.glass).clone()));
            assert_eq!(p.id(), now, "the same glass is no change");
            p
        };
        let (plain, case, xray) = (glass(false, false), glass(true, false), glass(false, true));
        let alone = Picker::new(&alone);
        let size = [400.0, 400.0];
        let (mut kinds, mut walls) = (std::collections::BTreeSet::new(), 0);
        for v in [StandardView::Top, StandardView::Iso] {
            let camera = view::frame([-0.005; 3], [0.015; 3], v, view::DEFAULT_PROJECTION);
            let pr = Projector::new(&camera, 1.0, [0.005; 3], 0.02);
            for (i, j) in (0..80).flat_map(|i| (0..80).map(move |j| (i, j))) {
                let px = [2.5 + 5.0 * f64::from(i), 2.5 + 5.0 * f64::from(j)];
                for filter in [Filter::default(), Filter::faces()] {
                    let pick = |p: &Picker| p.pick_with(&pr, size, px, filter);
                    let got = pick(&case);
                    let want = pick(&alone);
                    if let Some(h) = &want {
                        kinds.insert(format!("{:?}", h.kind));
                    } else if got.is_some() {
                        walls += 1;
                    }
                    assert_eq!(got, want.or_else(|| pick(&plain)), "{v:?} {px:?}");
                    // In X-ray the peg alone, where the pointer is on it.
                    let on_peg = !alone.under(&pr, size, px).is_empty();
                    let want = if on_peg { pick(&alone) } else { pick(&plain) };
                    assert_eq!(pick(&xray), want, "{v:?} {px:?}");
                }
                let every = |p: &Picker| p.pick_all(&pr, size, px, Filter::default());
                assert_eq!(every(&case), every(&plain), "Select other lists all");
            }
            // A pin on the peg's top shows through glass; one under the
            // peg only when the peg is glass too.
            let (top, under) = ([0.005, 0.005, 0.01], [0.005, 0.005, -0.004]);
            for (p, want) in [
                (&plain, [true, true]),
                (&case, [false, true]),
                (&xray, [false, false]),
            ] {
                assert_eq!([p.hidden(&pr, top), p.hidden(&pr, under)], want, "{v:?}");
            }
        }
        assert_eq!(kinds.len(), 3, "a face, an edge and a vertex: {kinds:?}");
        assert!(walls > 100, "{walls} picks of the case beside the peg");
    }

    /// Issue #2527: in X-ray a pick takes the nearest part between two
    /// larger ones, past a gap; clicking again goes on behind it and
    /// round. Seen from above, along z.
    #[test]
    fn in_x_ray_a_pick_reaches_what_is_inside() {
        // Blocks by name: their corner, and their size in centimetres.
        let model = |blocks: &[(&str, [f64; 3], [f32; 3])]| {
            let mut m = model_of(block(0.0, 1.0));
            m.meshes.clear();
            for (id, at, size) in blocks {
                let mut mesh = block(0.0, 1.0);
                mesh.origin = *at;
                for p in &mut mesh.positions {
                    *p = [0, 1, 2].map(|k| p[k] * size[k]);
                }
                let body = WireBody {
                    feature: (*id).into(),
                    hash: "h".into(),
                    mesh: Ok(mesh),
                };
                (m.meshes).insert(("p".into(), (*id).into()), Arc::new(body));
            }
            m
        };
        let size = [400.0, 400.0];
        let under = |m: &Model, solid: &[&str]| -> Vec<String> {
            let mut p = Picker::new(m);
            p.set_glass(&Arc::new(Glass {
                all: true,
                solid: (solid.iter().map(|s| ("p".into(), (*s).into()))).collect(),
                through: Default::default(),
            }));
            let top = view::frame(
                [0.0; 3],
                [0.1; 3],
                StandardView::Top,
                view::DEFAULT_PROJECTION,
            );
            let pr = Projector::new(&top, 1.0, [0.05; 3], 0.1);
            let px = [203.0, 197.0];
            let all = p.under(&pr, size, px);
            let hit = p.pick_with(&pr, size, px, Filter::faces()).unwrap();
            assert_eq!(hit.feature, all[0].1, "a click takes the first");
            for k in &all {
                let one = p.pick_body(&pr, size, px, Filter::faces(), k).unwrap();
                assert_eq!(one.feature, k.1);
            }
            all.into_iter().map(|k| k.1).collect()
        };
        // A housing round a gear over a pin: the gear, the pin, the
        // housing, round again.
        let housing = ("housing", [0.0; 3], [10.0; 3]);
        let gear = ("gear", [0.03, 0.03, 0.06], [4.0, 4.0, 1.0]);
        let pin = ("pin", [0.045, 0.045, 0.03], [1.0, 1.0, 1.0]);
        let m = model(&[housing, gear, pin]);
        assert_eq!(under(&m, &[]), ["gear", "pin", "housing"]);
        // A solid one is taken before what is behind it.
        assert_eq!(under(&m, &["housing"]), ["housing", "gear", "pin"]);
        assert_eq!(under(&m, &["gear"]), ["gear", "pin", "housing"]);
        // Glass over the solid pin: still the gear, which is nearer.
        assert_eq!(under(&m, &["pin"]), ["gear", "pin", "housing"]);
        // In two halves, a shaft standing out below: the shaft, though
        // nothing encloses it.
        let lid = ("lid", [0.0, 0.0, 0.09], [10.0, 10.0, 1.0]);
        let base = ("base", [0.0; 3], [10.0, 10.0, 1.0]);
        let m = model(&[lid, base, gear]);
        assert_eq!(under(&m, &[]), ["gear", "base", "lid"]);
        // Nothing inside: the housing, and a knob on it itself.
        assert_eq!(under(&model(&[housing]), &[]), ["housing"]);
        let knob = ("knob", [0.045, 0.045, 0.1], [1.0; 3]);
        assert_eq!(under(&model(&[housing, knob]), &[]), ["knob", "housing"]);
        // What sticks out behind is behind, not inside.
        let foot = ("foot", [0.045, 0.045, -0.02], [1.0; 3]);
        assert_eq!(under(&model(&[housing, foot]), &[]), ["housing", "foot"]);
        // Three much the same, apart: the front one.
        let row = [0.08, 0.04, 0.0].map(|z| [0.03, 0.03, z]);
        let m = model(&[
            ("near", row[0], [4.0, 4.0, 1.0]),
            ("mid", row[1], [3.9, 3.9, 1.0]),
            ("far", row[2], [4.0, 4.0, 1.0]),
        ]);
        assert_eq!(under(&m, &[]), ["near", "mid", "far"]);
        // Stacked, touching: a head over a washer over a plate.
        let head = ("head", [0.03, 0.03, 0.06], [4.0, 4.0, 4.0]);
        let washer = ("washer", [0.03, 0.03, 0.05], [4.0, 4.0, 1.0]);
        let plate = ("plate", [0.0; 3], [10.0, 10.0, 5.0]);
        let m = model(&[head, washer, plate]);
        assert_eq!(under(&m, &[]), ["head", "washer", "plate"]);
    }

    /// Glass is cut with no cap, so looking in at a cut picks the wall
    /// behind; a solid part's cap still picks nothing of it.
    #[test]
    fn a_see_through_bodys_cut_has_no_cap_to_pick() {
        let model = model_of(cube_mesh());
        let camera = view::frame(
            [0.0; 3],
            [0.01; 3],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.005; 3], 0.01);
        let half = ryucad::section::Plane::new([0.0, 0.0, 0.005], [0.0, 0.0, 1.0]).unwrap();
        let mut p = Picker::new(&model).with_sections(&[half]);
        let picked = |p: &Picker| p.pick(&pr, [400.0; 2], [200.0; 2]).map(|h| h.entity);
        assert_eq!(picked(&p), None);
        let bottom = Some(format!("p/f/{}", "04".repeat(16)));
        let key = ("p".to_owned(), "f".to_owned());
        for all in [true, false] {
            p.set_glass(&Arc::new(Glass {
                all,
                solid: Default::default(),
                through: (!all).then(|| key.clone()).into_iter().collect(),
            }));
            assert_eq!(picked(&p), bottom, "X-ray: {all}");
        }
        // Selected in X-ray, it is solid, and capped.
        p.set_glass(&Arc::new(Glass {
            all: true,
            solid: [key].into(),
            through: Default::default(),
        }));
        assert_eq!(picked(&p), None);
    }

    /// A plate of `n` × `n` quads in z = 0 over the unit square, one face,
    /// and under its middle, 0.1 below, `k` short edges and `k` vertices
    /// a few millimetres apart: hidden from above.
    fn plate_over_edges(n: u32, k: u32) -> WireMesh {
        let mut m = WireMesh {
            origin: [0.0; 3],
            chord: 0.0,
            angle: 0.0,
            positions: Vec::new(),
            corners: Vec::new(),
            triangles: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            faults: Vec::new(),
        };
        for j in 0..=n {
            for i in 0..=n {
                m.positions
                    .push([i as f32 / n as f32, j as f32 / n as f32, 0.0]);
            }
        }
        m.corners = (0..m.positions.len() as u32)
            .map(|i| (i, [0.0, 0.0, 1.0]))
            .collect();
        let at = |i: u32, j: u32| j * (n + 1) + i;
        for j in 0..n {
            for i in 0..n {
                let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                m.triangles.extend([[a, b, c], [a, c, d]]);
            }
        }
        m.faces.push(WireFace {
            name: [1; 16],
            corners: (0, m.corners.len() as u32),
            triangles: (0, m.triangles.len() as u32),
        });
        let mut r = seeded(5);
        let name = |i: u32, tag: u8| {
            let mut n = [tag; 16];
            n[..4].copy_from_slice(&i.to_be_bytes());
            n
        };
        for e in 0..k {
            let p = [0.497 + r() as f32 * 0.006, 0.497 + r() as f32 * 0.006, -0.1];
            let q = [p[0] + 0.001, p[1], -0.1];
            let base = m.positions.len() as u32;
            m.positions.extend([p, q]);
            m.edges.push((name(e, 2), vec![base, base + 1]));
            m.vertices.push((name(e, 3), base));
        }
        m
    }

    #[test]
    fn a_dense_mesh_from_afar_picks_in_few_triangle_tests() {
        // #1514's shape: from afar, thousands of hidden edges and vertices
        // within reach of the pointer, behind a face of 20,000 triangles.
        // Before the trees and the bound, each was a ray over every
        // triangle: 4 × 10^7 tests for one pick.
        let model = model_of(plate_over_edges(100, 1000));
        let picker = Picker::new(&model);
        let camera = view::frame(
            [0.0, 0.0, -0.1],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, -0.05], 0.8);
        let size = [400.0, 400.0];
        let n = pr.ndc([0.5, 0.5, 0.0]).unwrap();
        let px = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        let (points, curves) = picker.near(&pr, size, px, Filter::default(), Among::Every);
        assert!(
            points.len() > 500 && curves.len() > 500,
            "{} {}",
            points.len(),
            curves.len()
        );
        let before = triangle_tests();
        let hit = picker.pick(&pr, size, px).unwrap();
        let tested = triangle_tests() - before;
        assert_eq!(hit.kind, Target::Body(EntityKind::Face));
        assert!(tested <= 1_000_000, "{tested} triangle tests for one pick");
    }

    #[test]
    fn the_item_tree_visits_what_every_box_test_would() {
        // 5,000 small seeded boxes in the unit cube, and 200 seeded rays.
        let mut r = seeded(21);
        let boxes: Vec<Aabb> = (0..5000)
            .map(|_| {
                let p = [r(), r(), r()];
                (p, [p[0] + r() * 0.02, p[1] + r() * 0.02, p[2] + r() * 0.02])
            })
            .collect();
        let tree = Items::new(&boxes);
        let mut order = tree.order.clone();
        order.sort_unstable();
        assert_eq!(order, (0..5000).collect::<Vec<u32>>(), "every item once");
        for _ in 0..200 {
            let o = [r() * 3.0 - 1.0, r() * 3.0 - 1.0, r() * 3.0 - 1.0];
            let d = [r() - 0.5, r() - 0.5, r() - 0.5];
            let mut seen = Vec::new();
            tree.visit(
                |lo, hi| ray_enters(o, d, lo, hi).is_some(),
                |i| seen.push(i),
            );
            let visited = seen.len();
            seen.retain(|i| ray_enters(o, d, boxes[*i as usize].0, boxes[*i as usize].1).is_some());
            seen.sort_unstable();
            let all: Vec<u32> = (0..5000u32)
                .filter(|i| ray_enters(o, d, boxes[*i as usize].0, boxes[*i as usize].1).is_some())
                .collect();
            assert_eq!(seen, all);
            assert!(visited < 5000 / 4, "{visited} visited for {}", all.len());
        }
        assert!(Items::new(&[]).nodes.is_empty());
    }

    /// Waits for another thread's work, which takes a moment.
    fn until(what: &str, done: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !done() {
            assert!(start.elapsed().as_secs() < 60, "{what}: not in a minute");
            std::thread::yield_now();
        }
    }

    #[test]
    fn trees_outlive_pickers_and_go_with_their_meshes() {
        let mut model = model_of(soup(4, 50));
        let trees = MeshTrees::default();
        let a = Picker::new(&model).with_trees(&trees);
        let b = Picker::new(&model).with_trees(&trees);
        assert_ne!(a.id(), b.id(), "every picker its own id");
        let camera = view::frame(
            [0.0; 3],
            [1.0; 3],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5; 3], 0.9);
        a.pick(&pr, [300.0, 300.0], [150.0, 150.0]);
        b.pick(&pr, [300.0, 300.0], [150.0, 150.0]);
        assert_eq!(trees.len(), 1, "one mesh, one tree, built once");
        until("built ahead", || trees.waiting() == 0);
        drop((a, b));
        trees.prune();
        assert_eq!(trees.len(), 1, "the model still holds the mesh");
        model.meshes.clear();
        trees.prune();
        assert!(trees.is_empty());
    }

    #[test]
    fn the_trees_pick_what_a_scan_picks() {
        for seed in 1..=4 {
            let model = model_of(soup(seed, 600));
            let (fast, scan) = (Picker::new(&model), Picker::new(&model).scanning());
            let mut r = seeded(seed * 31);
            for view in [StandardView::Iso, StandardView::Top, StandardView::Front] {
                for projection in [
                    view::DEFAULT_PROJECTION,
                    ryucad::view::Projection::Orthographic { height: 1.5 },
                ] {
                    let camera = view::frame([0.0; 3], [1.0; 3], view, projection);
                    let pr = Projector::new(&camera, 1.0, [0.5; 3], 0.9);
                    let size = [300.0, 300.0];
                    for _ in 0..60 {
                        let px = [r() * size[0], r() * size[1]];
                        let all = Filter {
                            bodies: false,
                            ..Filter::default()
                        };
                        assert_eq!(
                            fast.pick_with(&pr, size, px, all),
                            scan.pick_with(&pr, size, px, all),
                            "seed {seed}, {view:?}, {px:?}"
                        );
                        assert_eq!(
                            fast.pick_all(&pr, size, px, all),
                            scan.pick_all(&pr, size, px, all)
                        );
                        let p = [r(), r(), r()];
                        assert_eq!(fast.hidden(&pr, p), scan.hidden(&pr, p));
                    }
                }
            }
        }
    }

    #[test]
    fn a_visible_edge_past_the_bound_of_hidden_ones_is_not_tried() {
        // Straight down (orthographic, so depth moves nothing on
        // screen): the plate over 40 hidden vertices, nearer the pointer
        // than a visible vertex beside the plate: past VISIBLE_TRIES hidden
        // ones, the hover falls through (design 1384), where a scan of
        // every candidate would have found it.
        let mut m = plate_over_edges(4, 0);
        let mut r = seeded(9);
        for v in 0..40u32 {
            let base = m.positions.len() as u32;
            m.positions.push([
                0.9995 - r() as f32 * 0.001,
                0.5 + (r() as f32 - 0.5) * 0.001,
                -0.1,
            ]);
            m.vertices.push(([v as u8 + 1; 16], base));
        }
        let base = m.positions.len() as u32;
        m.positions.push([1.004, 0.5, 0.0]);
        m.vertices.push(([200; 16], base));
        let model = model_of(m);
        let picker = Picker::new(&model);
        let camera = view::frame(
            [0.0, 0.0, -0.1],
            [1.0, 1.0, 0.0],
            StandardView::Top,
            ryucad::view::Projection::Orthographic { height: 1.2 },
        );
        let pr = Projector::new(&camera, 1.0, [0.5, 0.5, -0.05], 0.8);
        let size = [400.0, 400.0];
        let n = pr.ndc([0.999, 0.5, 0.0]).unwrap();
        let px = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
        let hit = picker.pick(&pr, size, px).unwrap();
        assert_eq!(hit.kind, Target::Body(EntityKind::Face), "{hit:?}");
        // Select other… still lists the visible vertex.
        let all = picker.pick_all(&pr, size, px, Filter::default());
        assert!(
            all.iter().any(|h| h.entity.ends_with(&"c8".repeat(16))),
            "{all:?}"
        );
    }

    #[test]
    fn picks_are_counted_and_checks_are_not() {
        let model = model_of(soup(6, 50));
        let picker = Picker::new(&model);
        let camera = view::frame(
            [0.0; 3],
            [1.0; 3],
            StandardView::Top,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5; 3], 0.9);
        let (size, px) = ([300.0, 300.0], [150.0, 150.0]);
        let before = picks();
        let hit = picker.pick_with(&pr, size, px, Filter::default());
        assert_eq!(picks(), before + 1);
        assert_eq!(picker.pick_check(&pr, size, px, Filter::default()), hit);
        assert_eq!(picks(), before + 1, "a check is no pick");
    }

    #[test]
    fn trees_are_built_by_another_thread_and_a_pick_needs_none_ready() {
        // #2474: however few trees are ready, a pick says the same, and
        // once they are this thread has built none.
        let mut model = Model::default();
        for part in 0..40u8 {
            let id = format!("p{part}");
            model.parts.insert(
                id.clone(),
                crate::core::model::Part::from_report(&serde_json::json!({"part": id})),
            );
            let body = WireBody {
                feature: "f".into(),
                hash: format!("h{part}"),
                mesh: Ok(soup(u64::from(part) + 1, 60)),
            };
            (model.meshes).insert((format!("p{part}"), "f".into()), Arc::new(body));
        }
        let camera = view::frame(
            [0.0; 3],
            [1.0; 3],
            StandardView::Iso,
            view::DEFAULT_PROJECTION,
        );
        let pr = Projector::new(&camera, 1.0, [0.5; 3], 0.9);
        let size = [300.0, 300.0];
        let scan = Picker::new(&model).scanning();
        let mut r = seeded(3);
        let pixels: Vec<[f64; 2]> = (0..20).map(|_| [r() * 300.0, r() * 300.0]).collect();
        let want: Vec<_> = pixels.iter().map(|px| scan.pick(&pr, size, *px)).collect();
        assert!(want.iter().flatten().count() > 5);
        // At once, with whatever is ready; the picks may build some here.
        let trees = MeshTrees::default();
        let picker = Picker::new(&model).with_trees(&trees);
        let got: Vec<_> = pixels
            .iter()
            .map(|px| picker.pick(&pr, size, *px))
            .collect();
        assert_eq!(got, want);
        // And none here when nothing is asked before they are ready.
        let before = trees_built();
        let trees = MeshTrees::default();
        let picker = Picker::new(&model).with_trees(&trees);
        assert_eq!(trees.len(), 40);
        until("every tree", || trees.waiting() == 0);
        let got: Vec<_> = pixels
            .iter()
            .map(|px| picker.pick(&pr, size, *px))
            .collect();
        assert_eq!(got, want);
        assert_eq!(trees_built(), before, "built by the thread that picks");
    }

    /// `n`³ cubes face to face, every seventh twice in the same place.
    fn blocks(n: usize) -> Picker {
        use serde_json::json;
        let mut occurrences = Vec::new();
        for i in 0..n * n * n {
            let at = [i % n, i / n % n, i / n / n].map(|k| k as f64 * 0.01);
            for twin in 0..=usize::from(i % 7 == 0) {
                occurrences.push(json!({"path": format!("c{i}x{twin}"), "part": "cube",
                    "solids": [{"solid": "s", "hash": "h"}],
                    "pose": {"origin_m": at, "z": [0, 0, 1], "x": [1, 0, 0]}}));
            }
        }
        let mut model = Model::default();
        let want = model.apply_part(&json!({"part": "row", "revision": "r", "kind": "assembly",
            "features": [], "solids": [], "occurrences": occurrences}));
        model.ask(want);
        let mut mesh = cube_mesh();
        mesh.vertices = (0..8).map(|i| ([i as u8 + 10; 16], i)).collect();
        mesh.edges = [(0, 1), (1, 3), (3, 7), (7, 5), (4, 0), (2, 6)]
            .iter()
            .enumerate()
            .map(|(i, (a, b))| ([i as u8 + 20; 16], vec![*a, *b]))
            .collect();
        let body = WireBody {
            feature: "c0x0/s".into(),
            hash: "h".into(),
            mesh: Ok(mesh),
        };
        assert!(model.take_mesh("row", body));
        Picker::new(&model)
    }

    /// Looking at `blocks(n)` from `view`.
    fn blocks_seen(
        n: usize,
        view: StandardView,
        projection: ryucad::view::Projection,
    ) -> Projector {
        let s = n as f64 * 0.01;
        let camera = view::frame([0.0; 3], [s; 3], view, projection);
        Projector::new(&camera, 1.0, [s / 2.0; 3], s)
    }

    #[test]
    fn leaving_bodies_out_changes_no_answer() {
        // Against every body asked alone (#2537): the face along a ray,
        // where touching and doubled faces are met at one distance, and
        // what is near the pointer, in its order; whole, then cut.
        let mut picker = blocks(6);
        let plane = ryucad::section::Plane {
            normal: [1.0, 0.0, 0.0],
            origin_m: [0.033, 0.0, 0.0],
        };
        let size = [300.0, 300.0];
        let mut r = seeded(5);
        for cut in [vec![], vec![plane]] {
            picker.cut = cut;
            let (mut met, mut close) = (0, 0);
            for view in [
                StandardView::Iso,
                StandardView::Top,
                StandardView::Front,
                StandardView::Right,
            ] {
                for projection in [
                    view::DEFAULT_PROJECTION,
                    ryucad::view::Projection::Orthographic { height: 0.08 },
                ] {
                    let pr = blocks_seen(6, view, projection);
                    for _ in 0..25 {
                        let px = [r() * size[0], r() * size[1]];
                        let (o, d) = pr.ray(to_ndc(px, size));
                        let alone: Vec<_> = (0..picker.bodies.len())
                            .filter_map(|i| picker.face_along(o, d, Among::Body(i)))
                            .collect();
                        // The first cap, or the first of the nearest.
                        let want = alone
                            .iter()
                            .find(|f| f.1.is_empty())
                            .or_else(|| alone.iter().reduce(|a, b| if b.0 < a.0 { b } else { a }));
                        assert_eq!(picker.face_along(o, d, Among::Every).as_ref(), want);
                        met += alone.len();
                        let of = |among| {
                            let (p, c) = picker.near(&pr, size, px, Filter::default(), among);
                            [p, c].map(|l| {
                                (l.into_iter())
                                    .map(|(n, s)| (n.key, n.entity, n.point, s))
                                    .collect::<Vec<_>>()
                            })
                        };
                        let mut want = [vec![], vec![]];
                        for i in 0..picker.bodies.len() {
                            let one = of(Among::Body(i));
                            want.iter_mut().zip(one).for_each(|(w, o)| w.extend(o));
                        }
                        let all = of(Among::Every);
                        close += all[0].len() + all[1].len();
                        assert_eq!(all, want);
                    }
                }
            }
            assert!(met > 300 && close > 500, "{met} {close}");
        }
    }

    #[test]
    fn rv_near_is_mains() {
        use crate::core::sketch::{Curve, Dot, Drawing};
        use ryucad::sketch_view::EntityState;
        use serde_json::json;
        let (mut many, mut all, mut none) = ([0u64; 2], 0u64, 0u64);
        for seed in 0..40u64 {
            let mut r = seeded(seed * 31 + 5);
            let mut nat = |n: usize| (r() * n as f64) as usize;
            // Bodies of three meshes, turned, some on top of each other,
            // some with their points snapped to a grid, so many are as far.
            let n = 20 + nat(60);
            let mut occurrences = Vec::new();
            for i in 0..n {
                let at = [nat(5), nat(5), nat(5)].map(|k| k as f64 * 0.4);
                let (z, x) = match nat(4) {
                    0 => ([0.6, 0.0, 0.8], [0.8, 0.0, -0.6]),
                    1 => ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
                    _ => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
                };
                for twin in 0..=usize::from(nat(3) == 0) {
                    occurrences.push(json!({"path": format!("c{i}x{twin}"), "part": "cube",
                        "solids": [{"solid": "s", "hash": format!("h{}", i % 3)}],
                        "pose": {"origin_m": at, "z": z, "x": x}}));
                }
            }
            let mut model = Model::default();
            let want = model.apply_part(&json!({"part": "row", "revision": "r", "kind": "assembly",
                "features": [], "solids": [], "occurrences": occurrences}));
            model.ask(want);
            for h in 0..3 {
                let mut mesh = soup(seed * 3 + h, 40 + nat(400));
                if h == 0 {
                    for p in &mut mesh.positions {
                        *p = p.map(|x| (x * 4.0).round() / 4.0);
                    }
                }
                let body = WireBody { feature: format!("c{h}x0/s"), hash: format!("h{h}"), mesh: Ok(mesh) };
                assert!(model.take_mesh("row", body));
            }
            let mut picker = Picker::new(&model);
            let mut r = seeded(seed + 900);
            let mut at = || [r() * 2.0, r() * 2.0, r() * 2.0];
            for s in 0..3 {
                let d = Drawing {
                    revision: "r".into(),
                    curves: (0..30)
                        .map(|i| Curve {
                            entity: format!("l{i}"),
                            ty: "line",
                            construction: false,
                            state: EntityState::Under,
                            points: (0..3).map(|_| at()).collect(),
                        })
                        .collect(),
                    dots: (0..30)
                        .map(|i| Dot { entity: format!("p{i}"), state: EntityState::Under, at: at() })
                        .collect(),
                    labels: Vec::new(),
                };
                picker.sketches.push((("row".into(), format!("sk{s}")), Arc::new(d)));
            }
            for i in 0..40 {
                let dot = (i % 2 == 0).then(&mut at);
                picker.marks.push(Mark {
                    reference: format!("row/d{i}"),
                    part: "row".into(),
                    feature: format!("d{i}"),
                    kind: if i % 2 == 0 { "point" } else { "axis" },
                    lines: if i % 2 == 0 { vec![] } else { (0..3).map(|_| (vec![at(), at()], false)).collect() },
                    square: None,
                    dot,
                    label: [0.0; 3],
                    axes: false,
                });
            }
            if seed % 3 == 0 {
                picker.cut = vec![ryucad::section::Plane { normal: [0.6, 0.0, 0.8], origin_m: [1.0, 1.0, 1.0] }];
            }
            let keys: Vec<BodyKey> = picker.bodies.iter().map(|b| b.key.clone()).collect();
            if seed % 4 == 1 {
                picker.set_glass(&Arc::new(Glass {
                    through: keys.iter().step_by(3).cloned().collect(),
                    ..Glass::default()
                }));
            }
            let mut r = seeded(seed + 77);
            for view in [StandardView::Iso, StandardView::Top, StandardView::Right, StandardView::Front] {
                for projection in [view::DEFAULT_PROJECTION, ryucad::view::Projection::Orthographic { height: 3.0 }] {
                    // From outside, close up, and from among the bodies.
                    for half in [1.3, 0.3, 0.05] {
                        let camera = view::frame([1.3 - half; 3], [1.3 + half; 3], view, projection);
                        let pr = Projector::new(&camera, 1.0, [1.3; 3], 2.6);
                        for side in [60.0, 300.0, 1200.0] {
                            for k in 0..4 {
                                let size = [side, side];
                                let px = [r() * side, r() * side];
                                let filter = Filter {
                                    edges: k != 1,
                                    vertices: k != 2,
                                    sketches: k != 3,
                                    datums: k != 1,
                                    ..Filter::default()
                                };
                                let among = match k {
                                    0 | 3 => Among::Every,
                                    1 => Among::Solid,
                                    _ => Among::Body((r() * keys.len() as f64) as usize),
                                };
                                let (p, c) = picker.near_main(&pr, size, px, filter, among);
                                let (np, nc) = picker.near(&pr, size, px, filter, among);
                                for (curves, old, new) in [(false, p, np), (true, c, nc)] {
                                    let show = |v: Candidates| -> Vec<_> {
                                        v.into_iter().map(|(n, s)| (n.key.clone(), n.entity.clone(), n.point, s, format!("{:?}", n.hit(None)))).collect()
                                    };
                                    let mut old: Vec<_> = old.into_iter().map(|(n, s)| {
                                        let d = n.px;
                                        let n = Near { point: n.point, entity: n.entity, key: n.key, kind: n.kind };
                                        (d, (n.key.clone(), n.entity.clone(), n.point, s, format!("{:?}", n.hit(None))))
                                    }).collect();
                                    let whole: Vec<_> = old.iter().map(|x| x.1.clone()).collect();
                                    assert!(show(new) == whole, "seed {seed} the whole list, curves {curves}");
                                    all += 1;
                                    none += u64::from(whole.is_empty());
                                    many[usize::from(curves)] += u64::from(whole.len() > 2 * VISIBLE_TRIES);
                                    // As main's `first_visible` sorts and cuts them.
                                    old.sort_by(|a, b| a.0.total_cmp(&b.0));
                                    let first: Vec<_> = old.into_iter().take(VISIBLE_TRIES).map(|x| x.1).collect();
                                    let tried = show(picker.nearest_of(&pr, size, px, filter, among, curves));
                                    assert!(tried == first, "seed {seed} what is tried, curves {curves}");
                                }
                            }
                        }
                    }
                }
            }
        }
        println!("RV {all} lists, {none} empty, over 64 long: {many:?}");
        assert!(many.iter().all(|m| *m > 200));
    }

    #[test]
    fn what_is_tried_is_the_nearest_of_all_that_is_near() {
        // #2537: what a pick tries is what the whole list, sorted, begins
        // with, in views so small that hundreds lie within reach, many at
        // one distance (each block of a row behind another); whole, then cut.
        let mut picker = blocks(6);
        let plane = ryucad::section::Plane {
            normal: [1.0, 0.0, 0.0],
            origin_m: [0.033, 0.0, 0.0],
        };
        let mut r = seeded(6);
        for cut in [vec![], vec![plane]] {
            picker.cut = cut;
            let mut more = [0, 0];
            for view in [StandardView::Iso, StandardView::Top, StandardView::Right] {
                for projection in [
                    view::DEFAULT_PROJECTION,
                    ryucad::view::Projection::Orthographic { height: 0.08 },
                ] {
                    let pr = blocks_seen(6, view, projection);
                    for side in [30.0, 80.0, 200.0] {
                        for _ in 0..12 {
                            let size = [side, side];
                            let px = [r() * side, r() * side];
                            let every = Filter::default();
                            let (points, edges) = picker.near(&pr, size, px, every, Among::Every);
                            for (curves, all) in [(false, points), (true, edges)] {
                                let of = |v: Candidates| -> Vec<_> {
                                    (v.into_iter())
                                        .map(|(n, s)| (n.key, n.entity, n.point, s))
                                        .collect()
                                };
                                let mut want = of(all);
                                more[usize::from(curves)] +=
                                    usize::from(want.len() > 2 * VISIBLE_TRIES);
                                let away = |s: [f64; 2]| {
                                    let (x, y) = (s[0] - px[0], s[1] - px[1]);
                                    (x * x + y * y).sqrt()
                                };
                                want.sort_by(|a, b| away(a.3).total_cmp(&away(b.3)));
                                want.truncate(VISIBLE_TRIES);
                                let tried =
                                    picker.nearest_of(&pr, size, px, every, Among::Every, curves);
                                assert_eq!(of(tried), want);
                            }
                        }
                    }
                }
            }
            assert!(more.iter().all(|m| *m > 20), "{more:?} held many more");
        }
    }

    #[test]
    fn a_pick_among_many_bodies_looks_at_few() {
        let n = 22;
        let picker = blocks(n);
        assert!(picker.bodies.len() > 12_000);
        let size = [900.0, 900.0];
        for view in [StandardView::Iso, StandardView::Top, StandardView::Right] {
            let pr = blocks_seen(n, view, view::DEFAULT_PROJECTION);
            let before = boxes_looked_at();
            assert!(picker.pick(&pr, size, [450.0, 450.0]).is_some());
            let looked = boxes_looked_at() - before;
            // At a corner of the front blocks: 64 rays say what shows, each
            // down a seam of four stacks.
            assert!(looked < 8_000, "{looked} boxes from {view:?}");
        }
    }
}
