//! The viewport: the 3D view with navigation, hover and picking. A click
//! sets this window's selection through the daemon; everyone's selections
//! and highlights are painted over the model in their colours.

use crate::core::compare::FaceMark;
use crate::core::cube::{Cube, Hit as CubeHit};
use crate::core::glass::Glass;
use crate::core::model::BodyKey;
use crate::core::nav::{Buttons, Gesture, Modifiers, Nav, Projector};
use crate::core::pick::{Drawn, Hit, Picker, Place};
use crate::core::workspace::Workspace;
use crate::ui::icon::Icon;
use crate::ui::scene::{self, DrawList, PaintedBodies, PaintedFace, Scene, linear};
use crate::ui::style::{self, Rgb};
use eframe::egui::{self, PointerButton, Sense};
use eframe::{egui_wgpu, wgpu};
use ryucad::live::SelectMode;
use ryucad::mesh::WireBody;
use ryucad::sketch_view::ConstraintState;
use ryucad::view::{self, Camera, Projection, StandardView};
use std::sync::Arc;

/// A mate frame's name (`a` or `b`) and where its origin is.
pub type FrameName = (String, [f64; 3]);

/// What the window's viewport keeps between frames.
pub struct View {
    pub nav: Nav,
    /// Draw B-rep edges (`display.edges`).
    pub edges: bool,
    /// Draw sketches (`display.sketches`).
    pub sketches: bool,
    /// Draw datums, paths and helices (`display.datums`).
    pub datums: bool,
    /// Draw tapped holes' cosmetic threads (`display.threads`).
    pub threads: bool,
    /// Draw annotations' pins (`display.annotations`).
    pub annotations: bool,
    /// Draw uncertainty marks (`display.assumptions`).
    pub assumptions: bool,
    /// Draw the navigation cube (`display.nav_cube`), the axis triad
    /// (`display.triad`) and the origin's axes and planes
    /// (`display.origin`).
    pub cube: bool,
    pub triad: bool,
    pub origin: bool,
    /// The spacebar view selector, while open.
    pub selector: Option<crate::core::views::Selector>,
    /// What of the cube the pointer is over.
    pub cube_hover: Option<CubeHit>,
    /// The frame's time in seconds, for turns.
    now: f64,
    /// The window's look (`ui.style`) and contrast (`ui.contrast`), for
    /// the background and the panels' colours.
    pub look: crate::ui::style::Look,
    pub contrast: crate::ui::style::Contrast,
    /// The feature chosen in the tree: its body is painted.
    pub chosen: Option<BodyKey>,
    /// Entities a merge conflict concerns, shown from the conflict panel.
    pub marked: Vec<String>,
    pub hover: Option<Hit>,
    /// Where the viewport was last drawn, in points.
    pub rect: egui::Rect,
    /// The viewport was under the pointer when last drawn.
    hovered: bool,
    /// The viewport has the keyboard (F6 or a click: `core::focus`): its
    /// own keys work wherever the pointer is.
    pub focused: bool,
    /// The viewport's commands whose keys were pressed over it, taken
    /// from the frame's input ([`View::take_keys`]).
    tabs: Vec<&'static str>,
    /// The Move tool's value field takes the keyboard next frame (after a
    /// drag or a click on a handle).
    pub mover_focus: bool,
    /// The viewport's commands' keys (`view.hide_under`, `view.show_under`,
    /// `view.show_all`, and with its keyboard the arrows and + and -),
    /// from the window's keymap.
    pub keys: Vec<(egui::KeyboardShortcut, &'static str)>,
    /// The Markup bar's keys (`markup.*`, its own scope), from the
    /// window's keymap: taken while the bar is open, wherever the pointer
    /// is ([`View::take_keys`]).
    pub markup_keys: Vec<(egui::KeyboardShortcut, &'static str)>,
    /// The Markup bar is open (the workspace's, as last drawn).
    pub marking: bool,
    /// The text mark being typed takes the keyboard next frame.
    pub markup_text_focus: bool,
    /// The Markup bar's commands whose keys were pressed, for the window
    /// to run.
    pub markup_pressed: Vec<&'static str>,
    /// The window's commands as this frame shows them, for the context
    /// menu.
    pub commands: crate::ui::commands::Shown,
    /// A command a context menu chose, with its target: the window runs
    /// it once the frame is drawn.
    pub ran: Option<(&'static str, Option<String>)>,
    /// The model prepared for picking (tests clear it to time a rebuild).
    pub picker: Option<Picker>,
    /// The model generation and whether sketches were shown, when the
    /// picker was made.
    picked_at: (u64, bool, bool),
    /// How many times the picker was made anew ([`View::picker_builds`]).
    picker_builds: u64,
    /// Every mesh's picking trees, kept across pickers (#1506).
    trees: crate::core::pick::MeshTrees,
    /// What the hover last picked, and what that pick read (#1506): a
    /// frame that would read the same picks nothing.
    hovered_at: Option<(HoverAt, Option<Hit>)>,
    /// Where the last plain click in X-ray was, for one more there.
    step: Option<Step>,
    /// The point vertex positions are relative to on the GPU.
    reference: Option<[f64; 3]>,
    scene: Option<Scene>,
    /// What the selections, highlights and lit lists paint, as last
    /// worked out ([`View::ask`]).
    asked: Option<Asked>,
    /// What is drawn see-through, as last worked out ([`View::glass`]).
    glass: Option<GlassFor>,
    /// How many times the painted instances' bodies were found.
    paint_finds: u64,
    texture: Option<egui::TextureId>,
    /// The camera has framed the whole model once: loading finished, or
    /// the person moved the camera first.
    framed: bool,
    /// The first framing under way, while the model loads (#2465).
    landing: Option<Landing>,
    /// How much of it a frame does ([`LANDING_WORK`]; tests do less, or
    /// none).
    pub landing_work: usize,
    /// Each mesh's few points that frame it as the camera looks.
    framers: Framers,
    pivot: Option<[f64; 3]>,
    /// What a Shift+two-finger orbit on a trackpad turns about, from when
    /// the fingers go down until they lift.
    finger_pivot: Option<[f64; 3]>,
    /// What the context menu was opened on.
    menu: Option<Hit>,
    /// An instance being dragged: its assembly, the instance, and the
    /// point grabbed, which follows the pointer across the plane through
    /// it facing the camera.
    grab: Option<(String, String, [f64; 3])>,
    /// A handle being dragged: a section plane's, or a new explode step's.
    handle: Option<Handle>,
    /// The orbit or pan a drag is making, to glide on when let go.
    dragging: Option<Gesture>,
    /// What a click picks: the selection filter.
    pub filter: crate::core::pick::Filter,
    /// Where the context menu was opened, in the viewport's pixels.
    menu_at: Option<[f64; 2]>,
    /// The comment box, while it is open.
    pub composing: Option<crate::core::annotations::Compose>,
    /// Select other…'s list, while open.
    pub others: Option<Others>,
    /// What the pointer has rested on, and since when (seconds): its
    /// tooltip waits [`HOVER_TIP`].
    hover_since: Option<(String, f64)>,
    /// The Tree tile's search, filters, open rows and keyboard row.
    pub tree: crate::core::tree::Tree,
    /// `tree.find` was run: the tree's search takes the keyboard.
    pub tree_find: bool,
    /// The tree's rows take the keyboard next frame.
    pub tree_take_focus: bool,
    /// The widget over the tree's rows, when the tree is drawn: while it
    /// has the keyboard, unmodified window keys are its.
    pub tree_focus: Option<egui::Id>,
    /// The row whose context menu the keyboard opened, while it is open.
    pub tree_menu: Option<String>,
    /// `tree_menu` was just set: its row opens the menu when next drawn.
    pub tree_menu_opening: bool,
    /// What the last Expand all or Expand below left closed, said under
    /// the tree's filters until the tree is next opened or closed.
    pub tree_note: Option<String>,
    /// A row to bring into view when the tree is next drawn (its id): the
    /// palette's choice (#782).
    pub tree_reveal: Option<String>,
    /// The way down to the body right-clicked, for its menu's Open.
    pub way: Option<Vec<String>>,
    /// Find in tree's occurrence path (or `<part>/<feature>`) and when it
    /// was asked, in seconds: sought each frame the tree is drawn until
    /// its own row is there (#1272).
    pub tree_seek: Option<(String, f64)>,
    /// The tree's shown rows, kept while its rows and state are
    /// unchanged (#1503).
    pub tree_shown: crate::core::tree::ShownCached,
    /// The dimension lines' labels as last drawn (Measure's, a shown
    /// clearance's), and where, in points: each clear of the others
    /// (#1252).
    pub dimension_labels: Vec<(String, egui::Rect)>,
    /// An explode's dashed lines, kept between frames.
    pub trails: crate::core::explode::Trails,
}

/// How long the pointer rests on an entity before its tooltip shows,
/// in seconds.
pub const HOVER_TIP: f64 = 0.4;

/// Select other…'s list: every entity along the ray where the context
/// menu was opened, nearest first, and the one the pointer is on, which
/// is pre-highlighted.
#[derive(Clone, Debug, PartialEq)]
pub struct Others {
    /// Where the list opens, in points.
    pub at: egui::Pos2,
    pub hits: Vec<Hit>,
    pub hovered: Option<usize>,
}

/// What a handle drag moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Section,
    Step,
    /// The Move tool's arrows and rings.
    Mover,
}

/// What the hover's pick reads (#1506, design 1384): the pointer, the
/// viewport's size, the camera, the picker (its id moves with the
/// model, its meshes, sections, sketches and datums shown) and the
/// selection filter.
#[derive(Clone, Debug, PartialEq)]
struct HoverAt {
    px: [f64; 2],
    size: [f64; 2],
    camera: Camera,
    picker: u64,
    filter: crate::core::pick::Filter,
    /// The body a click again came to ([`Step`]), picked alone.
    body: Option<BodyKey>,
}

/// A plain click in X-ray, and the bodies under it: clicking again
/// without moving takes the next (#2527), round to the first.
struct Step {
    px: [f64; 2],
    size: [f64; 2],
    camera: Camera,
    /// [`crate::core::pick::Picker::under`] there.
    under: Vec<BodyKey>,
    now: usize,
    /// What it selected: selecting anything else ends it.
    entity: String,
}

/// How far the pointer may drift, in points, and still be where it was.
const STEP_DRIFT: f64 = 3.0;

/// The points of meshes that frame them from one direction
/// (`view::framing_points`): a few hundred of a mesh's thousands, in its
/// own frame, kept by the mesh and the turn of the occurrences that
/// show it, so occurrences turned alike share them (#1505).
#[derive(Default)]
struct Framers {
    /// The direction they are for, unit back (towards the eye) and up.
    toward: Option<([f64; 3], [f64; 3])>,
    /// Each mesh's points, with the mesh: held, so the key's address is
    /// never another mesh's.
    by_mesh: std::collections::HashMap<FramerKey, Framed>,
}

/// A mesh by its address (the entry holds it) and an occurrence's turn
/// (its pose's axes), bit for bit.
type FramerKey = (usize, [u64; 9]);

impl Framers {
    /// Looks back along `back` with `up`: from another direction, every
    /// mesh is framed again.
    fn face(&mut self, back: [f64; 3], up: [f64; 3]) {
        if !self
            .toward
            .is_some_and(|(b, u)| same_way(b, back) && same_way(u, up))
        {
            *self = Framers {
                toward: Some((back, up)),
                by_mesh: Default::default(),
            };
        }
    }
}

fn framer_key(mesh: &Arc<WireBody>, pose: &crate::core::model::Pose) -> FramerKey {
    let mut turn = [0u64; 9];
    for (k, a) in [pose.x, pose.y, pose.z].iter().enumerate() {
        for j in 0..3 {
            turn[k * 3 + j] = a[j].to_bits();
        }
    }
    (Arc::as_ptr(mesh) as usize, turn)
}

/// A mesh, held, and its points that frame it.
type Framed = (Arc<WireBody>, Vec<[f64; 3]>);

/// The points of a mesh (`points`, in its own frame) that frame it
/// where `pose` places it, as a camera looks back along `back` with `up`:
/// the extremes along the model's axes as well as the hulls, so the box
/// (and the target `view::frame_along` takes from it) is the one all its
/// points make, however it is turned.
fn frame_mesh(
    points: &[[f64; 3]],
    pose: &crate::core::model::Pose,
    back: [f64; 3],
    up: [f64; 3],
) -> Vec<[f64; 3]> {
    let world = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|e| pose.unturn(e));
    view::framing_points_in(points, pose.unturn(back), pose.unturn(up), world)
}

/// The first framing of a model as it loads (#2465): each frame does at
/// most [`LANDING_WORK`] of it on the window's own thread, as the workers
/// may be waiting for a core the daemon's meshing has. It goes in rounds
/// ([`Round`]), each over the bodies drawn, and moves the camera once a
/// round ends: always to a view of all that was drawn, never of part.
struct Landing {
    /// The picker whose bodies the round is over, or was.
    picker: u64,
    /// The camera it began from: every fit starts there, so the last one
    /// doesn't depend on how many came before it.
    from: Camera,
    /// The camera it last left: any other is someone else's, and the
    /// framing begins again from that.
    left: Camera,
    round: Option<Round>,
    /// Rounds begun and not ended since one ended: the picker changed
    /// under them. Each doubles what a frame may do, so one ends however
    /// often bodies come.
    cut: u32,
    /// The camera moved since the session last heard of it.
    unshared: bool,
}

impl Landing {
    fn new(from: &Camera) -> Landing {
        Landing {
            picker: 0,
            from: from.clone(),
            left: from.clone(),
            round: None,
            cut: 0,
            unshared: false,
        }
    }
}

/// One framing of every body drawn, a few in each frame. First the bodies
/// that reach furthest each way are found by their boxes and framed. Then
/// every other body whose box lies within what those reach is left out:
/// it can't change the view. The rest, few in a large model, are framed.
struct Round {
    /// Unit back (towards the eye) and up, as the camera looks.
    back: [f64; 3],
    up: [f64; 3],
    /// The bodies looked at so far, in this pass over them.
    next: usize,
    /// In the first pass, the furthest body along each of [`Round::ways`].
    ways: [[f64; 3]; WAYS],
    furthest: [(f64, usize); WAYS],
    /// In the second, what the furthest bodies reach.
    reach: Option<Reach>,
    /// Bodies to frame next, and their meshes' points: framed together, so
    /// the outcome doesn't depend on where a frame ended.
    chosen: (Vec<usize>, usize),
    /// The points that frame the bodies framed so far.
    points: Vec<[f64; 3]>,
    /// How many bodies it framed.
    framed: usize,
    /// The meshes it framed: the others it keeps no points of.
    used: std::collections::HashSet<FramerKey>,
}

/// Eight ways about each of the two planes the eye's distance is set in
/// (six shared, or opposite, are counted twice), and both ways along the
/// model's axes.
const WAYS: usize = 22;

/// Corners kept of the outline of what is framed, in each plane.
const SIDES: usize = 12;

/// Bodies a round frames together, and the mesh points past which it
/// frames fewer: what it knows to be filled grows after each.
const ROUND_CHUNK: (usize, usize) = (16, 4096);

/// What that costs besides its bodies, in [`LANDING_WORK`]'s measure.
const REACH_WORK: usize = 256;

/// How far the box `lo`..`hi` reaches along `way`.
fn support(way: &[f64; 3], lo: &[f64; 3], hi: &[f64; 3]) -> f64 {
    (0..3)
        .map(|k| (way[k] * lo[k]).max(way[k] * hi[k]))
        .sum::<f64>()
}

/// How many mesh points `body` has.
fn points_in(body: &Drawn) -> usize {
    body.mesh.mesh.as_ref().map_or(0, |m| m.positions.len())
}

/// The half spaces (a unit way, and how far along it) whose common part
/// some points are known to fill, as the camera sees them: a box within
/// all of them changes neither the hulls nor the box that set the view.
/// None of them where there are no points, and that holds nothing.
struct Reach(Vec<([f64; 3], f64)>);

impl Reach {
    /// Of `points`, along `ways` ([`Round::ways`]).
    fn of(points: &[[f64; 3]], ways: &[[f64; 3]; WAYS]) -> Reach {
        if points.is_empty() {
            return Reach(Vec::new());
        }
        let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let far = |way: &[f64; 3]| {
            let at = |p: &&[f64; 3]| dot(p, way);
            points
                .iter()
                .max_by(|a, b| at(a).total_cmp(&at(b)))
                .expect("a body has points")
        };
        let ends: Vec<f64> = ways[16..].iter().map(|w| dot(far(w), w)).collect();
        // Rounding along a shared face or edge isn't reach.
        let slack = ends.iter().sum::<f64>().abs() * 1e-12;
        let mut within: Vec<([f64; 3], f64)> = ways[16..].iter().copied().zip(ends).collect();
        // In each plane, the outline of the points, its corners cut off
        // where that loses least until few are left: still filled.
        for plane in [0, 8] {
            let axes = (ways[plane], ways[plane + 2]);
            let seen: Vec<[f64; 2]> = points
                .iter()
                .map(|p| [dot(p, &axes.0), dot(p, &axes.1)])
                .collect();
            let mut corners: Vec<[f64; 2]> = view::hull2(&seen).iter().map(|i| seen[*i]).collect();
            let area = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
                (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
            };
            while corners.len() > SIDES {
                let n = corners.len();
                let lost =
                    |i: usize| area(corners[(i + n - 1) % n], corners[i], corners[(i + 1) % n]);
                let least = (0..n).min_by(|a, b| lost(*a).total_cmp(&lost(*b)));
                corners.remove(least.expect("more than none"));
            }
            for i in 0..corners.len() {
                let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
                let d = [b[0] - a[0], b[1] - a[1]];
                let n = (d[0] * d[0] + d[1] * d[1]).sqrt();
                if n <= slack {
                    continue;
                }
                // Outwards, the corners going round anticlockwise.
                let out = [d[1] / n, -d[0] / n];
                let way = [0, 1, 2].map(|k| out[0] * axes.0[k] + out[1] * axes.1[k]);
                within.push((way, out[0] * a[0] + out[1] * a[1]));
            }
        }
        within.iter_mut().for_each(|w| w.1 += slack);
        Reach(within)
    }

    fn holds(&self, lo: &[f64; 3], hi: &[f64; 3]) -> bool {
        !self.0.is_empty() && self.0.iter().all(|(way, to)| support(way, lo, hi) <= *to)
    }
}

impl Round {
    fn new(from: &Camera) -> Round {
        let (back, up) = (unit(sub(from.eye, from.target)), unit(from.up));
        let right = unit(cross(up, back));
        let up_ = cross(back, right);
        let mut ways = [[0.0; 3]; WAYS];
        for (plane, across) in [right, up_].into_iter().enumerate() {
            // Anticlockwise from `across` to `back`.
            let r = core::f64::consts::FRAC_1_SQRT_2;
            let turns = [
                [1.0, 0.0],
                [r, r],
                [0.0, 1.0],
                [-r, r],
                [-1.0, 0.0],
                [-r, -r],
                [0.0, -1.0],
                [r, -r],
            ];
            for (i, t) in turns.into_iter().enumerate() {
                ways[plane * 8 + i] = [0, 1, 2].map(|k| t[0] * across[k] + t[1] * back[k]);
            }
        }
        for k in 0..3 {
            ways[16 + 2 * k][k] = 1.0;
            ways[17 + 2 * k][k] = -1.0;
        }
        Round {
            back,
            up,
            next: 0,
            ways,
            furthest: [(f64::NEG_INFINITY, 0); WAYS],
            reach: None,
            chosen: Default::default(),
            points: Vec::new(),
            framed: 0,
            used: Default::default(),
        }
    }

    /// Goes on over the `n` bodies `body` gives until `work` is spent (one
    /// body at least, unless it is none). Whether it has ended.
    fn work<'a>(
        &mut self,
        framers: &mut Framers,
        n: usize,
        body: impl Fn(usize) -> Drawn<'a>,
        work: usize,
    ) -> bool {
        framers.face(self.back, self.up);
        let mut spent = 0;
        while self.reach.is_none() && spent < work {
            if self.next < n {
                let b = body(self.next);
                // One without points draws nothing, wherever it is.
                let furthest = match points_in(&b) {
                    0 => &mut [][..],
                    _ => &mut self.furthest[..],
                };
                for (way, far) in self.ways.iter().zip(furthest) {
                    let to = support(way, &b.lo, &b.hi);
                    if to > far.0 {
                        *far = (to, self.next);
                    }
                }
                self.next += 1;
                spent += 1;
                continue;
            }
            self.next = 0;
            let mut first: Vec<usize> = self.furthest.iter().map(|f| f.1).collect();
            first.sort_unstable();
            first.dedup();
            if n > 0 {
                spent += self.frame(framers, first.into_iter().map(&body));
            }
            self.reach = Some(Reach::of(&self.points, &self.ways));
        }
        while let Some(reach) = &self.reach
            && spent < work
            && self.next < n
        {
            let b = body(self.next);
            let points = points_in(&b);
            if points > 0 && !reach.holds(&b.lo, &b.hi) {
                self.chosen.0.push(self.next);
                self.chosen.1 += points;
                spent += PLACING_WORK;
            }
            self.next += 1;
            spent += 1;
            let (many, points) = ROUND_CHUNK;
            if self.chosen.0.len() >= many || self.chosen.1 >= points || self.next == n {
                let chosen = std::mem::take(&mut self.chosen).0;
                if !chosen.is_empty() {
                    spent += self.frame(framers, chosen.into_iter().map(&body)) + REACH_WORK;
                    self.reach = Some(Reach::of(&self.points, &self.ways));
                }
            }
        }
        let ended = self.reach.is_some() && self.next >= n;
        if ended {
            framers.by_mesh.retain(|k, _| self.used.contains(k));
        }
        ended
    }

    /// Frames `bodies`; the mesh points that took.
    fn frame<'a>(
        &mut self,
        framers: &mut Framers,
        bodies: impl Iterator<Item = Drawn<'a>>,
    ) -> usize {
        let mut read = 0;
        let mut placed = Vec::new();
        for b in bodies {
            let k = framer_key(b.mesh, &b.pose);
            framers.by_mesh.entry(k).or_insert_with(|| {
                let points = crate::core::pick::mesh_points(b.mesh);
                read += points.len();
                let few = frame_mesh(&points, &b.pose, self.back, self.up);
                (Arc::clone(b.mesh), few)
            });
            self.used.insert(k);
            self.framed += 1;
            placed.push((k, b.pose));
        }
        if !placed.is_empty() {
            let at: Vec<(&[[f64; 3]], crate::core::model::Pose)> = placed
                .iter()
                .map(|(k, pose)| (framers.by_mesh[k].1.as_slice(), *pose))
                .collect();
            for chunk in at.chunks(FRAMING_CHUNK) {
                self.points.extend(frame_placed(chunk, self.back, self.up));
            }
            self.points = view::framing_points(&self.points, self.back, self.up);
        }
        read
    }
}

/// What one frame of a landing may do, in mesh points framed: about 1 ms
/// of a core (#2465). The window's thread may wait a few ms more for its
/// core while the daemon is meshing, so this is well under the 5 ms bar.
/// Looking at one body's box counts as one.
const LANDING_WORK: usize = 16_384;

/// What placing one body costs, in the same measure.
const PLACING_WORK: usize = 28;

/// Framing goes parallel past this many meshes to frame, or bodies to
/// place (#1505).
const PAR_FRAMING: usize = 64;

/// Bodies whose placed points are framed together (#1505).
const FRAMING_CHUNK: usize = 128;

/// The points that frame `bodies` (each its mesh's framing points in its
/// own frame, and where it is) as a camera looks back along `back` with
/// `up` (#1505): each chunk of bodies' points placed and framed again,
/// in parallel past [`PAR_FRAMING`] bodies. The points that frame a
/// chunk frame it as all its points do, so a camera fitted to these is
/// the one fitted to every point, and fits a few thousand of them.
fn frame_placed(
    bodies: &[(&[[f64; 3]], crate::core::model::Pose)],
    back: [f64; 3],
    up: [f64; 3],
) -> Vec<[f64; 3]> {
    let chunk = |c: &[(&[[f64; 3]], crate::core::model::Pose)]| {
        let placed: Vec<[f64; 3]> = c
            .iter()
            .flat_map(|(points, pose)| points.iter().map(move |p| pose.apply(*p)))
            .collect();
        view::framing_points(&placed, back, up)
    };
    if bodies.len() >= PAR_FRAMING {
        use rayon::prelude::*;
        bodies
            .par_chunks(FRAMING_CHUNK)
            .flat_map_iter(chunk)
            .collect()
    } else {
        bodies.chunks(FRAMING_CHUNK).flat_map(chunk).collect()
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    a.map(|x| x / n)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Whether unit `a` and `b` point the same way, but for rounding.
fn same_way(a: [f64; 3], b: [f64; 3]) -> bool {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] > 1.0 - 1e-12
}

impl Default for View {
    fn default() -> View {
        View::new()
    }
}

/// An entity's kind and where it comes from, for people: "face of boss
/// (cylinder)", of an assembly's occurrence "face of p/base (plate, box)",
/// or for a face picked in a compare's ghost, "face of boss
/// at HEAD, gone".
pub fn describe(ws: &Workspace, hit: &Hit) -> String {
    if let Some(rev) = &hit.rev {
        return format!("{} of {} at {rev}, gone", hit.kind.as_str(), hit.feature);
    }
    let from = ws.model.source(&hit.part, &hit.feature);
    let mut text = if from.is_empty() {
        format!("{} of {}", hit.kind.as_str(), hit.feature)
    } else {
        format!("{} of {} ({from})", hit.kind.as_str(), hit.feature)
    };
    // A hole's face: its spec and the hole's reference.
    if hit.kind == ryucad::entity::Target::Body(ryucad::entity::EntityKind::Face)
        && let Some(line) = crate::core::threads::line(&ws.model, &hit.entity)
    {
        text.push('\n');
        text.push_str(&line);
    }
    text
}

impl View {
    /// Takes presses of the viewport's commands' keys (Tab and its kin)
    /// over the viewport out of a frame's input before egui sees them, so
    /// they hide and show (in [`View::show`]) rather than move keyboard
    /// focus through the menu bar (issue #136). A text field being typed
    /// in keeps its keys.
    pub fn take_keys(&mut self, ctx: &egui::Context, events: &mut Vec<egui::Event>) {
        // While the Markup bar is open its keys are its, over the bar and
        // the viewport alike: but a field being typed in keeps its letters
        // (Mod+Enter still posts).
        if self.marking {
            let typing = ctx.text_edit_focused();
            let (pressed, keys) = (&mut self.markup_pressed, &self.markup_keys);
            events.retain(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: down,
                    modifiers,
                    ..
                } => {
                    let as_mod = egui::Modifiers {
                        command: modifiers.command || modifiers.ctrl,
                        ..*modifiers
                    };
                    let hit = keys.iter().find(|(s, id)| {
                        s.logical_key == *key
                            && (modifiers.matches_exact(s.modifiers)
                                || as_mod.matches_exact(s.modifiers))
                            && (!typing || crate::core::command::get(id).is_some_and(|c| c.in_text))
                    });
                    match hit {
                        Some((_, id)) => {
                            if *down {
                                pressed.push(id);
                            }
                            false
                        }
                        None => true,
                    }
                }
                _ => true,
            });
        }
        // A control has the keyboard (Tab reached it, #749): Tab and the
        // rest are egui's, to move between controls, wherever the pointer
        // is. The tree's rows keep the viewport's keys as before.
        let tree = self.tree_focus;
        if !(self.hovered || self.focused)
            || ctx.text_edit_focused()
            || ctx.memory(|m| m.focused()).is_some_and(|f| Some(f) != tree)
        {
            return;
        }
        let rect = self.rect;
        let focused = self.focused;
        let mut at = ctx.input(|i| i.pointer.latest_pos());
        let (tabs, keys) = (&mut self.tabs, &self.keys);
        events.retain(|e| match e {
            egui::Event::PointerMoved(p) => {
                at = Some(*p);
                true
            }
            egui::Event::PointerGone => {
                at = None;
                true
            }
            egui::Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } if focused || at.is_some_and(|p| rect.contains(p)) => {
                // The most modified chord a press matches is its command.
                // Ctrl counts as Mod too, as macOS sends Ctrl+Shift+Tab
                // without Command (#142).
                let as_mod = egui::Modifiers {
                    command: modifiers.command || modifiers.ctrl,
                    ..*modifiers
                };
                // The arrows and + and - only with the viewport's keyboard.
                let mut matched: Vec<&(egui::KeyboardShortcut, &'static str)> = keys
                    .iter()
                    .filter(|(s, id)| {
                        s.logical_key == *key
                            && (modifiers.matches_exact(s.modifiers)
                                || as_mod.matches_exact(s.modifiers))
                            && (focused || !crate::core::command::get(id).is_some_and(|c| c.focus))
                    })
                    .collect();
                matched.sort_by_key(|(s, _)| std::cmp::Reverse(s.modifiers.any() as u8));
                match matched.first() {
                    Some((_, id)) => {
                        if *pressed {
                            tabs.push(id);
                        }
                        false
                    }
                    None => true,
                }
            }
            _ => true,
        });
    }

    /// The panels' colours in a theme: the look's, or high contrast's.
    pub fn palette(&self, dark: bool) -> crate::ui::style::Palette {
        self.look.colours(dark, self.contrast)
    }

    pub fn new() -> View {
        let camera = view::frame(
            [-0.05; 3],
            [0.05; 3],
            StandardView::Iso,
            view::DEFAULT_PROJECTION,
        );
        View {
            nav: Nav::new(camera),
            edges: true,
            sketches: true,
            datums: true,
            threads: true,
            annotations: true,
            assumptions: true,
            cube: true,
            triad: true,
            origin: false,
            selector: None,
            cube_hover: None,
            now: 0.0,
            look: crate::ui::style::Look::default(),
            contrast: crate::ui::style::Contrast::default(),
            chosen: None,
            marked: Vec::new(),
            hover: None,
            rect: egui::Rect::NOTHING,
            hovered: false,
            focused: false,
            tabs: Vec::new(),
            mover_focus: false,
            markup_keys: Vec::new(),
            marking: false,
            markup_text_focus: false,
            markup_pressed: Vec::new(),
            keys: Vec::new(),
            commands: Default::default(),
            ran: None,
            picker: None,
            picked_at: (0, true, true),
            picker_builds: 0,
            trees: Default::default(),
            hovered_at: None,
            step: None,
            reference: None,
            scene: None,
            asked: None,
            glass: None,
            paint_finds: 0,
            texture: None,
            framed: false,
            landing: None,
            landing_work: LANDING_WORK,
            framers: Framers::default(),
            pivot: None,
            finger_pivot: None,
            menu: None,
            grab: None,
            handle: None,
            dragging: None,
            filter: Default::default(),
            menu_at: None,
            composing: None,
            others: None,
            hover_since: None,
            tree: Default::default(),
            tree_find: false,
            tree_take_focus: false,
            tree_focus: None,
            tree_menu: None,
            tree_menu_opening: false,
            tree_note: None,
            tree_reveal: None,
            way: None,
            tree_seek: None,
            tree_shown: Default::default(),
            dimension_labels: Vec::new(),
            trails: Default::default(),
        }
    }

    /// The Move tool's arrows and rings in the axes' colours (the held one
    /// wider, in the accent), and its value field at the handle's tip:
    /// Enter sends, Esc drops the value.
    fn mover_handles(
        &mut self,
        ui: &mut egui::Ui,
        ws: &mut Workspace,
        rect: egui::Rect,
        pr: &Projector,
        length: f64,
    ) {
        let Some(m) = ws.assembly.mover.clone() else {
            return;
        };
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let at = |q: [f64; 2]| egui::pos2(rect.min.x + q[0] as f32, rect.min.y + q[1] as f32);
        let painter = ui.painter_at(rect);
        let accent = style::color32(style::SELECTED);
        let colours = [
            ryucad::render::AXIS_X,
            ryucad::render::AXIS_Y,
            ryucad::render::AXIS_Z,
        ];
        let (arrows, rings) = m.handles(length);
        use crate::core::mover::Grip;
        let mut tip = None;
        for k in 0..3 {
            let (width, colour) = if m.grip == Some(Grip::Ring(k)) {
                (2.5, accent)
            } else {
                (1.5, style::color32(colours[k]))
            };
            let pts: Vec<egui::Pos2> = rings[k]
                .on_screen(pr, size, 48)
                .into_iter()
                .map(at)
                .collect();
            if m.grip == Some(Grip::Ring(k)) {
                tip = pts.iter().copied().max_by(|a, b| a.x.total_cmp(&b.x));
            }
            painter.add(egui::Shape::line(pts, egui::Stroke::new(width, colour)));
        }
        for k in 0..3 {
            let Some((b, t)) = arrows[k].on_screen(pr, size) else {
                continue;
            };
            let (width, colour) = if m.grip == Some(Grip::Arrow(k)) {
                tip = Some(at(t));
                (3.5, accent)
            } else {
                (2.5, style::color32(colours[k]))
            };
            painter.line_segment([at(b), at(t)], egui::Stroke::new(width, colour));
            painter.circle_filled(at(t), 4.5, colour);
        }
        let Some(tip) = tip.filter(|_| m.grip.is_some()) else {
            return;
        };
        let unit = ws.unit();
        let mut text = m.field(unit);
        let mut own = m.own;
        let mut send = false;
        let mut drop = false;
        let focus = std::mem::take(&mut self.mover_focus);
        egui::Area::new(egui::Id::unique("move-value"))
            .fixed_pos(tip + egui::vec2(8.0, -10.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .id_salt("move-value")
                            .desired_width(90.0),
                    );
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Move value")
                    });
                    if focus {
                        // Its text selected, so typing replaces it.
                        r.request_focus();
                        let mut st = egui::text_edit::TextEditState::load(ui.ctx(), r.id)
                            .unwrap_or_default();
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(text.chars().count()),
                        )));
                        st.store(ui.ctx(), r.id);
                    }
                    if r.changed() {
                        ws.type_move(&text);
                    }
                    if r.lost_focus() {
                        let (enter, esc) = ui.input(|i| {
                            (
                                i.key_pressed(egui::Key::Enter),
                                i.key_pressed(egui::Key::Escape),
                            )
                        });
                        send = enter;
                        drop = esc;
                    }
                    if let Some(e) = &m.error {
                        ui.colored_label(ui.visuals().warn_fg_color, e);
                    }
                    if ui.checkbox(&mut own, "Own axes").changed()
                        && let Some(m) = ws.assembly.mover.as_mut()
                    {
                        m.own = own;
                    }
                });
            });
        if own != m.own {
            ws.clear_move();
        } else if send {
            ws.send_move();
        } else if drop {
            ws.clear_move();
        }
    }

    /// How long handles are drawn: a tenth of the model's diagonal.
    pub fn handle_length(&mut self, ws: &Workspace) -> f64 {
        self.bounds(ws).map_or(0.01, |(lo, hi)| {
            let d = (0..3)
                .map(|k| (hi[k] - lo[k]) * (hi[k] - lo[k]))
                .sum::<f64>()
                .sqrt();
            (d / 10.0).max(1e-4)
        })
    }

    /// The model prepared for picking, with a compare's ghost, rebuilt
    /// when either changes or sketches are shown or hidden; meshes at the
    /// display quality that came since are taken in place.
    pub fn picker(&mut self, ws: &Workspace) -> &Picker {
        let glass = self.glass(ws);
        let wanted = (ws.model.generation, self.sketches, self.datums);
        let mut took = false;
        // Only meshes came: it takes their bodies (#2474).
        if let Some(p) = &mut self.picker
            && self.picked_at != wanted
            && (self.picked_at.1, self.picked_at.2) == (wanted.1, wanted.2)
        {
            let _p = crate::core::clock::enter("picker");
            if p.take_arrived(&ws.model, self.datums) {
                self.picked_at = wanted;
                took = true;
            }
        }
        if let Some(p) = &mut self.picker
            && self.picked_at == wanted
            && !p.stale(&ws.model)
        {
            let _p = crate::core::clock::enter("picker");
            if p.poses != ws.model.poses {
                p.repose(&ws.model, self.datums);
            }
            p.refresh(&ws.model);
            if cfg!(debug_assertions) && took {
                p.check_fresh(&ws.model, "a picker that took what came");
            }
        }
        if self.picker.is_none() || self.picked_at != wanted {
            let _p = crate::core::clock::enter("picker");
            self.picker = Some(
                Picker::of(&ws.model, self.sketches)
                    .with_trees(&self.trees)
                    .with_datums(&ws.model, self.datums)
                    .with_compare(ws.painted())
                    .with_sections(&ws.view.sections.planes),
            );
            self.picked_at = wanted;
            self.picker_builds += 1;
            // The old picker is gone: trees of meshes nothing holds go.
            self.trees.prune();
        }
        let picker = self.picker.as_mut().expect("just made");
        picker.set_glass(&glass);
        picker
    }

    /// How many times the picker was made over every body, rather than
    /// taking the meshes that came ([`Picker::take_arrived`], #2474).
    pub fn picker_builds(&self) -> u64 {
        self.picker_builds
    }

    /// How many times the painted instances' bodies were found, and how
    /// many times they were uploaded: neither moves while what is painted
    /// and drawn stays the same (#2428).
    pub fn paint_counts(&self) -> (u64, u64) {
        let uploads = self.scene.as_ref().map_or(0, Scene::paint_uploads);
        (self.paint_finds, uploads)
    }

    /// How many bodies the scene uploaded so far ([`Scene::uploads`]).
    pub fn uploads(&self) -> u64 {
        self.scene.as_ref().map_or(0, Scene::uploads)
    }

    /// The box around the model, if it has any meshes.
    pub fn bounds(&mut self, ws: &Workspace) -> Option<([f64; 3], [f64; 3])> {
        self.picker(ws).bounds()
    }

    /// The projection on a viewport of `aspect`.
    pub fn projector(&mut self, ws: &Workspace, aspect: f64) -> Projector {
        let (lo, hi) = self.bounds(ws).unwrap_or(([-0.05; 3], [0.05; 3]));
        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let d = [0, 1, 2].map(|k| hi[k] - lo[k]);
        let radius = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 2.0;
        Projector::new(&self.nav.camera, aspect, centre, radius)
    }

    /// Width over height of the viewport (1 before it is laid out).
    fn aspect(&self) -> f64 {
        let (w, h) = (self.rect.width(), self.rect.height());
        if w > 0.0 && h > 0.0 {
            f64::from(w / h)
        } else {
            1.0
        }
    }

    /// Turns to look from a standard view at the whole model, and tells
    /// the session as it goes.
    pub fn standard(&mut self, ws: &mut Workspace, v: StandardView) {
        let points = self.picker(ws).points(None);
        if !points.is_empty() {
            let to = view::frame_points(&points, v, self.nav.camera.projection, self.aspect());
            self.turn(ws, to);
        }
    }

    /// Starts turning the camera to `to` over [`crate::core::nav::TURN_SECONDS`]:
    /// following stops, and the session hears of each step (see `show`), or
    /// of where it landed when motion is reduced.
    pub fn turn(&mut self, ws: &mut Workspace, to: Camera) {
        self.framed = true;
        ws.hand_moved();
        // From the next step, wherever it was asked for; with motion
        // reduced it is there now, and no step follows to share it (#603).
        if self.nav.turn_to(to, f64::NAN) {
            ws.share_camera(&self.nav.camera);
        }
    }

    /// The navigation cube where this viewport draws it.
    pub fn cube_widget(&self) -> Cube {
        Cube::at([self.rect.max.x, self.rect.min.y])
    }

    /// Whether the cube's widget takes the point `p`, so the model under
    /// it is never picked.
    fn on_cube(&self, p: egui::Pos2) -> bool {
        if !self.cube {
            return false;
        }
        let (lo, hi) = self.cube_widget().bounds();
        (lo[0]..=hi[0]).contains(&p.x) && (lo[1]..=hi[1]).contains(&p.y)
    }

    /// A click on the cube: a face, edge or corner turns to its view
    /// fitting the model; an arrow turns or rolls a quarter turn.
    pub fn cube_click(&mut self, ws: &mut Workspace, hit: CubeHit) {
        self.settle(ws);
        match hit {
            CubeHit::View(v) => self.standard(ws, v),
            CubeHit::Roll(_) | CubeHit::Turn { .. } => {
                if let Some(to) = crate::core::cube::turned(&self.nav.camera, hit) {
                    self.turn(ws, to);
                }
            }
            CubeHit::Menu => {}
        }
    }

    /// Turns to the named view `id` of the part shown, as it was saved.
    pub fn restore_view(&mut self, ws: &mut Workspace, id: &str) {
        if let Some(c) = ws.view.views.camera(id).cloned() {
            ws.restore_named_view(id);
            self.turn(ws, c);
        }
    }

    /// The face this window has selected, if it has one face selected.
    pub fn selected_face(&mut self, ws: &Workspace) -> Option<String> {
        let selection = ws.myself()?.selection.clone();
        let [one] = selection.as_slice() else {
            return None;
        };
        let face = ryucad::entity::Target::Body(ryucad::entity::EntityKind::Face);
        (self.picker(ws).kind(one) == Some(face)).then(|| one.clone())
    }

    /// Asks for the view normal to the selected face; the view turns to
    /// it when the answer comes (see `show`).
    pub fn normal_to(&mut self, ws: &mut Workspace) {
        if let Some(face) = self.selected_face(ws) {
            ws.look_normal_to(&face);
        }
    }

    /// Switches between perspective and orthographic, keeping how big the
    /// model looks at the target.
    pub fn set_projection(&mut self, ws: &mut Workspace, orthographic: bool) {
        self.settle(ws);
        let c = &self.nav.camera;
        let (_, _, forward) = c.basis();
        let height = 2.0 * c.half_height(c.distance());
        let camera = match (c.projection, orthographic) {
            (Projection::Perspective { .. }, true) => Camera {
                projection: Projection::Orthographic { height },
                ..c.clone()
            },
            (Projection::Orthographic { .. }, false) => {
                let p = view::DEFAULT_PROJECTION;
                // Back as far as that field of view needs to see as much.
                let unit = Camera {
                    projection: p,
                    ..c.clone()
                }
                .half_height(1.0);
                let d = height / 2.0 / unit;
                Camera {
                    eye: [0, 1, 2].map(|k| c.target[k] - forward[k] * d),
                    projection: p,
                    ..c.clone()
                }
            }
            _ => return,
        };
        self.nav.camera = camera;
        self.moved(ws);
    }

    /// Opens the spacebar view selector at `at` (in points), or closes it.
    pub fn toggle_selector(&mut self, at: egui::Pos2) {
        self.selector = match self.selector {
            Some(_) => None,
            None => Some(crate::core::views::Selector::at([at.x, at.y])),
        };
    }

    /// The points that frame the whole model as the camera looks: each
    /// body's few, kept while its mesh and the camera's direction stay.
    /// While a model loads it is framed again as each batch of meshes
    /// comes: over all their points, each frame would cost more than the
    /// last.
    fn framing_points(&mut self, ws: &Workspace) -> Vec<[f64; 3]> {
        let _p = crate::core::clock::enter("framing");
        let c = &self.nav.camera;
        let (back, up) = (unit(sub(c.eye, c.target)), unit(c.up));
        self.framers.face(back, up);
        self.picker(ws);
        let picker = self.picker.as_ref().expect("just made");
        // Linear in the bodies drawn (#1505): each body's mesh and pose as
        // the picker holds them (asking the model again for each took
        // 1.5 ms at 4,500), each mesh and turn framed once, in the mesh's
        // own frame, and its few points placed where each occurrence is.
        let bodies: Vec<(FramerKey, &Arc<WireBody>, crate::core::model::Pose)> = picker
            .body_meshes()
            .map(|(mesh, pose)| (framer_key(mesh, &pose), mesh, pose))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let todo: Vec<&(FramerKey, &Arc<WireBody>, crate::core::model::Pose)> = bodies
            .iter()
            .filter(|(k, ..)| !self.framers.by_mesh.contains_key(k) && seen.insert(k))
            .collect();
        let frame = |(k, mesh, pose): &&(FramerKey, &Arc<WireBody>, crate::core::model::Pose)| {
            let points = frame_mesh(&crate::core::pick::mesh_points(mesh), pose, back, up);
            (*k, (Arc::clone(mesh), points))
        };
        let framed: Vec<(FramerKey, Framed)> = if todo.len() >= PAR_FRAMING {
            use rayon::prelude::*;
            todo.par_iter().map(frame).collect()
        } else {
            todo.iter().map(frame).collect()
        };
        self.framers.by_mesh.extend(framed);
        let by_mesh = &self.framers.by_mesh;
        let placed: Vec<(&[[f64; 3]], crate::core::model::Pose)> = bodies
            .iter()
            .map(|(k, _, pose)| (by_mesh[k].1.as_slice(), *pose))
            .collect();
        let mut out = frame_placed(&placed, back, up);
        // Meshes no longer drawn go.
        let used: std::collections::HashSet<&FramerKey> = bodies.iter().map(|(k, ..)| k).collect();
        self.framers.by_mesh.retain(|k, _| used.contains(k));
        self.add_drawn_points(ws, &mut out);
        out
    }

    /// Adds the points of what is drawn besides bodies.
    fn add_drawn_points(&self, ws: &Workspace, out: &mut Vec<[f64; 3]>) {
        // Sketches are few points: all of them.
        if self.sketches {
            out.extend(ws.model.drawn_sketches().flat_map(|(_, d)| d.points()));
        }
        // Datums, paths and helices as drawn (#729, #735). A datum plane's
        // square is sized to the bodies' box, so fitting twice is stable.
        if self.datums
            && let Some(picker) = &self.picker
        {
            out.extend(picker.marks().iter().flat_map(|m| m.points()));
        }
    }

    /// Frames more of the model as it loads, at most `work` of it (see
    /// [`Landing`]), and moves the camera once everything drawn is framed.
    /// Whether it is: only then does the session hear of the camera.
    fn land(&mut self, ws: &mut Workspace, work: usize) -> bool {
        self.picker(ws);
        let timed = crate::core::clock::enter("framing");
        let picker = self.picker.as_ref().expect("just made");
        let mut l = match self.landing.take() {
            Some(l) if l.left == self.nav.camera => l,
            // Someone else's camera (one followed, and let go): it stays
            // until more is drawn, or what was drawn is all framed.
            Some(was) => Landing {
                picker: was.round.map_or(was.picker, |_| 0),
                ..Landing::new(&self.nav.camera)
            },
            None => Landing::new(&self.nav.camera),
        };
        if l.picker != picker.id() {
            l.picker = picker.id();
            l.cut += u32::from(l.round.is_some());
            l.round = Some(Round::new(&l.from));
        }
        let work = work.saturating_mul(1 << l.cut.min(16));
        if let Some(mut round) = l.round.take() {
            if round.work(&mut self.framers, picker.len(), |i| picker.drawn(i), work) {
                l.cut = 0;
                let mut points = round.points;
                self.add_drawn_points(ws, &mut points);
                if !points.is_empty() {
                    self.nav.fit_from(&l.from, &points, self.aspect());
                    l.unshared |= l.left != self.nav.camera;
                    l.left = self.nav.camera.clone();
                }
            } else {
                l.round = Some(round);
            }
        }
        let whole = l.round.is_none();
        drop(timed);
        if whole && std::mem::take(&mut l.unshared) {
            ws.share_camera(&self.nav.camera);
        }
        self.landing = Some(l);
        whole
    }

    /// Finishes the framing of what is drawn at once, before something
    /// keeps the camera or moves on from it: a view saved, a markup, a
    /// turn to another side (#2465).
    pub fn settle(&mut self, ws: &mut Workspace) {
        if self.landing() && ws.session.following.is_none() && !self.nav.locked {
            while !self.land(ws, usize::MAX) {}
        }
    }

    /// Whether the first framing has bodies drawn and still to frame.
    pub fn landing(&self) -> bool {
        !self.framed
            && self.landing.as_ref().is_some_and(|l| {
                l.round.is_some() || self.picker.as_ref().is_some_and(|p| p.id() != l.picker)
            })
    }

    /// Drops the feature chosen in the tree, and the form it opened: the
    /// tree and the property panel follow what was picked or cleared, so
    /// they never show a feature nothing points at any more.
    pub fn unchoose(&mut self, ws: &mut Workspace) {
        if self.chosen.take().is_some() {
            self.marked.clear();
            ws.open_form(None);
            ws.choose(None);
        }
    }

    /// Whether `entity` (`<part>/<solid>/<name>`) lies on the solid that
    /// shows the feature chosen in the tree.
    fn on_chosen(&self, ws: &Workspace, entity: &str) -> bool {
        let Some(k) = &self.chosen else {
            return false;
        };
        let solid = ws.model.solid_of(k).unwrap_or_else(|| k.clone());
        let mut parts = entity.splitn(3, '/');
        parts.next() == Some(solid.0.as_str()) && parts.next() == Some(solid.1.as_str())
    }

    /// Frames the whole model, or one body.
    pub fn fit(&mut self, ws: &mut Workspace, body: Option<&BodyKey>) {
        let points = match body {
            None => self.framing_points(ws),
            Some(_) => self.picker(ws).points(body),
        };
        self.frame_to(ws, &points);
    }

    /// Turns to frame `points`, keeping the direction: following stops,
    /// and the session hears of each step.
    fn frame_to(&mut self, ws: &mut Workspace, points: &[[f64; 3]]) {
        if !points.is_empty() {
            self.framed = true;
            ws.hand_moved();
            // From the next frame's step: a menu or the toolbar runs this
            // before the viewport reads the frame's time.
            self.nav.fit_to(points, self.aspect(), f64::NAN);
            ws.share_camera(&self.nav.camera);
        }
    }

    /// Frames `bodies` together.
    pub fn fit_all(&mut self, ws: &mut Workspace, bodies: &[BodyKey]) {
        let picker = self.picker(ws);
        let points: Vec<[f64; 3]> = bodies.iter().flat_map(|b| picker.points(Some(b))).collect();
        self.frame_to(ws, &points);
    }

    /// Shows uncertainty mark `id` (design 1087): chosen, its entity pins
    /// selected and framed, else its first feature pin's body chosen (its
    /// feature painted) and framed. A mark on a part not shown shows that
    /// part first; Show again frames it once it is drawn.
    pub fn show_assumption(&mut self, ws: &mut Workspace, id: &str) {
        let Some(e) = ws.annotations.all.get(id).cloned() else {
            return;
        };
        ws.annotations.chosen_assumption = Some(id.to_owned());
        let away = e
            .part()
            .filter(|p| !ws.model.shown().contains(p) && ws.model.listed.contains_key(*p))
            .map(str::to_owned);
        if let Some(part) = away {
            ws.open_part(Some(part), None);
            return;
        }
        let refs: Vec<String> = e.pins.iter().filter_map(|p| p.reference.clone()).collect();
        if !refs.is_empty() {
            ws.select(refs.clone(), SelectMode::Replace);
            self.fit_entities(ws, &refs);
            return;
        }
        if let Some(key) = e
            .pins
            .iter()
            .find_map(|p| feature_body(ws, p.feature.as_deref()?))
        {
            self.chosen = Some(key.clone());
            self.fit(ws, Some(&key));
        }
    }

    /// Frames the given entities, occurrences (`<asm>/<path>`) whole.
    pub fn fit_entities(&mut self, ws: &mut Workspace, entities: &[String]) {
        let picker = self.picker(ws);
        let mut points = picker.points_of(entities);
        for e in entities {
            for key in ws.model.occurrence_bodies(e) {
                points.extend(picker.points(Some(&key)));
            }
        }
        self.frame_to(ws, &points);
    }

    /// Frames `points` (a clearance's nearest points), as Zoom to fit does.
    pub fn fit_points(&mut self, ws: &mut Workspace, points: &[[f64; 3]]) {
        self.frame_to(ws, points);
    }

    /// The camera moved by this window's hand: following stops, following
    /// the agents' work pauses, and the session hears of it.
    pub fn moved(&mut self, ws: &mut Workspace) {
        // The person's camera from now on, loaded or not.
        self.framed = true;
        ws.hand_moved();
        ws.share_camera(&self.nav.camera);
    }

    /// The point vertices are drawn relative to: kept while the model stays
    /// near it, so a change to one body doesn't upload them all.
    fn reference(&mut self, ws: &Workspace) -> [f64; 3] {
        let Some((lo, hi)) = self.bounds(ws) else {
            return self.reference.unwrap_or([0.0; 3]);
        };
        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max).max(1e-3);
        let far = |r: [f64; 3]| (0..3).any(|k| (r[k] - centre[k]).abs() > 10.0 * size);
        if self.reference.is_none_or(far) {
            self.reference = Some(centre);
        }
        self.reference.expect("just set")
    }

    /// Everything painted over the model this frame, last on top: the
    /// chosen feature, a compare's new and changed faces, other people's
    /// selections, highlights, this window's selection, then the hover.
    /// Faces, the edges and vertices painted in the scene (depth-tested,
    /// #504), and the lines drawn over everything (a mate's frames).
    fn painted(&mut self, ws: &Workspace) -> Painted {
        let mut wanted: Vec<(String, Rgb)> = Vec::new();
        for p in ws.session.people.others(ws.me()) {
            let c = style::participant(&p.id);
            wanted.extend(p.selection.iter().map(|e| (e.clone(), c)));
        }
        for p in ws.session.people.all.values() {
            for h in &p.highlights {
                let c = style::highlight(h.style);
                wanted.extend(h.entities.iter().map(|e| (e.clone(), c)));
            }
        }
        let note = style::highlight(ryucad::live::Style::Note);
        wanted.extend(self.marked.iter().map(|e| (e.clone(), note)));
        // While the Appearance window is open its colour shows on the
        // selection it colours, so the selection isn't painted over it
        // (#426).
        if let Some(me) = ws.myself()
            && !ws.view.appearance.open
        {
            wanted.extend(me.selection.iter().map(|e| (e.clone(), style::SELECTED)));
        }
        let glass = self.glass(ws);
        // Here alone, once a frame: picking asks for the glass many times.
        if let Some(kept) = &self.glass {
            debug_assert_eq!(
                *glass,
                Glass::of(&ws.model, &kept.chosen, kept.row.as_ref()),
                "what is see-through changed with no new `Model::generation`"
            );
        }
        // What a tile lights up goes over those (`Model::lit`).
        self.ask(ws, wanted);
        // The pre-highlight, over all of them: the entity under the
        // pointer, or with whole bodies picked its body.
        let mut hover_body = None;
        let mut hovered = None;
        if let Some(h) = &self.hover {
            if self.filter.bodies && h.rev.is_none() {
                hover_body = Some((h.part.clone(), h.feature.clone()));
            } else {
                hovered = Some(h.entity.clone());
            }
        }
        // A mate chosen in the tree: its connectors' frames.
        let (frame_lines, _) = self.mate_frames(ws);
        let chosen = self.chosen.clone();
        let chosen_sketch = chosen
            .as_ref()
            .filter(|_| self.sketches)
            .and_then(|k| ws.model.sketches.get(k));
        let picker = self.picker(ws);
        let mut faces = Vec::new();
        // What the chosen feature made, in the solids that show it; of a
        // thicken, its walls.
        if let Some(made) = ws
            .model
            .made
            .as_ref()
            .filter(|m| chosen.as_ref() == Some(&m.feature))
        {
            let c = linear(style::CHOSEN);
            let painted = match made.walls.is_empty() {
                true => &made.faces,
                false => &made.walls,
            };
            for ((part, solid), names) in painted {
                for n in names {
                    if let Some(Place::Face(k, i)) = picker.place(&format!("{part}/{solid}/{n}")) {
                        faces.push((k, i, c));
                    }
                }
            }
        }
        // A split chosen: each side whole in its tint, over the faces it
        // cut; an offset: the faces its groups move, with its fills.
        if let Some((part, id)) = &chosen
            && let Some(b) = ws
                .model
                .parts
                .get(part)
                .and_then(|p| p.feature(id))
                .and_then(|f| f.body.as_ref())
        {
            for side in &b.sides {
                let key = (part.clone(), side.solid.clone());
                let c = linear(crate::core::bodies::tint(&side.side));
                faces.extend((0..picker.faces(&key)).map(|i| (key.clone(), i, c)));
            }
            let c = linear(style::CHOSEN);
            for r in &b.moved {
                if let Some(Place::Face(k, i)) = picker.place(r) {
                    faces.push((k, i, c));
                }
            }
        }
        // An insert chosen: every solid it founds, whole (design 521).
        if let Some(k) = &chosen
            && let Some(p) = ws.model.parts.get(&k.0)
        {
            let c = linear(style::CHOSEN);
            for key in crate::core::inserts::painted(p, k) {
                faces.extend((0..picker.faces(&key)).map(|i| (key.clone(), i, c)));
            }
        }
        // A compare's new and changed faces, over the chosen feature so
        // choosing one still shows what changed in it.
        if let Some(c) = ws.painted() {
            for key in &c.new_bodies {
                let new = linear(style::NEW);
                faces.extend((0..picker.faces(key)).map(|i| (key.clone(), i, new)));
            }
            for (key, marks) in &c.faces {
                for (name, m) in marks {
                    let r = format!("{}/{}/{name}", key.0, key.1);
                    if let Some(Place::Face(k, i)) = picker.place(&r) {
                        let colour = match m {
                            FaceMark::New => style::NEW,
                            FaceMark::Changed => style::CHANGED,
                        };
                        faces.push((k, i, linear(colour)));
                    }
                }
            }
        }
        // Interference found: the faces each pair's shared volume touches,
        // but not over a compare, whose red means removed (#138).
        if let Some(i) = ws
            .assembly
            .interference
            .as_ref()
            .filter(|_| ws.comparing.compare.is_none())
        {
            let removed = linear(style::REMOVED);
            for r in i.faces() {
                if let Some(Place::Face(k, f)) = picker.place(r) {
                    faces.push((k, f, removed));
                }
            }
        }
        // The shown motion's last sweep: the faces colliding at the step
        // nearest the slider, but not over a compare.
        if ws.comparing.compare.is_none() {
            let removed = linear(style::REMOVED);
            for r in ws
                .assembly
                .motions
                .collision_faces(std::time::Instant::now())
            {
                if let Some(Place::Face(k, f)) = picker.place(&r) {
                    faces.push((k, f, removed));
                }
            }
        }
        let mut lines = Vec::new();
        let mut over_lines = Vec::new();
        // An unfold chosen: its bend lines; a refold: the strips it
        // folded.
        let sheet = chosen
            .as_ref()
            .map(|k| ws.sheet_paint(k))
            .unwrap_or_default();
        for r in sheet.0 {
            if let Some(Place::Face(k, i)) = picker.place(&r) {
                faces.push((k, i, linear(style::CHOSEN)));
            }
        }
        for r in sheet.1 {
            for p in picker.places(&r) {
                if let Place::Edge(_) = p {
                    lines.push((p, style::CHOSEN));
                }
            }
        }
        // A sketch chosen in the tree: all of it.
        if let Some(d) = chosen_sketch {
            let c = style::CHOSEN;
            lines.extend(d.curves.iter().map(|k| (Place::Edge(k.points.clone()), c)));
            lines.extend(d.dots.iter().map(|p| (Place::Vertex(p.at), c)));
        }
        // A datum, path or helix chosen in the tree: every line of it.
        if let Some((part, feature)) = &chosen
            && let Some(m) = picker
                .marks()
                .iter()
                .find(|m| m.part == *part && m.feature == *feature)
        {
            let c = style::CHOSEN;
            lines.extend(m.lines.iter().map(|(ps, _)| (Place::Edge(ps.clone()), c)));
        }
        // The face under the pointer stays glass where its body is.
        let under = |k: &BodyKey| {
            let mut c = linear(style::HOVER);
            if glass.is(k) {
                c[3] = ryucad::render::XRAY_HOVER;
            }
            c
        };
        if let Some(k) = hover_body {
            faces.extend((0..picker.faces(&k)).map(|i| (k.clone(), i, under(&k))));
        }
        let mut over = Vec::new();
        if let Some(e) = hovered {
            match picker.place(&e) {
                Some(Place::Face(k, i)) => {
                    let c = under(&k);
                    over.push((k, i, c));
                }
                // Every contour of a text, else the one place.
                Some(_) => over_lines.extend(picker.places(&e)),
                None => {
                    for k in ws.model.occurrence_bodies(&e) {
                        over.extend((0..picker.faces(&k)).map(|i| (k.clone(), i, under(&k))));
                    }
                }
            }
        }
        // Whole bodies are drawn under every face, so the faces a body's
        // paint came after go.
        let asked = self.asked.as_ref().expect("asked above");
        if !asked.last.is_empty() {
            faces.retain(|(k, ..)| !asked.last.contains_key(k));
        }
        faces.extend(
            (asked.faces.iter())
                .filter(|((k, ..), at)| asked.last.get(k).is_none_or(|last| last < at))
                .map(|(f, _)| f.clone()),
        );
        faces.extend(over);
        lines.extend(asked.lines.iter().cloned());
        lines.extend(over_lines.into_iter().map(|p| (p, style::HOVER)));
        Painted {
            faces,
            bodies: Arc::clone(&asked.bodies),
            glass,
            lines,
            over: frame_lines,
        }
    }

    /// Works out what `refs`, then what a tile lights up, paint: again
    /// only when they, or the model or the picker they are found in,
    /// change (#2428). A pose moving moves the picker alone, so a playing
    /// motion doesn't find the bodies again.
    fn ask(&mut self, ws: &Workspace, refs: Vec<(String, Rgb)>) {
        let picker = self.picker(ws).id();
        let old = self.asked.take().filter(|a| {
            a.generation == ws.model.generation
                && Arc::ptr_eq(&a.lit, &ws.model.lit)
                && a.refs == refs
        });
        if let Some(a) = &old {
            debug_assert!(
                a.same_bodies(&ws.model),
                "the painted bodies changed with no new `Model::generation`"
            );
        }
        if old.as_ref().is_some_and(|a| a.picker == picker) {
            self.asked = old;
            return;
        }
        let mut asked = Asked {
            refs,
            lit: Arc::clone(&ws.model.lit),
            generation: ws.model.generation,
            picker,
            faces: Vec::new(),
            lines: Vec::new(),
            last: Default::default(),
            bodies: Default::default(),
        };
        let mut whole = Vec::new();
        let p = self.picker(ws);
        for (at, (e, c)) in asked.refs.iter().chain(asked.lit.iter()).enumerate() {
            match p.place(e) {
                Some(Place::Face(k, i)) => asked.faces.push(((k, i, linear(*c)), at)),
                // Every contour of a text, else the one place.
                Some(_) => (asked.lines).extend(p.places(e).into_iter().map(|p| (p, *c))),
                None => whole.push((e.as_str(), *c, at)),
            }
        }
        match old {
            Some(a) => (asked.last, asked.bodies) = (a.last, a.bodies),
            // The occurrences: every body they place, the last paint
            // winning.
            None if !whole.is_empty() => {
                let refs: Vec<&str> = whole.iter().map(|(e, ..)| *e).collect();
                let mut bodies = PaintedBodies::new();
                for (key, i) in ws.model.bodies_among(&refs) {
                    let (_, c, at) = whole[i];
                    bodies.insert(key.clone(), linear(c));
                    asked.last.insert(key, at);
                }
                asked.bodies = Arc::new(bodies);
                self.paint_finds += 1;
            }
            None => {}
        }
        self.asked = Some(asked);
    }

    /// The body a click again came to, while the pointer rests where that
    /// click was, the view hasn't moved and what it took is still selected
    /// and shown.
    fn stepped(&mut self, ws: &Workspace, px: [f64; 2], size: [f64; 2]) -> Option<BodyKey> {
        let mine = ws.myself().map_or(&[][..], |me| &me.selection);
        let (chosen, filter, camera) = (&self.chosen, self.filter, &self.nav.camera);
        let still = |s: &Step| {
            ws.model.xray
                && (0..2).all(|k| (s.px[k] - px[k]).abs() <= STEP_DRIFT)
                && s.size == size
                && s.camera == *camera
                && match filter.bodies {
                    true => chosen.is_some(),
                    false => *mine == [s.entity.clone()][..],
                }
        };
        self.step = self.step.take().filter(still);
        let at = (self.step.as_ref()).map(|s| s.under[s.now].clone());
        let at = at.filter(|b| self.picker(ws).has(b));
        if at.is_none() {
            self.step = None;
        }
        at
    }

    /// A plain click in X-ray at `px`: the hover's body, or where the last
    /// one was, the next under it that the filter picks anything of.
    fn click_step(&mut self, ws: &Workspace, pr: &Projector, px: [f64; 2], size: [f64; 2]) {
        let filter = self.filter;
        if self.stepped(ws, px, size).is_some() {
            let mut s = self.step.take().expect("just looked");
            for _ in 0..s.under.len() {
                s.now = (s.now + 1) % s.under.len();
                let hit = (self.picker(ws)).pick_body(pr, size, px, filter, &s.under[s.now]);
                if let Some(h) = hit {
                    s.entity.clone_from(&h.entity);
                    self.hover = Some(h);
                    break;
                }
            }
            self.step = Some(s);
            return;
        }
        let under = self.picker(ws).under(pr, size, px);
        // An edge beside the bodies the ray meets begins nothing.
        self.step = (self.hover.as_ref())
            .filter(|h| (under.first()).is_some_and(|k| (&k.0, &k.1) == (&h.part, &h.feature)))
            .map(|h| Step {
                px,
                size,
                camera: self.nav.camera.clone(),
                entity: h.entity.clone(),
                under,
                now: 0,
            });
    }

    /// What is drawn see-through: worked out again only when the model,
    /// what was made see-through or, in X-ray, what is selected,
    /// highlighted or chosen in the tree changes. This window's own
    /// selection counts, its tree's chosen row (#2518), and anyone's
    /// highlights; the pointer and `Model::lit` don't.
    pub fn glass(&mut self, ws: &Workspace) -> Arc<Glass> {
        let m = &ws.model;
        // Compared in place: picking asks many times a frame.
        let chosen = || {
            let mine = ws.myself().into_iter().flat_map(|me| &me.selection);
            let all = ws.session.people.all.values().flat_map(|p| &p.highlights);
            (mine.chain(all.flat_map(|h| &h.entities))).filter(|_| m.xray)
        };
        let row = self.chosen.as_ref().filter(|_| m.xray);
        let kept = self.glass.take().filter(|g| {
            g.generation == m.generation
                && g.glass.all == m.xray
                && g.row.as_ref() == row
                && g.chosen.iter().eq(chosen())
                && g.see_through == m.see_through
        });
        let kept = kept.unwrap_or_else(|| {
            let chosen: Vec<String> = chosen().cloned().collect();
            GlassFor {
                generation: m.generation,
                see_through: m.see_through.clone(),
                glass: Arc::new(Glass::of(m, &chosen, row)),
                chosen,
                row: row.cloned(),
            }
        });
        Arc::clone(&self.glass.insert(kept).glass)
    }

    /// What a shell, offset, mirror or split chosen in the tree adds to
    /// the scene: a shell's opening (the edges between the faces it made
    /// and the rest) dashed in the chosen colour, a mirror's or split's
    /// plane as a datum plane is drawn, its square added to `glass`. A
    /// fill's sides and a sew's sewn edges are dashed too (ryucad 18).
    fn body_overlay(
        &mut self,
        ws: &Workspace,
        pr: &Projector,
        px: [u32; 2],
        scale: f64,
        bounds: Option<([f64; 3], [f64; 3])>,
        mut glass: Vec<crate::core::datums::GlassCorner>,
    ) -> (
        Vec<crate::core::sketch::Corner>,
        Vec<crate::core::datums::GlassCorner>,
    ) {
        use crate::core::bodies;
        let mut lines = Vec::new();
        let Some((part, id)) = self.chosen.clone() else {
            return (lines, glass);
        };
        let size = [f64::from(px[0]), f64::from(px[1])];
        if let Some(made) = ws
            .model
            .made
            .as_ref()
            .filter(|m| m.feature == (part.clone(), id.clone()) && !m.lines.is_empty())
        {
            let picker = self.picker(ws);
            let seams: Vec<Vec<[f64; 3]>> = made
                .lines
                .iter()
                .flat_map(|((p, s), es)| es.iter().map(move |e| format!("{p}/{s}/{e}")))
                .filter_map(|r| match picker.place(&r) {
                    Some(Place::Edge(ps)) => Some(ps),
                    _ => None,
                })
                .collect();
            lines.extend(bodies::rim_overlay(&seams, style::CHOSEN, pr, size, scale));
        }
        if let Some(t) = ws
            .model
            .parts
            .get(&part)
            .and_then(|p| p.feature(&id))
            .and_then(|f| f.tweak.clone())
        {
            self.tweak_overlay(
                ws,
                (&part, &id),
                &t,
                pr,
                size,
                scale,
                bounds,
                &mut lines,
                &mut glass,
            );
            return (lines, glass);
        }
        let Some(b) = ws
            .model
            .parts
            .get(&part)
            .and_then(|p| p.feature(&id))
            .and_then(|f| f.body.clone())
        else {
            return (lines, glass);
        };
        if b.kind == "shell"
            && let Some(made) = ws
                .model
                .made
                .as_ref()
                .filter(|m| m.feature == (part.clone(), id.clone()))
        {
            let picker = self.picker(ws);
            let rims: Vec<Vec<[f64; 3]>> = made
                .rims
                .iter()
                .flat_map(|((p, s), es)| es.iter().map(move |e| format!("{p}/{s}/{e}")))
                .filter_map(|r| match picker.place(&r) {
                    Some(Place::Edge(ps)) => Some(ps),
                    _ => None,
                })
                .collect();
            lines.extend(bodies::rim_overlay(&rims, style::CHOSEN, pr, size, scale));
        }
        if let Some(m) = b.plane_mark(&part, &id, bounds) {
            let (l, g) = bodies::plane_overlay(&m, pr, size, scale);
            lines.extend(l);
            glass.extend(g);
        }
        (lines, glass)
    }

    /// What a draft, move face or replace face chosen in the tree adds to
    /// the scene (design 400, The app): a draft's neutral plane as a
    /// datum plane is drawn, or its parting-line edges in the chosen
    /// colour twice a sketch curve's width, and its pull as an arrow in
    /// the datums' colour from the plane's middle (or the edges'), a
    /// fifth of the model's size long; a move's direction or axis as a
    /// datum axis is drawn. The faces it modified are painted with the
    /// chosen feature's ([`Workspace::made`]).
    #[allow(clippy::too_many_arguments)]
    fn tweak_overlay(
        &mut self,
        ws: &Workspace,
        (part, id): (&str, &str),
        t: &crate::core::tweaks::TweakInfo,
        pr: &Projector,
        size: [f64; 2],
        scale: f64,
        bounds: Option<([f64; 3], [f64; 3])>,
        lines: &mut Vec<crate::core::sketch::Corner>,
        glass: &mut Vec<crate::core::datums::GlassCorner>,
    ) {
        use crate::core::tweaks;
        let picker = self.picker(ws);
        let parting: Vec<Vec<[f64; 3]>> = t
            .parting
            .iter()
            .filter_map(|r| match picker.place(r) {
                Some(Place::Edge(ps)) => Some(ps),
                _ => None,
            })
            .collect();
        lines.extend(tweaks::lines_overlay(
            &parting,
            style::CHOSEN,
            pr,
            size,
            scale,
        ));
        for m in [
            t.neutral_mark(part, id, bounds),
            t.line_mark(part, id, bounds),
        ]
        .into_iter()
        .flatten()
        {
            let (l, g) = crate::core::bodies::plane_overlay(&m, pr, size, scale);
            lines.extend(l);
            glass.extend(g);
        }
        // The pull from the neutral plane's middle, else the parting
        // line's.
        let points: Vec<[f64; 3]> = parting.iter().flatten().copied().collect();
        let from = t.neutral.map(|p| p.origin).or_else(|| {
            (!points.is_empty()).then(|| {
                let n = points.len() as f64;
                [0, 1, 2].map(|k| points.iter().map(|p| p[k]).sum::<f64>() / n)
            })
        });
        if let (Some(from), Some(pull)) = (from, t.pull) {
            let length = bounds
                .map_or(0.01, |(lo, hi)| {
                    let d = [0, 1, 2].map(|k| hi[k] - lo[k]);
                    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 5.0
                })
                .max(1e-3);
            let arrow = tweaks::arrow(from, pull, length);
            lines.extend(tweaks::lines_overlay(
                &arrow,
                ryucad::render::DATUM,
                pr,
                size,
                scale,
            ));
        }
    }

    /// The frames of the mate chosen in the tree, as both its connectors
    /// sit in the assembly as solved: each frame's x, y and z axes as
    /// lines from its origin, a tenth of the model's size long, and its
    /// name (`a` or `b`) at its origin.
    pub fn mate_frames(&mut self, ws: &Workspace) -> (Vec<(Place, Rgb)>, Vec<FrameName>) {
        let frames = self.chosen.as_ref().and_then(|k| ws.model.mate_frames(k));
        let Some(frames) = frames else {
            return (Vec::new(), Vec::new());
        };
        let length = self
            .bounds(ws)
            .map_or(0.01, |(lo, hi)| {
                let d = [0, 1, 2].map(|k| hi[k] - lo[k]);
                (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 10.0
            })
            .max(1e-3);
        let mut lines = Vec::new();
        let mut names = Vec::new();
        for (name, f) in ["a", "b"].iter().zip(frames) {
            for (end, c) in f.axes(length).into_iter().zip(style::AXES) {
                lines.push((Place::Edge(vec![f.origin, end]), c));
            }
            names.push(((*name).to_owned(), f.origin));
        }
        // Its stops: an arc or a bar from min to max on a's frame.
        if let Some(limits) = self.chosen.as_ref().and_then(|k| ws.model.mate_limits(k)) {
            for l in crate::core::model::limit_lines(&frames, &limits, length) {
                lines.push((Place::Edge(l), style::CHOSEN));
            }
        }
        (lines, names)
    }

    /// Every participant's highlights, each with who made it and the box
    /// of what it covers (design 199: drawn in their colour, with a chip).
    fn marks(&mut self, ws: &Workspace) -> Vec<Mark> {
        let picker = self.picker(ws);
        let mut out = Vec::new();
        for p in ws.session.people.all.values() {
            for h in &p.highlights {
                if let Some((lo, hi)) = picker.bounds_of(&h.entities) {
                    out.push(Mark {
                        participant: p.id.clone(),
                        name: p.name.clone(),
                        agent: p.kind == ryucad::live::Kind::Agent,
                        label: h.label.clone(),
                        lo,
                        hi,
                    });
                }
            }
        }
        out
    }

    /// Sketches' dimensions as labels where they aren't hidden behind a
    /// solid, in their states' colours; clicking one opens its value in
    /// the property panel.
    /// Each open annotation's pins on what is shown: a numbered marker in
    /// its author's colour, hollow when a pin is outdated; a click chooses
    /// the annotation and opens the tile. A pin with no point stands at
    /// the middle of its entity's mesh points.
    fn annotation_markers(
        &mut self,
        ui: &mut egui::Ui,
        ws: &mut Workspace,
        rect: egui::Rect,
        pr: &Projector,
    ) {
        use crate::core::annotations::At;
        if !self.annotations {
            return;
        }
        let shown: Vec<String> = ws.model.shown().iter().map(|s| s.to_string()).collect();
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        let markers = ws.annotations.markers(
            &shown,
            |k| ws.model.pose(k),
            |on| ws.model.placed_on(on),
            ws.markup_editing(),
        );
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let mut chosen = None;
        for m in markers {
            let at = match &m.at {
                At::Point(p) => *p,
                At::Entity(r) => {
                    let pts = self.picker(ws).points_of(std::slice::from_ref(r));
                    if pts.is_empty() {
                        continue;
                    }
                    let n = pts.len() as f64;
                    let s = pts
                        .iter()
                        .fold([0.0; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
                    [s[0] / n, s[1] / n, s[2] / n]
                }
            };
            let Some(n) = pr.ndc(at) else { continue };
            let s = egui::pos2(
                rect.min.x + ((n[0] + 1.0) / 2.0 * size[0]) as f32,
                rect.min.y + ((1.0 - n[1]) / 2.0 * size[1]) as f32,
            );
            if !rect.contains(s) {
                continue;
            }
            let colour = style::color32(style::participant(&m.by));
            let picked = ws.annotations.chosen_annotation.as_deref() == Some(m.id.as_str());
            let id = ui.scope_id().with(("annotation", &m.id, m.pin));
            egui::Area::new(id)
                .fixed_pos(s)
                .pivot(egui::Align2::CENTER_CENTER)
                .constrain_to(rect)
                .order(egui::Order::Middle)
                .show(ui.ctx(), |ui| {
                    let ink = if m.outdated {
                        colour
                    } else {
                        egui::Color32::WHITE
                    };
                    let text = egui::RichText::new(format!("#{}", m.number))
                        .strong()
                        .color(ink);
                    // On one line: the area keeps last frame's size (#733).
                    let mut b = egui::Button::new(text)
                        .small()
                        .corner_radius(9.0)
                        .wrap_mode(egui::TextWrapMode::Extend);
                    b = if m.outdated {
                        b.fill(egui::Color32::TRANSPARENT)
                            .stroke(egui::Stroke::new(1.5, colour))
                    } else {
                        b.fill(colour).stroke(egui::Stroke::NONE)
                    };
                    if picked {
                        b = b.stroke(egui::Stroke::new(2.0, style::color32(style::SELECTED)));
                    }
                    if ui.add(b).on_hover_text(&m.comment).clicked() {
                        chosen = Some(m.id.clone());
                    }
                });
        }
        if let Some(id) = chosen {
            ws.choose_annotation(Some(&id));
            self.ran = Some(("annotations.show", None));
        }
    }

    /// Each open uncertainty mark's pins on what is shown (design 1087):
    /// a "?" on a rounded square in the marks' colour, apart from notes'
    /// numbered round pins, under `display.assumptions`. An entity pin
    /// stands at the middle of its entity's mesh points, a feature pin at
    /// its body's, a parameter pin nowhere. A click shows the mark and
    /// opens the Assumptions tile.
    fn assumption_markers(
        &mut self,
        ui: &mut egui::Ui,
        ws: &mut Workspace,
        rect: egui::Rect,
        pr: &Projector,
    ) {
        use crate::core::annotations::MarkAt;
        if !self.assumptions {
            return;
        }
        let shown: Vec<String> = ws.model.shown().iter().map(|s| s.to_string()).collect();
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        let places = ws.annotations.assumption_places(&shown);
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let mut chosen = None;
        for (k, (id, comment, at)) in places.into_iter().enumerate() {
            let pts = match &at {
                MarkAt::Point(p) => vec![*p],
                MarkAt::Entity(r) => self.picker(ws).points_of(std::slice::from_ref(r)),
                MarkAt::Feature(f) => match feature_body(ws, f) {
                    Some(key) => self.picker(ws).points(Some(&key)),
                    None => Vec::new(),
                },
            };
            if pts.is_empty() {
                continue;
            }
            let n = pts.len() as f64;
            let sum = pts
                .iter()
                .fold([0.0; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
            let Some(ndc) = pr.ndc([sum[0] / n, sum[1] / n, sum[2] / n]) else {
                continue;
            };
            let s = egui::pos2(
                rect.min.x + ((ndc[0] + 1.0) / 2.0 * size[0]) as f32,
                rect.min.y + ((1.0 - ndc[1]) / 2.0 * size[1]) as f32,
            );
            if !rect.contains(s) {
                continue;
            }
            let picked = ws.annotations.chosen_assumption.as_deref() == Some(id.as_str());
            egui::Area::new(ui.scope_id().with(("assumption", &id, k)))
                .fixed_pos(s)
                .pivot(egui::Align2::CENTER_CENTER)
                .constrain_to(rect)
                .order(egui::Order::Middle)
                .show(ui.ctx(), |ui| {
                    let text = egui::RichText::new("?")
                        .strong()
                        .color(egui::Color32::BLACK);
                    // A rounded square, where notes' pins are round.
                    let mut b = egui::Button::new(text)
                        .small()
                        .corner_radius(3.0)
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .fill(style::color32(style::ASSUMPTION))
                        .stroke(egui::Stroke::NONE);
                    if picked {
                        b = b.stroke(egui::Stroke::new(2.0, style::color32(style::SELECTED)));
                    }
                    if ui.add(b).on_hover_text(&comment).clicked() {
                        chosen = Some(id.clone());
                    }
                });
        }
        if let Some(id) = chosen {
            self.show_assumption(ws, &id);
            self.ran = Some(("annotations.assumptions", None));
        }
    }

    fn dimension_labels(
        &mut self,
        ui: &mut egui::Ui,
        ws: &mut Workspace,
        rect: egui::Rect,
        pr: &Projector,
    ) {
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let open = ws
            .forms
            .dimension
            .as_ref()
            .map(|f| (f.part.clone(), f.sketch.clone(), f.constraint.clone()));
        let mut chosen = None;
        let drawings: Vec<_> = ws
            .model
            .drawn_sketches()
            .map(|(k, d)| (k.clone(), std::sync::Arc::clone(d)))
            .collect();
        for (key, d) in drawings {
            for l in &d.labels {
                let Some(n) = pr.ndc(l.at) else { continue };
                let s = egui::pos2(
                    rect.min.x + ((n[0] + 1.0) / 2.0 * size[0]) as f32,
                    rect.min.y + ((1.0 - n[1]) / 2.0 * size[1]) as f32,
                );
                if !rect.contains(s) || self.picker(ws).hidden(pr, l.at) {
                    continue;
                }
                let me = (key.0.clone(), key.1.clone(), l.constraint.clone());
                let color = match (open.as_ref() == Some(&me), l.state) {
                    (true, _) => style::color32(style::SELECTED),
                    (_, ConstraintState::Ok) => ui.visuals().text_color(),
                    (_, ConstraintState::Redundant) => style::color32(ryucad::render::SKETCH_OVER),
                    (_, ConstraintState::Conflicting) => {
                        style::color32(ryucad::render::SKETCH_FAILING)
                    }
                };
                let id = ui.scope_id().with(("dimension", &key, &l.constraint));
                egui::Area::new(id)
                    .fixed_pos(s)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .constrain_to(rect)
                    .order(egui::Order::Middle)
                    .show(ui.ctx(), |ui| {
                        let text = egui::RichText::new(&l.text).color(color).small();
                        let r = ui
                            .add(egui::Button::new(text).small())
                            .on_hover_text(format!("{} {} of {}", l.ty, l.constraint, key.1));
                        if r.clicked() {
                            chosen = Some(me.clone());
                        }
                    });
            }
        }
        if let Some(c) = chosen {
            ws.open_dimension(Some(c));
        }
    }

    /// Each datum's, path's and helix's reference beside it, where no face
    /// hides it, as renders write them.
    fn datum_labels(&mut self, ui: &egui::Ui, ws: &Workspace, rect: egui::Rect, pr: &Projector) {
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let painter = ui.painter_at(rect);
        let font = egui::FontId::proportional(11.0);
        let picker = self.picker(ws);
        for m in picker.marks() {
            let Some(n) = pr.ndc(m.label) else { continue };
            let s = egui::pos2(
                rect.min.x + ((n[0] + 1.0) / 2.0 * size[0]) as f32,
                rect.min.y + ((1.0 - n[1]) / 2.0 * size[1]) as f32,
            );
            if !rect.contains(s) || picker.hidden(pr, m.label) {
                continue;
            }
            painter.text(
                s + egui::vec2(4.0, -4.0),
                egui::Align2::LEFT_BOTTOM,
                &m.reference,
                font.clone(),
                style::color32(m.color()),
            );
        }
    }

    /// The flat view's bend notes (`UP 90° R1 K0.44`) at each bend line's
    /// middle, in its colour, where no face hides it, as `render --flat`
    /// writes them.
    fn bend_notes(&mut self, ui: &egui::Ui, ws: &Workspace, rect: egui::Rect, pr: &Projector) {
        let Some(l) = ws
            .model
            .flat_view
            .as_ref()
            .and_then(|v| v.lines.as_ref())
            .filter(|_| ws.model.flat.is_some())
        else {
            return;
        };
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let painter = ui.painter_at(rect);
        let font = egui::FontId::proportional(11.0);
        let picker = self.picker(ws);
        for b in &l.lines {
            let at = b.middle();
            let Some(n) = pr.ndc(at) else { continue };
            let s = egui::pos2(
                rect.min.x + ((n[0] + 1.0) / 2.0 * size[0]) as f32,
                rect.min.y + ((1.0 - n[1]) / 2.0 * size[1]) as f32,
            );
            if !rect.contains(s) || picker.hidden(pr, at) {
                continue;
            }
            painter.text(
                s + egui::vec2(4.0, -4.0),
                egui::Align2::LEFT_BOTTOM,
                &b.note,
                font.clone(),
                style::color32(b.colour()),
            );
        }
    }

    /// Draws the viewport into `ui`'s remaining space and handles its
    /// input. `gpu` is the window's wgpu state (`None` with no adapter).
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ws: &mut Workspace,
        gpu: Option<&egui_wgpu::RenderState>,
    ) {
        let rect = ui.available_rect_before_wrap();
        self.rect = rect;
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        // A turn to a view moves on, and the session hears of each step.
        self.now = ui.input(|i| i.time);
        // The Markup bar holds the camera at its view (design 423): every
        // view mark lies in that view's plane.
        match ws.annotations.markup.as_ref() {
            Some(m) if !self.nav.locked || self.nav.camera != m.camera => {
                self.nav.lock(m.camera.clone());
                ws.share_camera(&self.nav.camera);
            }
            None if self.nav.locked => self.nav.unlock(),
            _ => {}
        }
        if self.nav.moving() {
            if self.nav.step(self.now) {
                ui.ctx().request_repaint();
            }
            ws.share_camera(&self.nav.camera);
        }
        // A view normal to a face, as the daemon worked it out, framed
        // for this viewport.
        if let Some(c) = ws.view.looked.take() {
            let points = self.picker(ws).points(None);
            if !points.is_empty() {
                let to = view::refit_points(&c, &points, self.aspect());
                self.turn(ws, to);
            }
        }
        // Showing another part frames it, as the first view frames the
        // model: whatever the camera was, the shown part may be elsewhere.
        if std::mem::take(&mut ws.view.refocused) {
            self.landing = None;
            let left = ws.view.land_on.take();
            self.framed = left.is_some();
            if let Some(c) = left {
                self.nav.turn = None;
                self.nav.camera = c;
                ws.share_camera(&self.nav.camera);
            }
        }
        // Meshes arrive a body at a time: frame what has come so far, and
        // again as more comes, until it has all come. A part shown empty
        // is framed again as an agent's first geometry grows (a point, a
        // line, a sketch) until it has a body: framed on its first point
        // alone, the rest of the build landed off screen (#673). The
        // person's own camera (`moved`, `turn`, Zoom to fit) ends it, and
        // following another's camera holds it. Many bodies at once are
        // framed over several frames (#2465).
        if !self.framed && ws.session.following.is_none() && self.bounds(ws).is_some() {
            // The Markup bar holds the camera: nothing to work out.
            let whole = self.nav.locked || self.land(ws, self.landing_work);
            if !whole {
                ui.ctx().request_repaint();
            }
            self.framed = whole && ws.idle() && ws.model.drawn().next().is_some();
        }
        if self.framed {
            self.landing = None;
        }
        // A chosen annotation's view, once the part it was made on is
        // shown and framed (#776): turned to on the next frame.
        if self.framed
            && ws
                .view
                .looked_on
                .as_ref()
                .is_some_and(|(p, _)| ws.model.shown().contains(&p.as_str()))
        {
            ws.view.looked = ws.view.looked_on.take().map(|(_, c)| c);
        }
        // Following, the window shows the other's camera, and shares it as
        // its own: what it shows.
        if let Some(c) = ws.followed_camera()
            && *c != self.nav.camera
            && self.nav.turn.as_ref().is_none_or(|t| t.to != *c)
        {
            // Eased there, as a turn to a view is.
            if self.nav.turn_to(c.clone(), self.now) {
                ws.share_camera(&self.nav.camera);
            }
            ui.ctx().request_repaint();
        }
        // Following the agents' work (#812): what agents changed in the
        // last 5 s kept in frame, eased out to and never in. A followed
        // camera holds it, the first framing comes first, and a hand on
        // the camera pauses it (`Workspace::hand_moved`).
        if ws.follows_work() && self.framed && ws.view.work.pending() {
            let now = std::time::Instant::now();
            let picker = self.picker(ws);
            let work = ws.view.work.bounds(now, &ws.model, picker);
            let from = self
                .nav
                .turn
                .as_ref()
                .map_or(&self.nav.camera, |t| &t.to)
                .clone();
            let sight = crate::core::work::Sight {
                camera: &from,
                aspect: self.aspect(),
                following: ws.session.following.is_some(),
                every: ws.publish_every(),
            };
            if let Some(to) = ws.view.work.frame(now, &sight, work) {
                // Eased there, as a turn to a view is.
                if self.nav.turn_to(to, self.now) {
                    ws.share_camera(&self.nav.camera);
                }
                ui.ctx().request_repaint();
            }
            // Look again when the pause or the last ease lapses.
            if let Some(after) = ws.view.work.wake_in(now, sight.every) {
                ui.ctx().request_repaint_after(after);
            }
        }
        let aspect = f64::from(rect.width().max(1.0) / rect.height().max(1.0));
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let local = |p: egui::Pos2| [f64::from(p.x - rect.min.x), f64::from(p.y - rect.min.y)];
        // What is under the mouse: the cube's widget, else the model.
        let pr = self.projector(ws, aspect);
        let over_cube = response.hover_pos().is_some_and(|p| self.on_cube(p));
        self.cube_hover = match response.hover_pos() {
            Some(p) if over_cube && !response.dragged() => {
                self.cube_widget().hit(&self.nav.camera, [p.x, p.y])
            }
            _ => None,
        };
        let filter = self.filter;
        let stepped = (response.hover_pos()).and_then(|p| self.stepped(ws, local(p), size));
        self.hover = match response.hover_pos() {
            Some(p) if !response.dragged() && !over_cube => {
                let _p = crate::core::clock::enter("hover");
                let at = HoverAt {
                    px: local(p),
                    size,
                    camera: self.nav.camera.clone(),
                    picker: self.picker(ws).id(),
                    filter,
                    body: stepped,
                };
                let pick = |p: &Picker, at: &HoverAt, check: bool| match &at.body {
                    Some(b) => p.pick_body(&pr, size, at.px, filter, b),
                    None if check => p.pick_check(&pr, size, at.px, filter),
                    None => p.pick_with(&pr, size, at.px, filter),
                };
                match &self.hovered_at {
                    // Nothing the pick reads has moved: its answer stands.
                    Some((was, hit)) if *was == at => {
                        let hit = hit.clone();
                        // Debug builds (every test) check the cache.
                        #[cfg(debug_assertions)]
                        {
                            let fresh = pick(self.picker(ws), &at, true);
                            debug_assert_eq!(hit, fresh, "the hover's cache is stale");
                        }
                        hit
                    }
                    _ => {
                        let hit = pick(self.picker(ws), &at, false);
                        self.hovered_at = Some((at, hit.clone()));
                        hit
                    }
                }
            }
            _ => None,
        };
        // An entity of Select other…'s list under the pointer is
        // pre-highlighted.
        if let Some(o) = &self.others
            && let Some(i) = o.hovered
        {
            self.hover = o.hits.get(i).cloned();
        }
        // Measure's hover preview (35.D, design 1087): the picks and the
        // body entity under a resting pointer, closed forms only.
        if ws.view.measure.on {
            let still = !ui.input(|i| i.pointer.any_down());
            let hovered = self
                .hover
                .as_ref()
                .filter(|h| still && h.rev.is_none())
                .filter(|h| matches!(h.kind, ryucad::entity::Target::Body(_)))
                .map(|h| serde_json::json!(h.entity));
            let waiting = hovered.is_some();
            let picks = ws.view.measure.picks.clone();
            if let Some(ask) = ws.view.measure.preview.hover(&picks, hovered, self.now) {
                ws.measure_preview(ask);
            }
            if waiting {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(
                        crate::core::measure::PREVIEW_REST,
                    ));
            }
        }
        // Navigation.
        let (buttons, modifiers, wheel, fingers, pinch) = ui.input(|i| {
            let b = Buttons {
                primary: i.pointer.button_down(PointerButton::Primary),
                secondary: i.pointer.button_down(PointerButton::Secondary),
                middle: i.pointer.button_down(PointerButton::Middle),
            };
            let m = Modifiers {
                shift: i.modifiers.shift,
                ctrl: i.modifiers.command,
            };
            (
                b,
                m,
                i.smooth_scroll_delta.y,
                Fingers::of(&i.raw.events),
                i.zoom_delta(),
            )
        });
        // Turn about the centre of what the view shows (`ui.orbit_pivot`
        // `centre`, as SolidWorks's); with `cursor`, about the model under
        // `at`, from the background about what is in the middle of the
        // view (the target may be well off the model after zooming
        // towards a point), else the model's middle.
        let pivot = |view: &mut View, ws: &Workspace, at: Option<egui::Pos2>| {
            let centre = view
                .bounds(ws)
                .map(|(lo, hi)| [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0));
            if view.nav.pivot == crate::core::nav::Pivot::Centre {
                return centre;
            }
            let middle = [size[0] / 2.0, size[1] / 2.0];
            let picked = at
                .and_then(|p| view.picker(ws).pick(&pr, size, local(p)))
                .or_else(|| view.picker(ws).pick(&pr, size, middle))
                .map(|h| h.point);
            picked.or(centre)
        };
        let length = self.handle_length(ws);
        // While the Markup bar is open the left button draws marks: it
        // picks, selects and moves nothing.
        let marking = ws.annotations.markup.is_some();
        if marking {
            self.markup_input(ui, ws, &response, &pr, rect, modifiers.shift);
        }
        if response.drag_started() && !marking {
            // Where the button went down: a drag starts only once the
            // pointer has moved a little, maybe onto the model.
            let pressed = ui.input(|i| i.pointer.press_origin());
            self.pivot = pivot(self, ws, pressed.or(response.interact_pointer_pos()));
            // A handle under the press is dragged, before anything else.
            if buttons.primary
                && let Some(p) = pressed.filter(|p| !self.on_cube(*p))
            {
                let at = local(p);
                if ws
                    .assembly
                    .mover
                    .as_mut()
                    .is_some_and(|m| m.grab(&pr, size, at, length))
                {
                    self.handle = Some(Handle::Mover);
                } else if ws
                    .assembly
                    .explodes
                    .adding
                    .as_mut()
                    .is_some_and(|a| a.grab(&pr, size, at, length))
                {
                    self.handle = Some(Handle::Step);
                } else if ws.view.sections.handles && ws.view.sections.grab(&pr, size, at, length) {
                    self.handle = Some(Handle::Section);
                }
            }
            // A left-drag on an assembly's instance moves it, where the
            // left button doesn't navigate (in ryucad's own style, with
            // Ctrl/Cmd); one that can't move says why.
            let moves = buttons.primary
                && (self.nav.style != crate::core::nav::Navigation::Ryucad || modifiers.ctrl);
            let on = pressed
                .filter(|p| !self.on_cube(*p))
                .and_then(|p| self.picker(ws).pick(&pr, size, local(p)))
                .filter(|h| h.rev.is_none() && matches!(h.kind, ryucad::entity::Target::Body(_)));
            if moves
                && self.handle.is_none()
                && let Some(h) = on
            {
                let key = (h.part.clone(), h.feature.clone());
                match ws.model.movable(&key) {
                    Ok(_)
                        if matches!(
                            ws.control("assembly.move"),
                            crate::core::modes::Gate::Refuse(_)
                        ) && ws.model.parts.get(&h.part).is_some_and(|p| p.assembly) =>
                    {
                        // View changes nothing: the drag orbits instead.
                        ws.assembly.drag_note =
                            Some("View only: Annotate or Direct edit moves an instance".into());
                    }
                    Ok((part, instance)) if ws.model.parts[&part].assembly => {
                        ws.assembly.drag_note = None;
                        self.grab = Some((part, instance, h.point));
                    }
                    Ok(_) => {}
                    Err(why) if ws.model.parts.get(&h.part).is_some_and(|p| p.assembly) => {
                        ws.assembly.drag_note = Some(why);
                    }
                    Err(_) => {}
                }
            }
        }
        if response.dragged()
            && let Some(handle) = self.handle
            && let Some(p) = response.interact_pointer_pos()
        {
            match handle {
                Handle::Section => ws.view.sections.drag(&pr, size, local(p), length),
                Handle::Step => {
                    if let Some(a) = ws.assembly.explodes.adding.as_mut() {
                        a.drag(&pr, size, local(p), length);
                    }
                    ws.sync_explode();
                }
                Handle::Mover => {
                    let unit = ws.unit();
                    if let Some(m) = ws.assembly.mover.as_mut() {
                        let snap = match m.grip {
                            Some(crate::core::mover::Grip::Ring(_)) => {
                                crate::core::mover::angle_step(modifiers.shift)
                            }
                            _ => crate::core::mover::length_step(unit, modifiers.shift),
                        };
                        m.drag(&pr, size, local(p), length, Some(snap));
                    }
                    ws.preview_move();
                }
            }
            ui.ctx().request_repaint();
        } else if response.dragged()
            && let Some((part, instance, grabbed)) = self.grab.clone()
            && let Some(p) = response.interact_pointer_pos()
        {
            // Across the plane through the point grabbed, facing the eye.
            let (_, _, f) = pr.camera.basis();
            let l = local(p);
            let (o, d) = pr.ray([2.0 * l[0] / size[0] - 1.0, 1.0 - 2.0 * l[1] / size[1]]);
            let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let along = dot(d, f);
            if along.abs() > 1e-9 {
                let t = dot(sub(grabbed, o), f) / along;
                let q = [0, 1, 2].map(|k| o[k] + d[k] * t);
                ws.drag_to(&part, &instance, sub(q, grabbed));
            }
        } else if response.dragged() {
            let g = self.nav.style.gesture(buttons, modifiers);
            if g != Gesture::None {
                let d = response.drag_delta();
                self.nav
                    .drag(g, [d.x, d.y], rect.height().max(1.0), self.pivot);
                self.dragging = Some(g);
                self.moved(ws);
            }
        }
        // An orbit or pan let go quickly glides on.
        if response.drag_stopped()
            && let Some(g) = self.dragging.take()
        {
            let v = ui.input(|i| i.pointer.velocity());
            self.nav
                .let_go(g, [v.x, v.y], rect.height().max(1.0), self.pivot, self.now);
            if self.nav.moving() {
                ui.ctx().request_repaint();
            }
        }
        if response.drag_stopped() && self.grab.take().is_some() {
            ws.drop_drag();
        }
        // A handle let go writes what it moved.
        if response.drag_stopped() {
            match self.handle.take() {
                Some(Handle::Section) => {
                    if let Some(planes) = ws.view.sections.release() {
                        ws.set_sections(planes);
                    }
                }
                Some(Handle::Step) => ws.finish_step(),
                // Letting go keeps the value: Enter in its field sends it.
                Some(Handle::Mover) => {
                    if let Some(m) = ws.assembly.mover.as_mut() {
                        m.release();
                    }
                    self.mover_focus = true;
                }
                None => {}
            }
        }
        // Two fingers on a trackpad pan, or with Shift orbit; a wheel (and
        // a pinch) zooms.
        if response.hovered() && fingers.delta != egui::Vec2::ZERO {
            let height = rect.height().max(1.0);
            let d = [-fingers.delta.x, -fingers.delta.y];
            if fingers.shift {
                if fingers.start || self.finger_pivot.is_none() {
                    self.finger_pivot = pivot(self, ws, response.hover_pos());
                }
                self.nav.drag(Gesture::Orbit, d, height, self.finger_pivot);
            } else {
                // The model follows the fingers, as content does.
                self.nav.drag(Gesture::Pan, [-d[0], -d[1]], height, None);
            }
            self.moved(ws);
        }
        if fingers.end {
            self.finger_pivot = None;
        }
        let scroll = if fingers.any { 0.0 } else { wheel };
        let pinched = (pinch - 1.0).abs() > f32::EPSILON;
        if response.hovered() && (scroll != 0.0 || pinched) {
            // Towards the model under the mouse; over the background,
            // towards where the mouse is at the depth of the model's
            // middle (unless that is behind the eye: then the target).
            let toward = response.hover_pos().and_then(|p| {
                let p = local(p);
                let hit = self.picker(ws).pick(&pr, size, p).map(|h| h.point);
                hit.or_else(|| {
                    let (lo, hi) = self.bounds(ws)?;
                    let middle = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
                    pr.ndc(middle)?;
                    let ndc = [2.0 * p[0] / size[0] - 1.0, 1.0 - 2.0 * p[1] / size[1]];
                    Some(pr.at_depth(ndc, middle))
                })
            });
            if pinched {
                self.nav.pinch(pinch, toward);
            } else {
                self.nav.scroll(scroll, toward);
            }
            self.moved(ws);
        }
        // Picking.
        // A face picked in a compare's ghost isn't in the working model:
        // it can't be selected, only described and its reference copied.
        let ghost = self.hover.as_ref().is_some_and(|h| h.rev.is_some());
        // In the Measure tool a pick of a face, edge or vertex is measured,
        // not selected.
        let measuring = ws.view.measure.on
            && self
                .hover
                .as_ref()
                .is_some_and(|h| matches!(h.kind, ryucad::entity::Target::Body(_)));
        // A click on the cube turns the view; it never picks.
        if response.clicked()
            && over_cube
            && let Some(hit) = self.cube_hover
        {
            self.cube_click(ws, hit);
        }
        let mut clicked = response.clicked() && !over_cube && !marking;
        // A click on a Move handle opens its value at 0, to type; it never
        // picks.
        if clicked
            && let Some(p) = response.interact_pointer_pos()
            && let Some(m) = ws.assembly.mover.as_mut()
            && m.grab(&pr, size, local(p), length)
        {
            m.release();
            self.mover_focus = true;
            clicked = false;
        }
        // While the Mate dialog waits on a pick, a click picks a face, edge
        // or vertex of an occurrence for it; it never selects.
        if clicked
            && ws
                .assembly
                .mating
                .as_ref()
                .is_some_and(|d| d.next().is_some())
            && let Some(p) = response.interact_pointer_pos()
        {
            let hit = self.picker(ws).pick_with(
                &pr,
                size,
                local(p),
                crate::core::pick::Filter::connectors(),
            );
            match hit.filter(|h| h.rev.is_none()) {
                Some(h) => {
                    ws.mate_pick(&h.entity).ok();
                }
                None => {
                    if let Some(d) = ws.assembly.mating.as_mut() {
                        d.note = Some("Click a face, edge or vertex of an instance.".into());
                    }
                }
            }
            clicked = false;
        }
        // R held (#1275): the click sets the rotation centre or axis to
        // what is under it, or on empty space clears it; it never picks.
        if clicked && ui.input(|i| i.key_down(egui::Key::R)) {
            let about = self
                .hover
                .as_ref()
                .filter(|h| h.rev.is_none())
                .map(|h| ryucad::proto::OrbitArg::Entity(h.entity.clone()));
            ws.rotate_about(about);
            clicked = false;
        }
        // The Move tool previews its value as it changes.
        if ws.assembly.mover.is_some() {
            ws.preview_move();
        }
        // In X-ray a plain click again where the last one was takes the
        // next body under it.
        if clicked && !measuring && !ghost {
            match response.interact_pointer_pos() {
                Some(p) if ws.model.xray && !modifiers.shift && !modifiers.ctrl => {
                    self.click_step(ws, &pr, local(p), size);
                }
                _ => self.step = None,
            }
        }
        // With whole bodies picked, a click chooses the solid or the
        // occurrence under it, as its row in the tree does.
        let body = self
            .hover
            .as_ref()
            .filter(|h| {
                self.filter.bodies
                    && h.rev.is_none()
                    && h.kind != ryucad::entity::Target::Occurrence
            })
            .and_then(|h| body_row(ws, &(h.part.clone(), h.feature.clone())));
        if clicked && !ghost && !measuring && self.filter.bodies {
            match body {
                Some(key) => crate::ui::tiles::tree::choose(ws, self, Some(key), false, false),
                None => self.unchoose(ws),
            }
        } else if clicked && !ghost && measuring {
            // Alt+click, or any click on a face or edge under Points only,
            // offers the entity's snap points (35.D); else it is the pick.
            let h = self.hover.clone().expect("a pick");
            let alt = ui.input(|i| i.modifiers.alt);
            let vertex = matches!(
                h.kind,
                ryucad::entity::Target::Body(ryucad::entity::EntityKind::Vertex)
            );
            if (alt || ws.view.measure.points_only) && !vertex {
                let at = response
                    .interact_pointer_pos()
                    .map_or([rect.center().x, rect.center().y], |p| [p.x, p.y]);
                ws.measure_snaps(h.entity, h.kind, at);
            } else {
                ws.measure_pick(serde_json::json!(h.entity));
            }
        } else if clicked && !ghost {
            let add = modifiers.shift || modifiers.ctrl;
            // Picking something else, or nothing, leaves the tree's choice.
            let keep = self
                .hover
                .as_ref()
                .is_some_and(|h| add || self.on_chosen(ws, &h.entity));
            if !keep && !(add && self.hover.is_none()) {
                self.unchoose(ws);
            }
            match (&self.hover, add) {
                (Some(h), false) => ws.select(vec![h.entity.clone()], SelectMode::Replace),
                (Some(h), true) => {
                    let mine = ws.myself().is_some_and(|m| m.selection.contains(&h.entity));
                    let mode = if mine {
                        SelectMode::Remove
                    } else {
                        SelectMode::Add
                    };
                    ws.select(vec![h.entity.clone()], mode);
                }
                (None, false) => ws.select(Vec::new(), SelectMode::Replace),
                (None, true) => {}
            }
        }
        if response.secondary_clicked() && !over_cube {
            self.menu = self.hover.clone();
            self.menu_at = response
                .interact_pointer_pos()
                .or(response.hover_pos())
                .map(local);
        }
        // Visibility, with SolidWorks' keys by default: Tab hides the
        // occurrence (or solid) under the mouse, Shift+Tab shows those
        // hidden under it, Ctrl+Shift+Tab shows everything. The keys are
        // the viewport's commands' (`view.hide_under`, `view.show_under`,
        // `view.show_all`), taken by `take_keys` before egui could move
        // focus with them. Typing in a field keeps its keys.
        let tabs = std::mem::take(&mut self.tabs);
        // With the viewport's keyboard: the arrows orbit, Shift and the
        // arrows pan, + and - move closer and away.
        for id in &tabs {
            if self.nav.key(id) {
                self.moved(ws);
            }
        }
        // B swaps a compare's sides (design 447): `take_keys` took it
        // over the viewport.
        if tabs.contains(&"view.compare_swap") {
            ws.swap_compare();
        }
        if tabs.contains(&"view.xray") {
            ws.set_xray(!ws.model.xray);
        }
        self.hovered = response.hovered();
        if response.hovered() && !ui.ctx().text_edit_focused() {
            let all = tabs.contains(&"view.show_all");
            let show = tabs.contains(&"view.show_under");
            let hide = tabs.contains(&"view.hide_under");
            let at = response.hover_pos().map(local);
            if all {
                ws.set_visibility(Vec::new(), Vec::new(), Vec::new(), true);
            } else if show && let Some(p) = at {
                // Every hidden body the ray meets, and what picking would
                // find there (an edge or vertex within reach of the mouse).
                let hidden = Picker::of_hidden(&ws.model);
                let mut under = hidden.bodies_under(&pr, size, p);
                under.extend(
                    hidden
                        .pick(&pr, size, p)
                        .map(|h| (h.part.clone(), h.feature.clone())),
                );
                let mut leaves: Vec<String> = under.iter().map(|k| ws.model.leaf(k)).collect();
                leaves.sort();
                leaves.dedup();
                if !leaves.is_empty() {
                    ws.set_visibility(Vec::new(), leaves, Vec::new(), false);
                }
            } else if hide
                && let Some(h) = self.hover.as_ref().filter(|h| {
                    h.rev.is_none() && matches!(h.kind, ryucad::entity::Target::Body(_))
                })
            {
                let leaf = ws.model.leaf(&(h.part.clone(), h.feature.clone()));
                ws.set_visibility(vec![leaf], Vec::new(), Vec::new(), false);
                self.hover = None;
            }
        }
        // Drawing: what is in view, each at its level of detail, the
        // levels not here yet fetched nearest first.
        let painted = self.painted(ws);
        let height = f64::from(rect.height() * ui.ctx().pixels_per_point());
        let (drawn, wanted) = {
            let _p = crate::core::clock::enter("levels");
            let (drawn, wanted) = crate::core::lod::choose(&ws.model, self.picker(ws), &pr, height);
            // Within what the window may keep on its adapter.
            let budget = ws
                .session
                .settings
                .get("display.gpu_memory")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(2 << 30);
            crate::core::lod::within(&ws.model, &pr, drawn, wanted, budget)
        };
        ws.fetch_levels(wanted);
        match gpu {
            Some(rs) => self.draw(ui, ws, rs, rect, &pr, (&painted, &drawn)),
            None => {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "No graphics adapter: use `ryucad render` to see the model",
                    egui::FontId::proportional(14.0),
                    ui.visuals().text_color(),
                );
            }
        }
        // How far a rotation axis is drawn each way: the model's box's
        // diagonal (#1275).
        let reach = self.bounds(ws).map_or(0.05, |(lo, hi)| {
            let e = [0, 1, 2].map(|k| hi[k] - lo[k]);
            (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt()
        });
        let painter = ui.painter_at(rect);
        let to_screen = |p: [f64; 3]| {
            pr.ndc(p).map(|n| {
                egui::pos2(
                    rect.min.x + ((n[0] + 1.0) / 2.0 * size[0]) as f32,
                    rect.min.y + ((1.0 - n[1]) / 2.0 * size[1]) as f32,
                )
            })
        };
        for (place, c) in &painted.over {
            let width = 3.0;
            let stroke = egui::Stroke::new(width, style::color32(*c));
            match place {
                Place::Edge(points) => {
                    for w in points.windows(2) {
                        if let (Some(a), Some(b)) = (to_screen(w[0]), to_screen(w[1])) {
                            painter.line_segment([a, b], stroke);
                        }
                    }
                }
                Place::Vertex(p) => {
                    if let Some(s) = to_screen(*p) {
                        painter.circle_filled(s, 4.5, style::color32(*c));
                    }
                }
                Place::Face(..) => {}
            }
        }
        if self.sketches {
            self.dimension_labels(ui, ws, rect, &pr);
        }
        if self.datums {
            self.datum_labels(ui, ws, rect, &pr);
        }
        self.bend_notes(ui, ws, rect, &pr);
        self.annotation_markers(ui, ws, rect, &pr);
        self.assumption_markers(ui, ws, rect, &pr);
        self.redline_marks(ui, ws, rect, &pr);
        // The active section plane's handles, a new step's arrows, and an
        // explode's trails from where occurrences are to where it puts
        // them.
        let accent = style::color32(style::SELECTED);
        let handle = egui::Stroke::new(2.5, accent);
        let arrow = |painter: &egui::Painter, a: &crate::core::gizmo::Arrow| {
            if let Some((b, t)) = a.on_screen(&pr, size) {
                let at =
                    |q: [f64; 2]| egui::pos2(rect.min.x + q[0] as f32, rect.min.y + q[1] as f32);
                painter.line_segment([at(b), at(t)], handle);
                painter.circle_filled(at(t), 4.5, accent);
            }
        };
        if ws.view.sections.handles
            && let Some((a, rings)) = ws.view.sections.gizmo(length)
        {
            arrow(&painter, &a);
            for r in rings {
                let pts: Vec<egui::Pos2> = r
                    .on_screen(&pr, size, 48)
                    .into_iter()
                    .map(|q| egui::pos2(rect.min.x + q[0] as f32, rect.min.y + q[1] as f32))
                    .collect();
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.5, accent)));
            }
        }
        if let Some(a) = &ws.assembly.explodes.adding {
            for x in a.arrows(length) {
                arrow(&painter, &x);
            }
        }
        if ws.assembly.mover.is_some() {
            self.mover_handles(ui, ws, rect, &pr, length);
        }
        if let Some(part) = ws.assembly.explodes.part.clone()
            && ws.assembly.explodes.current(&part).is_some()
        {
            let _p = crate::core::clock::enter("trails");
            let trail = egui::Stroke::new(1.0, style::color32(ryucad::render::TRAIL));
            let (seen, mut dashes) = (rect.expand(1.0), Vec::new());
            for t in self.trails.lines(&ws.assembly.explodes, &part, &ws.model) {
                let pts: Vec<egui::Pos2> = t.iter().filter_map(|p| to_screen(*p)).collect();
                // One wholly off the view would only be clipped.
                if egui::Rect::from_points(&pts).intersects(seen) {
                    egui::Shape::dashed_line_many(&pts, trail, 6.0, 4.0, &mut dashes);
                }
            }
            painter.extend(dashes);
        }
        // The Measure tool's dimension, a clearance shown, a centre of
        // mass: lines and marks over the model.
        let mut lines: Vec<DimLine> = Vec::new();
        self.dimension_labels.clear();
        let reading_lines =
            |r: &crate::core::measure::Reading, colour: egui::Color32, lines: &mut Vec<DimLine>| {
                if let Some((a, b)) = r.line {
                    lines.push((a, b, r.label.clone(), colour));
                }
                // Two holes: their centres' line too (#1053).
                if let Some((a, b)) = r.centre_line {
                    lines.push((a, b, r.centre_label.clone(), colour));
                }
                // A chain: a line a segment (35.D).
                for (a, b, text) in &r.segments {
                    lines.push((*a, *b, Some(text.clone()), colour));
                }
            };
        if ws.view.measure.on {
            if let Some(r) = &ws.view.measure.reading {
                reading_lines(r, accent, &mut lines);
            }
            // Every kept result (35.D).
            for k in ws.view.measure.kept_drawn() {
                reading_lines(&k.reading, accent, &mut lines);
            }
            // The next result as it would be, greyed (35.D).
            if let Some((_, Ok(r))) = &ws.view.measure.preview.shown {
                let grey = style::color32(style::HOVER).gamma_multiply(0.5);
                reading_lines(r, grey, &mut lines);
            }
        }
        if let Some(c) = &ws.assembly.clearance
            && let Some(g) = c.shown.and_then(|k| c.gaps.get(k))
        {
            lines.push((g.points[0], g.points[1], Some(g.distance.clone()), accent));
        }
        // Others' shown measurements, in their colours (35.D).
        for (id, (_, r)) in &ws.view.shown {
            if let Some(r) = r {
                reading_lines(r, style::color32(style::participant(id)), &mut lines);
            }
        }
        // Each line's label placed with all the others at once, along
        // its line first (#1252, design 1087).
        let mut drawn = Vec::new();
        for (a, b, label, colour) in lines {
            let (Some(sa), Some(sb)) = (to_screen(a), to_screen(b)) else {
                continue;
            };
            painter.line_segment([sa, sb], egui::Stroke::new(2.0, colour));
            painter.circle_filled(sa, 3.5, colour);
            painter.circle_filled(sb, 3.5, colour);
            if let Some(text) = label {
                let galley =
                    painter.layout_no_wrap(text.clone(), egui::FontId::proportional(13.0), colour);
                drawn.push((sa, sb, text, galley, colour));
            }
        }
        let wanted: Vec<crate::core::measure::Label> = drawn
            .iter()
            .map(|(sa, sb, _, g, _)| crate::core::measure::Label {
                a: [sa.x, sa.y],
                b: [sb.x, sb.y],
                size: [g.size().x, g.size().y],
            })
            .collect();
        let placed = crate::core::measure::labels(&wanted);
        for ((_, _, text, galley, colour), r) in drawn.into_iter().zip(placed) {
            let at = egui::Rect::from_min_max(egui::pos2(r[0], r[1]), egui::pos2(r[2], r[3]));
            painter.galley(at.min, galley, colour);
            self.dimension_labels.push((text, at));
        }
        // The snap chooser (35.D): an entity's snap points where it was
        // clicked; with none, Alt+click picks the entity itself.
        if let Some(s) = ws.view.measure.snaps.clone() {
            let points_only = ws.view.measure.points_only;
            let (mut chosen, mut close) = (None, false);
            egui::Area::new(ui.scope_id().with("measure snaps"))
                .fixed_pos(egui::pos2(s.at[0] + 8.0, s.at[1] + 8.0))
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| match &s.offered {
                        None => {
                            ui.spinner();
                        }
                        Some(list) if list.is_empty() && !points_only => {
                            chosen = Some(serde_json::json!(s.reference));
                        }
                        Some(list) => {
                            if list.is_empty() {
                                ui.label("No snap points here");
                            }
                            for (name, v) in list {
                                if ui.button(name).clicked() {
                                    chosen = Some(v.clone());
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                close = true;
                            }
                        }
                    });
                });
            if let Some(v) = chosen {
                ws.view.measure.snaps = None;
                ws.measure_pick(v);
            } else if close || !ws.view.measure.on {
                ws.view.measure.snaps = None;
            }
        }
        // The rotation centre or axis (#1275): a dashed line across the
        // model's box, or a small ring, in the measure lines' accent.
        if let Some(a) = ws.orbit_about().cloned() {
            let stroke = egui::Stroke::new(1.5, accent);
            match a.axis {
                Some(d) => {
                    let end = |s: f64| [0, 1, 2].map(|k| a.point_m[k] + d[k] * s * reach);
                    if let (Some(p), Some(q)) = (to_screen(end(-1.0)), to_screen(end(1.0))) {
                        painter.extend(egui::Shape::dashed_line(&[p, q], stroke, 8.0, 5.0));
                    }
                }
                None => {
                    if let Some(s) = to_screen(a.point_m) {
                        painter.circle_stroke(s, 6.0, stroke);
                    }
                }
            }
        }
        if let Some(c) = ws.view.mass.as_ref().and_then(|m| m.centre)
            && let Some(s) = to_screen(c)
        {
            let d = 6.0;
            let stroke = egui::Stroke::new(2.0, accent);
            painter.line_segment([s - egui::vec2(d, 0.0), s + egui::vec2(d, 0.0)], stroke);
            painter.line_segment([s - egui::vec2(0.0, d), s + egui::vec2(0.0, d)], stroke);
            painter.circle_stroke(s, d, stroke);
            painter.text(
                s + egui::vec2(d + 3.0, -d),
                egui::Align2::LEFT_BOTTOM,
                "centre of mass",
                egui::FontId::proportional(12.0),
                accent,
            );
        }
        let (_, frame_names) = self.mate_frames(ws);
        let swept = ws
            .model
            .swept
            .as_ref()
            .filter(|d| self.chosen.as_ref() == Some(&d.feature))
            .map(crate::core::sweeps::SweepDrawing::labels)
            .unwrap_or_default();
        for (name, at) in frame_names.into_iter().chain(swept) {
            if let Some(s) = to_screen(at).filter(|s| rect.contains(*s)) {
                painter.text(
                    s + egui::vec2(6.0, -6.0),
                    egui::Align2::LEFT_BOTTOM,
                    name,
                    egui::FontId::proportional(13.0),
                    style::color32(style::CHOSEN),
                );
            }
        }
        // Highlights in their participants' colours: an outline round what
        // each covers and a chip naming who and why; the chip's hover
        // gives a long label whole.
        for (i, m) in self.marks(ws).into_iter().enumerate() {
            let corners =
                (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { m.lo[a] } else { m.hi[a] }));
            let seen: Vec<egui::Pos2> = corners.filter_map(&to_screen).collect();
            if seen.is_empty() {
                continue;
            }
            let around = egui::Rect::from_points(&seen).expand(6.0);
            if !rect.intersects(around) {
                continue;
            }
            let colour = style::color32(style::participant(&m.participant));
            let round = around.width().min(around.height()) / 2.0;
            painter.rect_stroke(
                around,
                round,
                egui::Stroke::new(2.0, colour),
                egui::StrokeKind::Outside,
            );
            let mut text = m.name.clone();
            if let Some(l) = &m.label {
                text = format!("{text} · {l}");
            }
            let short = match text.chars().count() > 40 {
                true => format!("{}…", text.chars().take(39).collect::<String>()),
                false => text.clone(),
            };
            egui::Area::new(ui.scope_id().with(("highlight label", i)))
                .fixed_pos(around.right_top() + egui::vec2(-12.0, -9.0))
                // Moved in from the edges rather than over the panels.
                .constrain_to(rect)
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    let r = egui::Frame::new()
                        .fill(colour)
                        .corner_radius(9.0)
                        .inner_margin(egui::Margin::symmetric(6, 1))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let glyph = if m.agent { Icon::ROBOT } else { Icon::USER };
                                crate::ui::icon::show(ui, glyph, 12.0, egui::Color32::WHITE);
                                ui.label(
                                    egui::RichText::new(&short)
                                        .size(11.0)
                                        .color(egui::Color32::WHITE),
                                );
                            });
                        });
                    r.response.on_hover_text(text);
                });
        }
        // Each other participant's shown measurement: a chip in their
        // colour, "{name} · {label}", with Open in Measure (35.D).
        let mut open_spec = None;
        for (k, (id, (spec, r))) in ws.view.shown.iter().enumerate() {
            let Some(r) = r else { continue };
            let name = ws
                .session
                .people
                .get(id)
                .map_or_else(|| id.clone(), |p| p.name.clone());
            let text = match &r.label {
                Some(l) => format!("{name} · {l}"),
                None => name,
            };
            let colour = style::color32(style::participant(id));
            egui::Area::new(ui.scope_id().with(("shown measurement", k)))
                .fixed_pos(rect.left_top() + egui::vec2(12.0, 12.0 + 26.0 * k as f32))
                .constrain_to(rect)
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(colour)
                        .corner_radius(9.0)
                        .inner_margin(egui::Margin::symmetric(6, 1))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(&text)
                                        .size(11.0)
                                        .color(egui::Color32::WHITE),
                                );
                                if ui.small_button("Open in Measure").clicked() {
                                    open_spec = Some(spec.clone());
                                }
                            });
                        });
                });
        }
        if let Some(spec) = open_spec {
            ws.view.measure.set(true);
            ws.view.measure.open_spec(&spec);
            ws.measure_now();
        }
        // The cube and its menu, top right; the triad, bottom left.
        let dark = ui.visuals().dark_mode;
        if self.cube {
            let cube = self.cube_widget();
            crate::ui::cube::draw(&painter, &cube, &self.nav.camera, self.cube_hover, dark);
            let (lo, hi) = cube.menu();
            // Narrow padding, never wrapped: the button is the cube's
            // width, which a look's own padding would leave "Views" too
            // little of.
            let button = ui
                .scope(|ui| {
                    ui.spacing_mut().button_padding = egui::vec2(2.0, 0.0);
                    ui.put(
                        egui::Rect::from_min_max(
                            egui::pos2(lo[0], lo[1]),
                            egui::pos2(hi[0], hi[1]),
                        ),
                        egui::Button::new(egui::RichText::new("Views").small())
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                })
                .inner
                .on_hover_text("Projection, isometric, zoom to fit and the named views");
            egui::Popup::menu(&button).show(|ui| self.views_menu(ui, ws));
        }
        if self.triad {
            crate::ui::cube::triad(
                &painter,
                egui::pos2(rect.min.x + 40.0, rect.max.y - 40.0),
                &self.nav.camera,
                dark,
            );
        }
        self.selector_ui(ui.ctx(), ws);
        if ws.lost {
            painter.rect_filled(rect, 0.0, egui::Color32::from_white_alpha(140));
        }
        // The registry's commands for what was right-clicked.
        let menu = self.menu.clone();
        let mut ran = None;
        response.context_menu(|ui| {
            use crate::core::command::Context;
            ran = match &menu {
                Some(h) => {
                    ui.label(describe(ws, h));
                    use crate::core::command::Pick;
                    use ryucad::entity::{EntityKind, Target};
                    let what = match (&h.rev, h.kind) {
                        (Some(_), _) => Context::Ghost,
                        (None, Target::Body(EntityKind::Face)) => Context::Entity(Pick::Face),
                        (None, Target::Body(EntityKind::Edge)) => Context::Entity(Pick::Edge),
                        (None, Target::Body(EntityKind::Vertex)) => Context::Entity(Pick::Vertex),
                        (None, Target::Datum(_)) => Context::Entity(Pick::Datum),
                        (None, _) => Context::Entity(Pick::Sketch),
                    };
                    let hole = crate::core::threads::hole(&ws.model, &h.entity).is_some();
                    let key = (h.part.clone(), h.feature.clone());
                    let opens = ws.model.opens(&key);
                    let part = ws.model.leaf(&key);
                    let through = ws.model.all_see_through(&part);
                    crate::ui::commands::context_menu_where(
                        ui,
                        &self.commands,
                        what,
                        Some(&h.entity),
                        None,
                        |id| {
                            use crate::core::command::{offered_through, on_hole};
                            on_hole(id, hole)
                                && offered_through(id, through)
                                && (id != "view.show_row" || opens.is_some())
                        },
                    )
                    // What acts on the whole body takes its part, or what
                    // Tab over it hides, not the entity.
                    .map(|(id, entity)| match id {
                        "view.show_row" => {
                            self.way = ws.way_to(&key);
                            (id, opens)
                        }
                        "view.hide_picked" | "view.isolate" | "view.see_through"
                        | "view.make_solid" => (id, Some(part)),
                        _ => (id, entity),
                    })
                }
                None => crate::ui::commands::context_menu(
                    ui,
                    &self.commands,
                    Context::Viewport,
                    None,
                    None,
                ),
            };
        });
        if ran.is_some() {
            self.ran = ran;
        }
        // The entity under a still pointer: what it is, and its
        // reference.
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let resting = match (&self.hover, &self.hover_since) {
            (Some(h), Some((e, since))) if *e == h.entity && !moved => self.now - since,
            (Some(h), _) => {
                self.hover_since = Some((h.entity.clone(), self.now));
                0.0
            }
            (None, _) => {
                self.hover_since = None;
                0.0
            }
        };
        // The tip gives way to the view selector's popup (#448).
        if let Some(h) = &self.hover
            && self.others.is_none()
            && self.selector.is_none()
        {
            if resting >= HOVER_TIP {
                let text = describe(ws, h);
                let reference = h.entity.clone();
                response.on_hover_ui_at_pointer(|ui| {
                    ui.label(text);
                    ui.label(egui::RichText::new(reference).monospace().small());
                });
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(HOVER_TIP - resting));
            }
        }
        self.others_ui(ui.ctx(), ws);
    }

    /// View marks on the glass (design 423, Drawing): the Markup bar's,
    /// with the mark under way and the text being typed, in this
    /// window's colour; else the chosen annotation's, in its author's, at
    /// [`ryucad::redline::CLOSED_ALPHA`] once it is closed. Drawn over
    /// everything, [`ryucad::render::MARK_WIDTH`] points wide.
    fn redline_marks(
        &mut self,
        ui: &mut egui::Ui,
        ws: &mut Workspace,
        rect: egui::Rect,
        pr: &Projector,
    ) {
        use ryucad::redline::{Anchor, Kind, outline};
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let Some(crate::core::markup::ViewMarks {
            plane,
            marks,
            colour,
            alpha,
        }) = ws.view_marks()
        else {
            return;
        };
        let ink = style::color32(colour).gamma_multiply(alpha);
        let width = ryucad::render::MARK_WIDTH;
        let painter = ui.painter_at(rect);
        let at = |xy: [f64; 2]| {
            crate::core::markup::pixel_of(pr, size, &plane, xy)
                .map(|p| egui::pos2(rect.min.x + p[0] as f32, rect.min.y + p[1] as f32))
        };
        for m in &marks {
            let Anchor::View(xy) = &m.anchor else {
                continue;
            };
            if m.kind == Kind::Text {
                if let (Some(p), Some(t)) = (xy.first().and_then(|p| at(*p)), &m.text) {
                    let back = style::color32(
                        self.look
                            .viewport_background(ui.visuals().dark_mode, self.contrast),
                    )
                    .gamma_multiply(ryucad::render::NOTE_BOX * alpha);
                    note(&painter, p, t, ink, back);
                }
                continue;
            }
            let pts: Vec<egui::Pos2> = outline(m).into_iter().filter_map(at).collect();
            painter.add(egui::Shape::line(
                pts.clone(),
                egui::Stroke::new(width, ink),
            ));
            if m.kind == Kind::Arrow
                && let [a, b] = pts.as_slice()
            {
                head(&painter, *a, *b, ink);
            }
        }
        // The text being typed, in place: Enter makes it a mark.
        let typing = ws
            .annotations
            .markup
            .as_ref()
            .and_then(|m| m.typing.clone());
        if let Some((xy, mut text)) = typing
            && let Some(p) = at(xy)
        {
            let focus = std::mem::take(&mut self.markup_text_focus);
            let mut done = false;
            egui::Area::new(ui.scope_id().with("markup-text"))
                .fixed_pos(p)
                .pivot(egui::Align2::LEFT_BOTTOM)
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .hint_text("Text")
                            .desired_width(160.0),
                    );
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Mark text")
                    });
                    if focus {
                        r.request_focus();
                    }
                    done = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
            if let Some(m) = ws.annotations.markup.as_mut() {
                if let Some(t) = m.typing.as_mut() {
                    t.1 = text;
                }
                if done {
                    m.commit_text();
                }
            }
        }
    }

    /// The Markup tool's presses, drags and releases (design 423): a
    /// view mark's points on its view's plane, the pen on faces' on the
    /// solid under the press in its part's frame, Text's anchor at a click.
    fn markup_input(
        &mut self,
        ui: &egui::Ui,
        ws: &mut Workspace,
        response: &egui::Response,
        pr: &Projector,
        rect: egui::Rect,
        shift: bool,
    ) {
        use crate::core::markup::{Tool, plane_at};
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let local = |p: egui::Pos2| [f64::from(p.x - rect.min.x), f64::from(p.y - rect.min.y)];
        let primary = ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released());
        let Some(tool) = ws.annotations.markup.as_ref().map(|m| m.tool) else {
            return;
        };
        // The solid under a pixel and the point there in its part's frame.
        let on_solid = |view: &mut View, ws: &Workspace, at: [f64; 2]| {
            let hit =
                view.picker(ws)
                    .pick_with(pr, size, at, crate::core::pick::Filter::faces())?;
            let key = (hit.part.clone(), hit.feature.clone());
            (hit.rev.is_none()).then(|| {
                let p = ws.model.pose(&key).unapply(hit.point);
                (key, p)
            })
        };
        if response.drag_started()
            && primary
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let at = local(p);
            if tool == Tool::PenFaces {
                match on_solid(self, ws, at) {
                    Some((key, point)) => {
                        let on = ws.model.on_of(&key);
                        if let Some(m) = ws.annotations.markup.as_mut() {
                            m.press_face(key, on, point);
                        }
                    }
                    None => {
                        if let Some(m) = ws.annotations.markup.as_mut() {
                            m.note = Some("Press on a face of the model to draw on it.".into());
                        }
                    }
                }
            } else if let Some(m) = ws.annotations.markup.as_mut() {
                m.press(plane_at(pr, size, at));
            }
        }
        if response.dragged()
            && primary
            && let Some(p) = response.interact_pointer_pos()
        {
            let at = local(p);
            if tool == Tool::PenFaces {
                let under = on_solid(self, ws, at);
                if let Some(m) = ws.annotations.markup.as_mut() {
                    m.drag_face(under);
                }
            } else if let Some(m) = ws.annotations.markup.as_mut() {
                m.drag(plane_at(pr, size, at), shift);
            }
            ui.ctx().request_repaint();
        }
        if response.drag_stopped() {
            let pixel = pr.pixel(pr.camera.target, size[1]);
            if let Some(m) = ws.annotations.markup.as_mut() {
                m.release(pixel);
            }
        }
        // Text takes a click.
        if response.clicked()
            && tool == Tool::Text
            && let Some(p) = response.interact_pointer_pos()
            && let Some(m) = ws.annotations.markup.as_mut()
        {
            m.press(plane_at(pr, size, local(p)));
            self.markup_text_focus = true;
        }
    }

    /// Opens the comment box for `annotation.add` on `target` (an entity
    /// right-clicked, pinned with the point clicked; or a tree row,
    /// pinned without one) or `annotation.here` (a bare point where the
    /// menu opened, on the plane through the camera's target square to
    /// the line of sight, on the shown part when there is one).
    pub fn compose(&mut self, ws: &mut Workspace, id: &str, target: Option<&str>) {
        use crate::core::annotations::{Compose, point_arg};
        use ryucad::proto::PinArg;
        let pin = match (id, &self.menu, target) {
            ("annotation.add", Some(h), Some(t)) if h.entity == t && h.rev.is_none() => PinArg {
                reference: Some(t.to_owned()),
                part: None,
                point: Some(point_arg(ws.model.pin_point(t, h.point))),
                ..PinArg::default()
            },
            ("annotation.add", _, Some(t)) => PinArg {
                reference: Some(t.to_owned()),
                ..PinArg::default()
            },
            ("annotation.here", _, _) => {
                let shown = ws.model.shown();
                let (Some(at), [one]) = (self.on_target_plane(ws), shown.as_slice()) else {
                    return;
                };
                PinArg {
                    reference: None,
                    part: Some(one.to_string()),
                    point: Some(point_arg(at)),
                    ..PinArg::default()
                }
            }
            _ => return,
        };
        // With the Markup bar open, the pin goes with its marks (design
        // 423, Posting).
        if let Some(m) = ws.annotations.markup.as_mut() {
            m.pins.push(pin);
            return;
        }
        // The pin is where the person pointed; the view kept is whole.
        self.settle(ws);
        self.composing = Some(Compose {
            pins: vec![pin],
            text: String::new(),
            camera: Some(self.nav.camera.clone()),
        });
    }

    /// The point where the context menu was opened on the plane through
    /// the camera's target square to its line of sight.
    fn on_target_plane(&mut self, ws: &Workspace) -> Option<[f64; 3]> {
        let at = self.menu_at?;
        let rect = self.rect;
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let aspect = f64::from(rect.width().max(1.0) / rect.height().max(1.0));
        let pr = self.projector(ws, aspect);
        let (o, d) = pr.ray([at[0] / w * 2.0 - 1.0, 1.0 - at[1] / h * 2.0]);
        let c = &self.nav.camera;
        let f = [0, 1, 2].map(|k| c.target[k] - c.eye[k]);
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let along = dot(d, f);
        if along.abs() < 1e-300 {
            return None;
        }
        let t = dot([0, 1, 2].map(|k| c.target[k] - o[k]), f) / along;
        Some([0, 1, 2].map(|k| o[k] + t * d[k]))
    }

    /// Opens Select other…'s list where the context menu was opened:
    /// everything the ray there meets, among the kinds the filter allows.
    pub fn select_other(&mut self, ws: &Workspace) {
        let Some(at) = self.menu_at else {
            return;
        };
        let rect = self.rect;
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let aspect = f64::from(rect.width().max(1.0) / rect.height().max(1.0));
        let pr = self.projector(ws, aspect);
        let filter = self.filter;
        let hits = self.picker(ws).pick_all(&pr, size, at, filter);
        let pos = egui::pos2(rect.min.x + at[0] as f32, rect.min.y + at[1] as f32);
        self.others = Some(Others {
            at: pos,
            hits,
            hovered: None,
        });
    }

    /// Select other…'s list: each entity described, nearest first;
    /// hovering one pre-highlights it, choosing one selects it. Esc or a
    /// click elsewhere closes it.
    fn others_ui(&mut self, ctx: &egui::Context, ws: &mut Workspace) {
        let Some(o) = &mut self.others else {
            return;
        };
        let mut chosen = None;
        let mut hovered = None;
        let area = egui::Area::new(egui::Id::unique("select other"))
            .fixed_pos(o.at)
            .order(egui::Order::Foreground)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(egui::RichText::new("Select other").strong());
                    if o.hits.is_empty() {
                        ui.weak("Nothing here");
                    }
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for (i, h) in o.hits.iter().enumerate() {
                                let r = ui.button(describe(ws, h)).on_hover_ui(|ui| {
                                    ui.label(egui::RichText::new(&h.entity).monospace().small());
                                });
                                if r.hovered() {
                                    hovered = Some(i);
                                }
                                if r.clicked() {
                                    chosen = Some(i);
                                }
                            }
                        });
                });
            });
        o.hovered = hovered;
        let gone =
            ctx.input(|i| i.key_pressed(egui::Key::Escape)) || area.response.clicked_elsewhere();
        if let Some(i) = chosen {
            let entity = o.hits[i].entity.clone();
            ws.select(vec![entity], SelectMode::Replace);
            self.others = None;
        } else if gone {
            self.others = None;
        }
        if self.others.is_some() {
            ctx.request_repaint();
        }
    }
}

/// The tree row a body's click chooses with whole bodies picked: in an
/// assembly the instance (or pattern) placing its occurrence, in a part
/// the feature founding its solid.
fn body_row(ws: &Workspace, key: &BodyKey) -> Option<BodyKey> {
    let part = ws.model.parts.get(&key.0)?;
    if !part.assembly {
        return Some(key.clone());
    }
    let leaf = ws.model.leaf(key);
    let path = leaf.split_once('/')?.1;
    let top = path.split('/').next()?.split(':').next()?;
    Some((key.0.clone(), top.to_owned()))
}

impl View {
    /// The cube's menu: projection, isometric, zoom to fit, the named
    /// views.
    fn views_menu(&mut self, ui: &mut egui::Ui, ws: &mut Workspace) {
        let ortho = matches!(self.nav.camera.projection, Projection::Orthographic { .. });
        if ui.selectable_label(!ortho, "Perspective").clicked() {
            self.set_projection(ws, false);
            ui.close();
        }
        if ui.selectable_label(ortho, "Orthographic").clicked() {
            self.set_projection(ws, true);
            ui.close();
        }
        ui.separator();
        if ui.button("Isometric").clicked() {
            self.standard(ws, StandardView::Iso);
            ui.close();
        }
        if ui.button("Zoom to fit").clicked() {
            self.fit(ws, None);
            ui.close();
        }
        ui.separator();
        self.named_views(ui, ws);
    }

    /// A button per named view of the part shown; a view that doesn't
    /// read says why. Returns whether one was chosen.
    fn named_views(&mut self, ui: &mut egui::Ui, ws: &mut Workspace) -> bool {
        if ws.view.views.part.is_none() {
            ui.weak("Named views: show one part or assembly");
            return false;
        }
        if ws.view.views.views.is_empty() {
            ui.weak("No named views");
            return false;
        }
        let mut chosen = None;
        for v in &ws.view.views.views {
            match &v.camera {
                Ok(_) => {
                    if ui.button(&v.id).clicked() {
                        chosen = Some(v.id.clone());
                    }
                }
                Err(why) => {
                    ui.add_enabled(false, egui::Button::new(&v.id))
                        .on_disabled_hover_text(why);
                }
            }
        }
        if let Some(id) = &chosen {
            self.restore_view(ws, id);
            ui.close();
        }
        chosen.is_some()
    }

    /// The spacebar view selector, while open: a cube to click, the
    /// standard views, Normal to, the named views and Save view….
    fn selector_ui(&mut self, ctx: &egui::Context, ws: &mut Workspace) {
        let Some(sel) = self.selector.clone() else {
            return;
        };
        let mut close = false;
        let mut naming = sel.naming.clone();
        let area = egui::Area::new(egui::Id::unique("view selector"))
            .fixed_pos(egui::pos2(sel.at[0], sel.at[1]))
            .constrain_to(self.rect)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.strong("View selector");
                    let (r, painter) =
                        ui.allocate_painter(egui::vec2(150.0, 150.0), Sense::click());
                    let cube = Cube {
                        centre: [r.rect.center().x, r.rect.center().y],
                        half: 30.0,
                    };
                    let hover = r
                        .hover_pos()
                        .and_then(|p| cube.hit(&self.nav.camera, [p.x, p.y]));
                    crate::ui::cube::draw(
                        &painter,
                        &cube,
                        &self.nav.camera,
                        hover,
                        ui.visuals().dark_mode,
                    );
                    if r.clicked()
                        && let Some(h) = hover
                    {
                        self.cube_click(ws, h);
                        close = true;
                    }
                    ui.horizontal_wrapped(|ui| {
                        use StandardView as S;
                        for v in [
                            S::Front,
                            S::Back,
                            S::Left,
                            S::Right,
                            S::Top,
                            S::Bottom,
                            S::Iso,
                            S::Dimetric,
                            S::Trimetric,
                        ] {
                            // Isometric is the cube's front-top-right
                            // corner in the registry (#410).
                            let id = match v {
                                S::Iso => "view.front_top_right".to_owned(),
                                _ => format!("view.{}", v.name()),
                            };
                            let title = crate::core::command::get(&id).map_or("", |c| c.title);
                            if ui.button(title).clicked() {
                                self.standard(ws, v);
                                close = true;
                            }
                        }
                    });
                    let face = self.selected_face(ws);
                    if ui
                        .add_enabled(face.is_some(), egui::Button::new("Normal to"))
                        .on_disabled_hover_text("Select a planar face first")
                        .clicked()
                    {
                        self.normal_to(ws);
                        close = true;
                    }
                    ui.separator();
                    if self.named_views(ui, ws) {
                        close = true;
                    }
                    if ws.view.views.part.is_some() {
                        match &mut naming {
                            None => {
                                if crate::ui::modes::button(ui, ws, "view.save", "Save view…")
                                    .clicked()
                                {
                                    naming = Some(String::new());
                                }
                            }
                            Some(name) => {
                                ui.horizontal(|ui| {
                                    let field = ui.add(
                                        egui::TextEdit::singleline(name)
                                            .hint_text("view name")
                                            .desired_width(110.0),
                                    );
                                    field.request_focus();
                                    let ok = crate::core::views::valid_id(name);
                                    let save = ui.add_enabled(ok, egui::Button::new("Save"));
                                    // Enter in the field saves too (#426): the
                                    // field takes the keyboard back each frame,
                                    // so it may not report losing it.
                                    let entered = (field.lost_focus() || field.has_focus())
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if ok && (save.clicked() || entered) {
                                        self.settle(ws);
                                        ws.save_view(name, &self.nav.camera);
                                        close = true;
                                    }
                                });
                            }
                        }
                    }
                });
            });
        // A click elsewhere closes it, as a popup's does.
        if area.response.clicked_elsewhere() {
            close = true;
        }
        self.selector = if close {
            None
        } else {
            Some(crate::core::views::Selector { naming, ..sel })
        };
    }

    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        rs: &egui_wgpu::RenderState,
        rect: egui::Rect,
        pr: &Projector,
        (painted, drawn): (&Painted, &[crate::core::lod::Drawn]),
    ) {
        let ppp = ui.ctx().pixels_per_point();
        let px = [
            (rect.width() * ppp).round() as u32,
            (rect.height() * ppp).round() as u32,
        ];
        let reference = self.reference(ws);
        let bounds = self.bounds(ws);
        // Datums, paths and helices as the picker laid them out, a chosen
        // or selected one painted, a plane's square translucent.
        let (datum_lines, glass) = {
            let chosen = self.chosen.as_ref().map(|(p, f)| format!("{p}/{f}"));
            let selected: Vec<String> =
                ws.myself().map(|m| m.selection.clone()).unwrap_or_default();
            let marks = self.picker(ws).marks();
            let (lines, glass) = crate::core::datums::overlay(
                marks,
                |r| {
                    if chosen.as_deref() == Some(r) {
                        Some(style::CHOSEN)
                    } else if selected.iter().any(|e| e == r) {
                        Some(style::SELECTED)
                    } else {
                        None
                    }
                },
                pr,
                [f64::from(px[0]), f64::from(px[1])],
                f64::from(ppp),
            );
            (lines, glass)
        };
        let (body_lines, glass) = self.body_overlay(ws, pr, px, f64::from(ppp), bounds, glass);
        let scene = self
            .scene
            .get_or_insert_with(|| Scene::new(&rs.device, &rs.adapter));
        {
            let _p = crate::core::clock::enter("uploads");
            scene.set_looks(&ws.model.looks);
            scene.paint_bodies(&painted.bodies);
            scene.set_glass(&painted.glass);
            scene.sync_drawn(&rs.device, drawn, reference);
            scene.sync_ghosts(&rs.device, ws.painted(), &ws.model.shown());
            let chosen = self.chosen.clone();
            scene.sync_deleted(
                &rs.device,
                ws.model
                    .deleted
                    .as_ref()
                    .filter(|d| chosen.as_ref() == Some(&d.feature)),
            );
        }
        let _render = crate::core::clock::enter("render");
        let size = [f64::from(px[0]), f64::from(px[1])];
        let mut overlay = if self.sketches {
            crate::core::sketch::overlay(
                ws.model.drawn_sketches().map(|(_, d)| &**d),
                pr,
                size,
                f64::from(ppp),
            )
        } else {
            Vec::new()
        };
        overlay.extend(datum_lines);
        if self.threads {
            overlay.extend(crate::core::threads::overlay(
                &ws.model,
                pr,
                size,
                f64::from(ppp),
            ));
        }
        // Painted edges and vertices, depth-tested so they show only where
        // the entity does (#504); the pre-highlighted one stands out.
        overlay.extend(crate::core::sketch::painted(
            painted
                .lines
                .iter()
                .map(|(p, c)| (p, *c, painted_width(*c))),
            pr,
            size,
            f64::from(ppp),
        ));
        // A sweep or loft chosen in the tree: its profile and path, or
        // its sections with a square where each loop starts.
        if let Some(d) = ws
            .model
            .swept
            .as_ref()
            .filter(|d| self.chosen.as_ref() == Some(&d.feature))
        {
            overlay.extend(crate::core::sweeps::overlay(
                d,
                style::CHOSEN,
                pr,
                size,
                f64::from(ppp),
            ));
        }
        overlay.extend(body_lines);
        // Redline face strokes (design 423): open annotations' whenever
        // their pins are drawn, and the Markup bar's, depth-tested as
        // sketch curves are, in their authors' colours.
        {
            let strokes = ws.face_strokes(self.annotations);
            crate::core::sketch::bands(
                strokes.iter().map(|s| {
                    (
                        s.points.as_slice(),
                        ryucad::render::participant(&s.by),
                        false,
                    )
                }),
                pr,
                size,
                f64::from(ppp),
                f64::from(ryucad::render::MARK_WIDTH),
                &mut overlay,
            );
        }
        // The flat view's bend lines, dashed in their direction's colour.
        if let Some(l) = ws
            .model
            .flat_view
            .as_ref()
            .and_then(|v| v.lines.as_ref())
            .filter(|_| ws.model.flat.is_some())
        {
            overlay.extend(crate::core::flat::overlay(l, pr, size, f64::from(ppp)));
        }
        // The origin's axes and planes, a tenth of the model's size.
        if self.origin {
            let length = match bounds {
                Some((lo, hi)) => ryucad::render::origin_size(&[lo, hi]),
                None => ryucad::render::origin_size(&[]),
            };
            overlay.extend(crate::core::sketch::origin(
                pr,
                size,
                f64::from(ppp),
                length,
            ));
        }
        let list = DrawList {
            reference,
            matrix: pr.matrix(reference),
            perspective: pr.line_pull(),
            light: scene::light(&pr.camera),
            edges: self.edges,
            faces: &painted.faces,
            background: self
                .look
                .viewport_background(ui.visuals().dark_mode, self.contrast),
            overlay: &overlay,
            glass: &glass,
        };
        scene.cut(scene::Cut::of(&ws.view.sections.planes, &pr.camera));
        let view = scene.render(&rs.device, &rs.queue, px, &list);
        let mut renderer = rs.renderer.write();
        let id = match self.texture {
            Some(id) => {
                renderer.update_egui_texture_from_wgpu_texture(
                    &rs.device,
                    view,
                    wgpu::FilterMode::Linear,
                    id,
                );
                id
            }
            None => *self.texture.insert(renderer.register_native_texture(
                &rs.device,
                view,
                wgpu::FilterMode::Linear,
            )),
        };
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(id, rect, uv, egui::Color32::WHITE);
    }
}

/// What is drawn see-through, and what it was worked out from.
struct GlassFor {
    generation: u64,
    see_through: std::collections::BTreeSet<String>,
    /// What is selected or highlighted, in X-ray.
    chosen: Vec<String>,
    /// The row chosen in the tree, in X-ray.
    row: Option<BodyKey>,
    glass: Arc<Glass>,
}

/// What was asked to be painted, reference by reference, and what that
/// is on the model.
struct Asked {
    refs: Vec<(String, Rgb)>,
    /// A tile's, after `refs`: counted on from them.
    lit: Arc<Vec<(String, Rgb)>>,
    generation: u64,
    picker: u64,
    /// Each face with its reference's index.
    faces: Vec<(PaintedFace, usize)>,
    lines: Vec<(Place, Rgb)>,
    /// Each body painted whole, with the index of the reference it is
    /// painted for: the last one covering it.
    last: std::collections::HashMap<BodyKey, usize>,
    bodies: Arc<PaintedBodies>,
}

impl Asked {
    /// Whether `model` still answers with these bodies, found again (the
    /// debug check of what [`View::ask`] keeps).
    fn same_bodies(&self, model: &crate::core::model::Model) -> bool {
        let refs: Vec<&str> = (self.refs.iter().chain(self.lit.iter()))
            .map(|(e, _)| e.as_str())
            .collect();
        let found = model.bodies_among(&refs);
        found.len() == self.last.len() && found.iter().all(|(k, i)| self.last.get(k) == Some(i))
    }
}

/// What [`View::painted`] paints this frame.
struct Painted {
    faces: Vec<PaintedFace>,
    /// Bodies painted whole, under `faces`.
    bodies: Arc<PaintedBodies>,
    /// Which bodies are see-through.
    glass: Arc<Glass>,
    /// Edges and vertices, drawn in the scene with depth.
    lines: Vec<(Place, Rgb)>,
    /// Lines drawn over the model, hidden or not: a mate's frames.
    over: Vec<(Place, Rgb)>,
}

/// How wide a painted edge is, in points: the pre-highlighted one stands
/// out from the rest.
fn painted_width(c: Rgb) -> f64 {
    if c == style::HOVER { 4.0 } else { 3.0 }
}

/// This frame's scrolling by fingers on a trackpad: scrolls in points that
/// the platform says (or, not saying, implies) come from fingers or their
/// momentum. Wheels scroll in lines.
#[derive(Debug, Default)]
struct Fingers {
    /// Any arrived (a frame of them never zooms, even with no movement).
    any: bool,
    delta: egui::Vec2,
    /// They went down, or lifted.
    start: bool,
    end: bool,
    /// Shift was held: they orbit.
    shift: bool,
}

impl Fingers {
    fn of(events: &[egui::Event]) -> Fingers {
        let mut f = Fingers::default();
        for e in events {
            if let egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase,
                source,
                modifiers,
            } = e
                && *source != egui::MouseWheelSource::Wheel
            {
                f.any = true;
                f.delta += *delta;
                f.shift |= modifiers.shift;
                f.start |= *phase == egui::TouchPhase::Start;
                f.end |= matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel);
            }
        }
        f
    }
}

/// A highlight as the viewport draws it: who made it and what it covers.
struct Mark {
    participant: String,
    name: String,
    agent: bool,
    label: Option<String>,
    lo: [f64; 3],
    hi: [f64; 3],
}

/// A dimension line to draw: its ends in metres, its label and colour.
type DimLine = ([f64; 3], [f64; 3], Option<String>, egui::Color32);

/// A text mark's size in points (design 423, Drawing).
const MARK_TEXT: f32 = 14.0;

/// A text mark: its text on a box of the view's background at
/// [`ryucad::render::NOTE_BOX`].
fn note(
    painter: &egui::Painter,
    at: egui::Pos2,
    text: &str,
    ink: egui::Color32,
    back: egui::Color32,
) {
    let font = egui::FontId::proportional(MARK_TEXT);
    let galley = painter.layout_no_wrap(text.to_owned(), font, ink);
    let rect = egui::Align2::LEFT_BOTTOM
        .anchor_size(at, galley.size())
        .expand(3.0);
    painter.rect_filled(rect, 2.0, back);
    painter.galley(rect.min + egui::vec2(3.0, 3.0), galley, ink);
}

/// An arrow's head at `tip`: a filled triangle
/// [`ryucad::render::HEAD_LENGTH`] points long and twice
/// [`ryucad::render::HEAD_HALF`] wide, along `from`→`tip`, as renders
/// draw it.
fn head(painter: &egui::Painter, from: egui::Pos2, tip: egui::Pos2, ink: egui::Color32) {
    let d = tip - from;
    let len = d.length();
    if len <= f32::EPSILON {
        return;
    }
    let along = d / len;
    let across = egui::vec2(-along.y, along.x);
    let (l, h) = (ryucad::render::HEAD_LENGTH, ryucad::render::HEAD_HALF);
    let base = tip - along * l;
    painter.add(egui::Shape::convex_polygon(
        vec![tip, base + across * h, base - across * h],
        ink,
        egui::Stroke::NONE,
    ));
}

/// The body a feature pin (`<part>/<feature>`) is drawn by: the first
/// solid the feature founds or acts on, else its own (a sketch's).
pub fn feature_body(ws: &Workspace, feature: &str) -> Option<BodyKey> {
    let (part, id) = feature.split_once('/')?;
    let p = ws.model.parts.get(part)?;
    Some(match p.solids_of(id).first() {
        Some(s) => (part.to_owned(), s.id.clone()),
        None => (part.to_owned(), id.to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::Pose;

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

    /// `n` bodies of 12 random meshes, a third turned off every axis, spread
    /// over a slab.
    fn landing_bodies(seed: u64, n: usize) -> Vec<(Arc<WireBody>, Pose)> {
        let mut r = seeded(seed);
        let meshes: Vec<Arc<WireBody>> = (0..12)
            .map(|_| {
                let size = [r() * 0.02, r() * 0.02, r() * 0.05];
                Arc::new(WireBody {
                    feature: "f".into(),
                    hash: "h".into(),
                    mesh: Ok(ryucad::mesh::WireMesh {
                        origin: [0.0; 3],
                        chord: 0.0,
                        angle: 0.0,
                        positions: (0..60)
                            .map(|_| [0, 1, 2].map(|k| (r() * size[k]) as f32))
                            .collect(),
                        corners: Vec::new(),
                        triangles: Vec::new(),
                        faces: Vec::new(),
                        edges: Vec::new(),
                        vertices: Vec::new(),
                        faults: Vec::new(),
                    }),
                })
            })
            .collect();
        let turns = [
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([1.0, 1.0, 0.2], [0.0, 0.0, 1.0]),
            ([0.31, -0.62, 0.72], [0.9, 0.4, 0.1]),
        ];
        (0..n)
            .map(|i| {
                let (z, x) = turns[i % 3];
                let at = [r() * 2.0, r() * 2.0, r() * 0.5];
                (Arc::clone(&meshes[i % 12]), Pose::of(at, z, x))
            })
            .collect()
    }

    fn landing_camera() -> Camera {
        let c = view::frame(
            [0.0; 3],
            [0.1; 3],
            StandardView::Iso,
            view::DEFAULT_PROJECTION,
        );
        view::orbit(&c, c.target, 0.4, 0.2)
    }

    /// Each body with its box, as the picker holds it.
    fn boxed(bodies: &[(Arc<WireBody>, Pose)]) -> Vec<Drawn<'_>> {
        bodies
            .iter()
            .map(|(mesh, pose)| {
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for p in crate::core::pick::mesh_points(mesh) {
                    let p = pose.apply(p);
                    lo = [0, 1, 2].map(|k| lo[k].min(p[k]));
                    hi = [0, 1, 2].map(|k| hi[k].max(p[k]));
                }
                let pose = *pose;
                Drawn { mesh, pose, lo, hi }
            })
            .collect()
    }

    #[test]
    fn a_landing_frames_as_every_point_does() {
        // However little a frame does, from every side, and whether the
        // bodies fill a slab, lie on one plane or stand in one line, where
        // all of them reach the edge of what is seen (#2465).
        let near = |x: [f64; 3], y: [f64; 3]| (0..3).all(|k| (x[k] - y[k]).abs() < 1e-9);
        let slab = landing_bodies(5, 3000);
        let mut plane = slab.clone();
        plane.iter_mut().for_each(|(mesh, pose)| {
            *mesh = Arc::clone(&slab[0].0);
            *pose = Pose::of(
                [pose.origin[0], pose.origin[1], 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            );
        });
        let mut line = plane.clone();
        line.iter_mut().for_each(|(_, pose)| pose.origin[1] = 0.0);
        for (name, all, most) in [
            ("slab", &slab, 600),
            ("plane", &plane, 600),
            // Each one's box may reach past the rest: none can be left out.
            ("line", &line, 3100),
            ("few", &slab[..5].to_vec(), 10),
            ("one", &slab[..1].to_vec(), 2),
        ] {
            let bodies = boxed(all);
            let every: Vec<[f64; 3]> = all
                .iter()
                .flat_map(|(m, pose)| {
                    let points = crate::core::pick::mesh_points(m);
                    points.into_iter().map(|p| pose.apply(p))
                })
                .collect();
            for (view, projection) in [
                (StandardView::Iso, view::DEFAULT_PROJECTION),
                (StandardView::Front, view::DEFAULT_PROJECTION),
                (StandardView::Top, Projection::Orthographic { height: 1.0 }),
            ] {
                let square = view::frame([0.0; 3], [0.1; 3], view, projection);
                for from in [
                    view::orbit(&square, square.target, 0.4, 0.2),
                    square.clone(),
                ] {
                    let want = view::refit_points(&from, &every, 1.6);
                    let mut first: Option<Camera> = None;
                    for work in [usize::MAX, 1, 700] {
                        let (mut round, mut framers) = (Round::new(&from), Framers::default());
                        let mut frames = 0;
                        while !round.work(&mut framers, bodies.len(), |i| bodies[i], work) {
                            frames += 1;
                            assert!(frames < 40_000, "{name}: it never ends");
                        }
                        assert!(work == usize::MAX || all.len() < 10 || frames > 5);
                        let got = view::refit_points(&from, &round.points, 1.6);
                        assert!(
                            near(got.eye, want.eye) && near(got.target, want.target),
                            "{name}, {view:?}: {got:?} {want:?}"
                        );
                        // The same bit for bit, however it was shared out.
                        assert_eq!(*first.get_or_insert_with(|| got.clone()), got);
                        // Most of a large model is never framed.
                        let framed = round.framed;
                        assert!(framed <= most, "{name}, {view:?}: {framed} framed");
                    }
                }
            }
        }
    }

    #[test]
    fn a_body_left_out_counts_once_the_outline_changes() {
        // Bodies left out because others reached further are framed after
        // all when those are gone, have moved in, or are seen from another
        // side: every round begins again (#2465).
        let from = landing_camera();
        let mut framers = Framers::default();
        let mut fit = |from: &Camera, all: &[(Arc<WireBody>, Pose)]| {
            let bodies = boxed(all);
            let mut round = Round::new(from);
            while !round.work(&mut framers, bodies.len(), |i| bodies[i], 500) {}
            let every: Vec<[f64; 3]> = all
                .iter()
                .flat_map(|(m, pose)| {
                    let points = crate::core::pick::mesh_points(m);
                    points.into_iter().map(|p| pose.apply(p))
                })
                .collect();
            let (got, want) = (
                view::refit_points(from, &round.points, 1.6),
                view::refit_points(from, &every, 1.6),
            );
            let near = |x: [f64; 3], y: [f64; 3]| (0..3).all(|k| (x[k] - y[k]).abs() < 1e-9);
            assert!(
                near(got.eye, want.eye) && near(got.target, want.target),
                "{got:?} {want:?}"
            );
            got.eye
        };
        // Everything lies between the first two bodies, far out.
        let mut all = landing_bodies(8, 2000);
        all[0].1.origin = [-50.0, -50.0, -5.0];
        all[1].1.origin = [50.0, 50.0, 5.0];
        let whole = fit(&from, &all);
        assert_ne!(fit(&from, &all[2..]), whole, "both gone");
        let mut moved = all.clone();
        moved[1].1.origin = [1.0, 1.0, 0.2];
        assert_ne!(fit(&from, &moved), whole, "one moved in");
        assert_ne!(fit(&view::orbit(&from, from.target, 1.5, 0.3), &all), whole);
        let flat = Camera {
            projection: Projection::Orthographic { height: 1.0 },
            ..from.clone()
        };
        assert_ne!(fit(&flat, &all), whole);
        assert_eq!(fit(&from, &all), whole, "and as it was");
    }

    #[test]
    fn a_landing_over_nothing_ends() {
        let from = landing_camera();
        let (mut round, mut framers) = (Round::new(&from), Framers::default());
        let none = |_: usize| -> Drawn<'static> { unreachable!() };
        assert!(round.work(&mut framers, 0, none, 100));
        assert!(round.points.is_empty());
    }

    #[test]
    fn bodies_that_draw_nothing_leave_no_other_out() {
        // The furthest 40 bodies, 5 m out, have no points, so they fill
        // nothing: the 20 within 1 m are still framed (#2465).
        let mut all = landing_bodies(3, 60);
        for (_, pose) in &mut all[..20] {
            pose.origin = pose.origin.map(|x| x / 2.0);
        }
        let mut empty = (*all[0].0).clone();
        empty.mesh.as_mut().expect("a mesh").positions.clear();
        let empty = Arc::new(empty);
        for (i, (mesh, pose)) in all.iter_mut().enumerate().skip(20) {
            *mesh = Arc::clone(&empty);
            pose.origin = [1, 2, 4].map(|bit| if i & bit == 0 { -5.0 } else { 5.0 });
        }
        // As the picker boxes them: at a point.
        let mut bodies = boxed(&all);
        for b in &mut bodies[20..] {
            (b.lo, b.hi) = (b.pose.origin, b.pose.origin);
        }
        let from = landing_camera();
        let want: Vec<[f64; 3]> = all[..20]
            .iter()
            .flat_map(|(m, pose)| {
                let points = crate::core::pick::mesh_points(m);
                points.into_iter().map(|p| pose.apply(p))
            })
            .collect();
        for work in [1, usize::MAX] {
            let (mut round, mut framers) = (Round::new(&from), Framers::default());
            while !round.work(&mut framers, 60, |i| bodies[i], work) {}
            let (got, want) = (
                view::refit_points(&from, &round.points, 1.6),
                view::refit_points(&from, &want, 1.6),
            );
            let near = |x: [f64; 3], y: [f64; 3]| (0..3).all(|k| (x[k] - y[k]).abs() < 1e-9);
            assert!(near(got.eye, want.eye), "{got:?} {want:?}");
            // And none that draws at all.
            let mut round = Round::new(&from);
            while !round.work(&mut framers, 40, |i| bodies[i + 20], work) {}
            assert!(round.points.is_empty());
        }
    }

    #[test]
    fn framing_meshes_once_frames_as_every_point_does() {
        // 40 meshes of 300 points, each placed 500 times (20,000 bodies),
        // turned one of five ways: each mesh and turn framed once in its
        // own frame, placed, and framed again in chunks, against every
        // point placed and fitted as before (#1505). The last turn keeps
        // no world axis, so a mesh's extremes along the world's axes are
        // none of its own frame's: the box, and the target, need them.
        let mut r = seeded(11);
        let meshes: Vec<Vec<[f64; 3]>> = (0..40)
            .map(|_| {
                let size = [r() * 0.02, r() * 0.02, r() * 0.05];
                (0..300)
                    .map(|_| [r() * size[0], r() * size[1], r() * size[2]])
                    .collect()
            })
            .collect();
        let turns = [
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 1.0, 1.0], [1.0, 0.0, 0.0]),
            ([1.0, 1.0, 0.2], [0.0, 0.0, 1.0]),
            ([0.31, -0.62, 0.72], [0.9, 0.4, 0.1]),
        ];
        let poses: Vec<(usize, Pose)> = (0..20_000)
            .map(|i| {
                let (z, x) = turns[i % turns.len()];
                let at = [r() * 2.0, r() * 2.0, r() * 0.5];
                (i % 40, Pose::of(at, z, x))
            })
            .collect();
        for (yaw, projection) in [
            (0.3, view::DEFAULT_PROJECTION),
            (1.9, view::DEFAULT_PROJECTION),
            (4.0, Projection::Orthographic { height: 1.0 }),
        ] {
            let start = view::frame([0.0; 3], [2.0, 2.0, 0.5], StandardView::Iso, projection);
            let camera = view::orbit(&start, start.target, yaw, 0.2);
            let (back, up) = (unit(sub(camera.eye, camera.target)), unit(camera.up));
            let mut framed: std::collections::HashMap<(usize, usize), Vec<[f64; 3]>> =
                Default::default();
            for (i, (m, pose)) in poses.iter().enumerate() {
                framed
                    .entry((*m, i % turns.len()))
                    .or_insert_with(|| frame_mesh(&meshes[*m], pose, back, up));
            }
            let placed: Vec<(&[[f64; 3]], Pose)> = poses
                .iter()
                .enumerate()
                .map(|(i, (m, pose))| (framed[&(*m, i % turns.len())].as_slice(), *pose))
                .collect();
            let few = frame_placed(&placed, back, up);
            let every: Vec<[f64; 3]> = poses
                .iter()
                .flat_map(|(m, pose)| meshes[*m].iter().map(|p| pose.apply(*p)))
                .collect();
            assert!(
                few.len() * 20 < every.len(),
                "{} of {}",
                few.len(),
                every.len()
            );
            let near = |x: [f64; 3], y: [f64; 3]| (0..3).all(|k| (x[k] - y[k]).abs() < 1e-9);
            let (a, b) = (
                view::refit_points(&camera, &few, 1.6),
                view::refit_points(&camera, &every, 1.6),
            );
            assert!(
                near(a.eye, b.eye) && near(a.target, b.target),
                "{a:?} {b:?}"
            );
            assert_eq!(a.projection, b.projection);
            // Each body alone: its own box is its extremes along the
            // world's axes, wherever its mesh's hulls are.
            for (i, (m, pose)) in poses.iter().enumerate().take(200) {
                let placed = [(framed[&(*m, i % turns.len())].as_slice(), *pose)];
                let few = frame_placed(&placed, back, up);
                let every: Vec<[f64; 3]> = meshes[*m].iter().map(|p| pose.apply(*p)).collect();
                let (a, b) = (
                    view::refit_points(&camera, &few, 1.6),
                    view::refit_points(&camera, &every, 1.6),
                );
                assert!(
                    near(a.eye, b.eye) && near(a.target, b.target),
                    "body {i}: {a:?} {b:?}"
                );
            }
        }
    }
}
