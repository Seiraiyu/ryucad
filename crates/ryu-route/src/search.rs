//! The guide (ryueda 17.B, design 1358): where the direct route is
//! refused, an A* search over a lane grid finds the route's topology,
//! meaning which side of each obstacle it passes, which layers it uses and
//! where it changes layer. It answers as the waypoints and via steps that
//! `route::route` already takes, so the walk, shove, smoothing, corners
//! and the caller's DRC certificate stay what they are: the guide can only
//! make a route succeed more often, never make one legal that DRC refuses.
//!
//! It routes the one connection the caller asked for, between its ends,
//! and nothing else: no net is routed on the agent's behalf.
//!
//! Integers throughout: costs are whole numbers, ties break by fixed keys,
//! so the same world gives the same guides on any machine or thread count.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap};

use ryu_board::geom::{Nm, Point, Rect, orient};
use ryu_copper::measure::{self, Body, Verdict};

use crate::leg::{Corners, Posture, leg};
use crate::route::Step;
use crate::world::{Clearances, Item, Obstacles, Placing};

/// An axis step's cost, per pitch.
pub const AXIS: i64 = 1_000;
/// A diagonal step's cost, per pitch: √2 × 1000, rounded.
pub const DIAG: i64 = 1_414;
/// A via costs as much as this much track.
pub const VIA_COST_NM: Nm = 1_000_000;
/// A step over movable copper (shove mode) costs this many times more.
pub const SHOVE_FACTOR: i64 = 4;
/// What each cell of an earlier guide adds, so the next one differs.
pub const DIVERSITY_COST: i64 = 3 * AXIS;
/// The most cells one request may expand, over every window and guide.
pub const SEARCH_EXPANSIONS: usize = 2_000_000;
/// The first window: the ends' box grown by this much.
pub const WINDOW_MARGIN_NM: Nm = 2_000_000;
/// The most guides one request asks for.
pub const MAX_CANDIDATES: usize = 8;
/// A pitch at most this fine is searched first along a corridor (ryueda
/// 24.A): the path of a search this many times coarser, judged
/// optimistically.
pub const CORRIDOR_BELOW: Nm = 100_000;
/// How many times coarser the corridor's searches are, tried in turn.
/// One: on round 3's board a 2× corridor that a 4× one missed held no
/// fine path, and cost more than it saved.
pub const CORRIDOR_SCALES: [i64; 1] = [4];
/// The corridor's half-width, in the coarse search's cells.
pub const CORRIDOR_CELLS: i64 = 8;

/// What to search for.
#[derive(Clone, Debug)]
pub struct Search {
    pub net: u32,
    pub from: Point,
    pub to: Point,
    /// The layer the route starts on.
    pub layer: usize,
    /// The layers its end may be on.
    pub ends: Vec<usize>,
    /// Copper layers the route may use, by index (all, until stage 16's
    /// routing-layers rule).
    pub allowed: Vec<bool>,
    /// The track's width on each layer.
    pub width: Vec<Nm>,
    pub via_diameter: Nm,
    /// Every via's span, when the fabricator drills only through vias;
    /// `None`, from the layer left to the layer reached.
    pub via_span: Option<(usize, usize)>,
    /// The lane grid's pitch.
    pub pitch: Nm,
    /// Movable copper is passable at a cost (shove mode).
    pub shove: bool,
    /// The board's box: no window grows past it.
    pub bounds: Rect,
    /// How many distinct guides to find.
    pub candidates: usize,
    /// How the router lays each leg between two waypoints (ryueda 24.A):
    /// a guide's legs are judged as laid, so the walk never meets them.
    pub corners: Corners,
    pub posture: Posture,
}

/// One guide: the steps that make the route, and what it costs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guide {
    pub steps: Vec<Step>,
    /// The layers it runs on, in order.
    pub layers: Vec<usize>,
    pub vias: usize,
    /// Its A* cost without the diversity penalties.
    pub cost: i64,
}

/// What the search did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Searched {
    pub expanded: usize,
    pub windows: usize,
    pub pitch: Nm,
    /// Where a search that found no way got nearest its end (ryueda 24.A).
    pub enclosed: Option<Enclosed>,
}

/// The cell a search that found no way reached nearest its end, by
/// octile distance (ties to the first reached): where whatever shuts it
/// in lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Enclosed {
    pub at: Point,
    pub layer: usize,
    /// Its octile distance from the end's cell.
    pub distance_nm: Nm,
}

type Cell = (i64, i64, usize);

/// What a shove-mode search learnt that its walkaround repair (the same
/// ask at the same pitch, every movable item fixed) reuses (ryueda 24.A).
/// A cell free in one is free in the other (freedom doesn't depend on
/// what moves), and a blocked one stays blocked once everything is
/// fixed; so are its vias, which stand only on free cells. Only a cell
/// over movable copper is judged again. Its first path is the repair's
/// corridor.
#[derive(Clone, Debug, Default)]
pub struct Prior {
    pitch: Nm,
    /// Each judged cell's state; movable ones left out.
    cells: HashMap<Cell, State>,
    vias: HashMap<(i64, i64, usize, usize), bool>,
    path: Option<Vec<Point>>,
}

/// A cell's state on its layer: free, over movable copper, blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Free,
    Movable,
    /// Free for the track's own width at its point, but not for the
    /// width grown by the pitch that keeps a step between free cells
    /// clear unjudged: every step into or out of it is judged as the
    /// router lays it (#2099: a pad's escape off the grid's rows).
    Tight,
    Blocked,
}

/// The side of a tile of cells whose nearby items one query fetches.
const TILE: i64 = 16;

/// How much larger than its discs a tile's query body is: far above any
/// rounding in [`measure::within`], so the tile's items are a superset
/// of each disc's however its verdicts round.
const TILE_SLACK: Nm = 1_000;

struct Grid<'a, K, O, C> {
    s: &'a Search,
    obstacles: &'a O,
    clearances: &'a C,
    cells: HashMap<Cell, State>,
    vias: HashMap<(i64, i64, usize, usize), bool>,
    /// Each tile's items within the clearance reach of any disc a judge
    /// there may ask about (ryueda 24.A): one query a tile, not a cell.
    tiles: HashMap<Cell, Vec<Item<K>>>,
    /// The widest disc a judge asks about.
    widest: Nm,
    /// [`Clearances::reach`], asked once.
    reach: Nm,
    /// A corridor's search (ryueda 24.A): a cell judged at its point with
    /// the track's own width, and the ends' legs not judged. It only
    /// finds the way for a finer search, which is judged in full.
    optimistic: bool,
    /// The corridor a search keeps to, when it has one.
    band: Option<Band>,
    /// A shove search's verdicts, for its walkaround repair.
    prior: Option<&'a Prior>,
}

/// The cells within `r` of a polyline: a corridor.
struct Band {
    pts: Vec<Point>,
    r: Nm,
    memo: HashMap<(i64, i64), bool>,
}

impl Band {
    fn holds(&mut self, p: Point, at: (i64, i64)) -> bool {
        let (pts, r) = (&self.pts, i128::from(self.r));
        *self.memo.entry(at).or_insert_with(|| {
            let near = |a: Point, b: Point| {
                let (abx, aby) = (i128::from(b.x - a.x), i128::from(b.y - a.y));
                let (apx, apy) = (i128::from(p.x - a.x), i128::from(p.y - a.y));
                let len2 = abx * abx + aby * aby;
                let dot = apx * abx + apy * aby;
                if len2 == 0 || dot <= 0 {
                    apx * apx + apy * apy <= r * r
                } else if dot >= len2 {
                    let (bpx, bpy) = (i128::from(p.x - b.x), i128::from(p.y - b.y));
                    bpx * bpx + bpy * bpy <= r * r
                } else {
                    // |cross| / |ab| <= r, squared, exact; held when it
                    // overflows (a board a metre across doesn't).
                    let cross = (apx * aby - apy * abx).unsigned_abs();
                    let rr = (r * r).unsigned_abs();
                    cross
                        .checked_mul(cross)
                        .zip(rr.checked_mul(len2.unsigned_abs()))
                        .is_none_or(|(c, l)| c <= l)
                }
            };
            match pts.as_slice() {
                [one] => near(*one, *one),
                many => many.windows(2).any(|w| near(w[0], w[1])),
            }
        })
    }
}

impl<K: Clone, O: Obstacles<K>, C: Clearances<K>> Grid<'_, K, O, C> {
    fn at(&self, x: i64, y: i64) -> Point {
        Point::new(x * self.s.pitch, y * self.s.pitch)
    }

    /// The items of the tile holding cell `(x, y)` on `layer`: every item
    /// `near` gives for a body covering each disc of up to `widest` at the
    /// tile's cells. A disc's own items are those of its tile with
    /// `within(disc, item, reach)` not `No`, `near`'s own test, in the
    /// same order, so judging from the tile is judging from `near`.
    fn tile(&mut self, x: i64, y: i64, layer: usize) -> &[Item<K>] {
        let key = (x.div_euclid(TILE), y.div_euclid(TILE), layer);
        let (pitch, widest) = (self.s.pitch, self.widest);
        let obstacles = self.obstacles;
        let reach = self.reach;
        self.tiles.entry(key).or_insert_with(|| {
            let (x0, y0) = (key.0 * TILE * pitch, key.1 * TILE * pitch);
            let span = (TILE - 1) * pitch;
            let mid = y0 + span / 2;
            let body = Body::stroke(
                Point::new(x0 - TILE_SLACK, mid),
                Point::new(x0 + span + TILE_SLACK, mid),
                span + 2 + widest + 2 * TILE_SLACK,
            );
            obstacles.near(layer, &body, reach)
        })
    }

    /// A disc of `d` at `p` on `layer` against the copper that stops
    /// `what`: blocked by fixed copper, or only movable copper. A via
    /// keeps its floors as the legaliser does ([`crate::via::via_blocker`]):
    /// from its own net's copper only by one (#1475; ryueda 16.A's
    /// same-net spacing), and never nearer another net's than one.
    fn judge(&mut self, (x, y): (i64, i64), d: Nm, layer: usize, what: Placing) -> State {
        debug_assert!(d <= self.widest);
        let p = self.at(x, y);
        let disc = Body::stroke(p, p, d);
        let (s, clearances) = (self.s, self.clearances);
        let reach = self.reach;
        let mut state = State::Free;
        let near = self
            .tile(x, y, layer)
            .iter()
            .filter(|i| measure::within(&disc, &i.body, reach) != Verdict::No);
        for i in near {
            if !i.blocks.stops(what) {
                continue;
            }
            let floor = match what {
                Placing::Via { .. } => clearances.via_floor(s.net, i, layer),
                Placing::Track => None,
            };
            let own = i.net == Some(s.net);
            let need = match (own, floor) {
                (true, None) => continue,
                (true, Some(f)) => f,
                (false, f) => clearances
                    .need_placing(s.net, what, i, layer)
                    .max(f.unwrap_or(0)),
            };
            // A track's waypoint must also lie outside the item's hull, as
            // the walk grows it (`walk::walk`): a leg ending inside one is
            // refused there, though its exact clearance holds.
            let in_hull = what == Placing::Track
                && (crate::walk::Turns::of(s.corners).round(&i.body, need + d / 2 + d % 2 + 1))
                    .is_some_and(|ring| {
                        (0..ring.len()).all(|k| orient(ring[k], ring[(k + 1) % ring.len()], p) >= 0)
                    });
            if !in_hull && measure::closer(&disc, &i.body, need) == Verdict::No {
                continue;
            }
            // What the router crosses on its second pass is a cost here.
            if clearances.soft(i) {
                state = State::Movable;
                continue;
            }
            if own || i.fixed || !s.shove {
                return State::Blocked;
            }
            // Movable copper is pushed aside, never crossed: a shove has
            // no side to push a track the route crosses (`route_crosses`,
            // ryueda 24.A). Only its clearance is passable, at a cost.
            if measure::closer(&disc, &i.body, 1) != Verdict::No {
                return State::Blocked;
            }
            state = State::Movable;
        }
        state
    }

    fn cell(&mut self, c: Cell) -> State {
        if let Some(s) = self.cells.get(&c) {
            return *s;
        }
        if let Some(&s) = self.prior.and_then(|p| p.cells.get(&c)) {
            self.cells.insert(c, s);
            return s;
        }
        let w = self.s.width.get(c.2).copied().unwrap_or(self.s.width[0]);
        let grow = if self.optimistic {
            0
        } else {
            2 * half_diagonal(self.s.pitch)
        };
        let mut s = self.judge((c.0, c.1), w + grow, c.2, Placing::Track);
        if s == State::Blocked
            && grow > 0
            && self.judge((c.0, c.1), w, c.2, Placing::Track) == State::Free
        {
            s = State::Tight;
        }
        self.cells.insert(c, s);
        s
    }

    /// Whether the router's leg from `a` to `b` on `layer` meets nothing
    /// the walk would go round: each of its segments, as `leg::leg` lays
    /// them with the ask's corners and posture.
    fn leg_clear(&self, a: Point, b: Point, layer: usize) -> bool {
        leg_clear(self.s, a, b, layer, self.obstacles, self.clearances)
    }

    /// Whether a via from `a` to `b` may stand at `(x, y)`.
    fn via(&mut self, x: i64, y: i64, a: usize, b: usize) -> bool {
        let (lo, hi) = self.s.via_span.unwrap_or((a.min(b), a.max(b)));
        if let Some(v) = self.vias.get(&(x, y, lo, hi)) {
            return *v;
        }
        if let Some(&v) = self.prior.and_then(|p| p.vias.get(&(x, y, lo, hi))) {
            self.vias.insert((x, y, lo, hi), v);
            return v;
        }
        let d = self.s.via_diameter;
        let ok = (lo..=hi).all(|l| self.judge((x, y), d, l, Placing::NEW_VIA) == State::Free);
        self.vias.insert((x, y, lo, hi), ok);
        ok
    }
}

/// Whether every segment of the leg the router lays from `a` to `b`
/// clears what stops it (movable copper passes in shove mode).
fn leg_clear<K: Clone, O: Obstacles<K>, C: Clearances<K>>(
    s: &Search,
    a: Point,
    b: Point,
    l: usize,
    obstacles: &O,
    clearances: &C,
) -> bool {
    let w = s.width.get(l).copied().unwrap_or(s.width[0]);
    leg(a, b, s.posture, s.corners).windows(2).all(|g| {
        let stroke = Body::stroke(g[0], g[1], w);
        crate::walk::collisions(g[0], g[1], l, s.net, w, obstacles, clearances)
            .iter()
            // Movable copper may be pushed aside, never crossed.
            .all(|(i, _)| {
                clearances.soft(i)
                    || (s.shove && !i.fixed && measure::closer(&stroke, &i.body, 1) == Verdict::No)
            })
    })
}

/// The farthest a step's stroke gets from its nearer cell, half a
/// diagonal, rounded up: a cell's disc is grown by it, so a step between
/// two free cells is clear and the walk never has to go round it (ryueda
/// 24.A).
fn half_diagonal(pitch: Nm) -> Nm {
    (pitch * 7_072 + 9_999) / 10_000
}

fn cell_of(p: Point, pitch: Nm) -> (i64, i64) {
    let r = |v: i64| (v + pitch / 2).div_euclid(pitch);
    (r(p.x), r(p.y))
}

/// The octile distance between two cells, in cost units.
fn octile(a: (i64, i64), b: (i64, i64)) -> i64 {
    let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
    let (lo, hi) = (dx.min(dy), dx.max(dy));
    hi * AXIS + lo * (DIAG - AXIS)
}

/// One A* run in `window` (cells): the path, its cost without penalties,
/// or `None`; `expanded` counts every cell taken off the queue.
#[allow(clippy::too_many_arguments)]
fn astar<K: Clone, O: Obstacles<K>, C: Clearances<K>>(
    g: &mut Grid<'_, K, O, C>,
    start: Cell,
    goal: (i64, i64),
    window: (i64, i64, i64, i64),
    penalty: &HashMap<Cell, i64>,
    via_cost: i64,
    expanded: &mut usize,
    nearest: &mut Option<(i64, Cell)>,
) -> Option<(Vec<Cell>, i64)> {
    let s = g.s;
    let n = s.allowed.len();
    let mut best: HashMap<Cell, (i64, i64)> = HashMap::new(); // g with penalty, g without
    let mut from: HashMap<Cell, Cell> = HashMap::new();
    let mut open = BinaryHeap::new();
    best.insert(start, (0, 0));
    // Ordered by f, then larger g first, then layer, y, x: all integers.
    open.push(Reverse((
        octile((start.0, start.1), goal),
        0i64,
        start.2,
        start.1,
        start.0,
    )));
    let mut closed: BTreeSet<Cell> = BTreeSet::new();
    while let Some(Reverse((_, neg_g, l, y, x))) = open.pop() {
        let c = (x, y, l);
        if !closed.insert(c) {
            continue;
        }
        *expanded += 1;
        if *expanded > SEARCH_EXPANSIONS {
            return None;
        }
        let (gc, raw) = best[&c];
        if -neg_g > gc {
            continue;
        }
        let h = octile((x, y), goal);
        if nearest.is_none_or(|(d, _)| h < d) {
            *nearest = Some((h, c));
        }
        // The end's own leg: judged as laid where no planar step onto the
        // end judged it, that is from the exact start (its cell is the
        // end's) or from a via onto the end's layer (fuzz route, #2099).
        let arrived = (x, y) == goal && s.ends.contains(&l) && {
            let a = if c == start {
                Some(s.from)
            } else if from.get(&c).is_some_and(|p| p.2 != l) {
                Some(g.at(x, y))
            } else {
                None
            };
            g.optimistic || a.is_none_or(|a| g.leg_clear(a, s.to, l))
        };
        if arrived {
            let mut path = vec![c];
            let mut at = c;
            while let Some(p) = from.get(&at) {
                path.push(*p);
                at = *p;
            }
            path.reverse();
            return Some((path, raw));
        }
        let mut next: Vec<(Cell, i64)> = Vec::new();
        let here_tight = g.cells.get(&c) == Some(&State::Tight);
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            if dx != 0 && dy != 0 && s.corners == Corners::Deg90 {
                continue;
            }
            let (nx, ny) = (x + dx, y + dy);
            if nx < window.0 || nx > window.2 || ny < window.1 || ny > window.3 {
                continue;
            }
            let here = g.at(nx, ny);
            if let Some(band) = &mut g.band
                && !band.holds(here, (nx, ny))
            {
                continue;
            }
            let nc = (nx, ny, l);
            let goal_cell = (nx, ny) == goal && s.ends.contains(&l);
            let st = if goal_cell { State::Free } else { g.cell(nc) };
            if st == State::Blocked {
                continue;
            }
            // A step from the exact start, or onto the exact end, is the
            // route's own leg there: judged as laid (ryueda 24.A); so is
            // a step into or out of a tight cell.
            let a = if c == start { s.from } else { g.at(x, y) };
            let b = if goal_cell { s.to } else { g.at(nx, ny) };
            let exact = c == start || goal_cell || st == State::Tight || here_tight;
            if exact && !g.optimistic && !g.leg_clear(a, b, l) {
                continue;
            }
            let step = if dx != 0 && dy != 0 { DIAG } else { AXIS };
            let step = if st == State::Movable {
                step * SHOVE_FACTOR
            } else {
                step
            };
            next.push((nc, step));
        }
        for m in 0..n {
            if m == l || !s.allowed[m] {
                continue;
            }
            let nc = (x, y, m);
            if g.cell(nc) == State::Blocked && !((x, y) == goal && s.ends.contains(&m)) {
                continue;
            }
            if !g.via(x, y, l, m) {
                continue;
            }
            // A via at the start's cell: the start's leg to it, as laid.
            if c == start && !g.optimistic && !g.leg_clear(s.from, g.at(x, y), l) {
                continue;
            }
            next.push((nc, via_cost));
        }
        for (nc, step) in next {
            let extra = penalty.get(&nc).copied().unwrap_or(0);
            let ng = gc + step + extra;
            let nraw = raw + step;
            if best.get(&nc).is_some_and(|(b, _)| *b <= ng) {
                continue;
            }
            best.insert(nc, (ng, nraw));
            from.insert(nc, c);
            let f = ng + octile((nc.0, nc.1), goal);
            open.push(Reverse((f, -ng, nc.2, nc.1, nc.0)));
        }
    }
    None
}

/// A path's steps: a via at each change of layer, and a waypoint at each
/// corner a straight run can't cut, judged by `clear`.
fn steps_of(
    path: &[Cell],
    s: &Search,
    pitch: Nm,
    clear: &mut dyn FnMut(Point, Point, usize) -> bool,
) -> (Vec<Step>, Vec<usize>, usize) {
    let at = |c: &Cell| Point::new(c.0 * pitch, c.1 * pitch);
    // Runs of one layer: their points, the route's own ends kept exact.
    let mut runs: Vec<(usize, Vec<Point>)> = Vec::new();
    for (i, c) in path.iter().enumerate() {
        let p = if i == 0 {
            s.from
        } else if i + 1 == path.len() {
            s.to
        } else {
            at(c)
        };
        match runs.last_mut() {
            Some((l, pts)) if *l == c.2 => pts.push(p),
            _ => {
                // A via cell starts the new run where the last one ended.
                let start = runs.last().and_then(|r| r.1.last().copied());
                let mut pts = Vec::new();
                if let Some(q) = start {
                    pts.push(q);
                }
                if pts.last() != Some(&p) {
                    pts.push(p);
                }
                runs.push((c.2, pts));
            }
        }
    }
    let mut steps = Vec::new();
    let mut layers = Vec::new();
    let mut vias = 0;
    for (k, (l, pts)) in runs.iter().enumerate() {
        layers.push(*l);
        if k > 0 {
            vias += 1;
            steps.push(Step::Via {
                at: pts[0],
                near: false,
                layer: *l,
                span: s.via_span,
            });
        }
        // String-pulling: from each kept point, as far as a straight run
        // stays clear; that point is the next waypoint.
        let mut i = 0;
        while i + 1 < pts.len() {
            let mut j = pts.len() - 1;
            while j > i + 1 && !clear(pts[i], pts[j], *l) {
                j -= 1;
            }
            let last = k + 1 == runs.len() && j == pts.len() - 1;
            let next_via = k + 1 < runs.len() && j == pts.len() - 1;
            if !last && !next_via {
                steps.push(Step::Through {
                    at: pts[j],
                    posture: None,
                });
            }
            i = j;
        }
    }
    (steps, layers, vias)
}

fn grid<'a, K: Clone, O: Obstacles<K>, C: Clearances<K>>(
    s: &'a Search,
    obstacles: &'a O,
    clearances: &'a C,
    optimistic: bool,
) -> Grid<'a, K, O, C> {
    let pitch = s.pitch.max(1);
    Grid {
        s,
        obstacles,
        clearances,
        cells: HashMap::new(),
        vias: HashMap::new(),
        tiles: HashMap::new(),
        widest: (s.width.iter().copied().max().unwrap_or(0) + 2 * half_diagonal(pitch))
            .max(s.via_diameter),
        reach: clearances.reach(),
        optimistic,
        band: None,
        prior: None,
    }
}

/// The board's box in cells of `pitch`.
fn bounds_of(s: &Search, pitch: Nm) -> (i64, i64, i64, i64) {
    (
        s.bounds.min.x.div_euclid(pitch),
        s.bounds.min.y.div_euclid(pitch),
        s.bounds.max.x.div_euclid(pitch) + 1,
        s.bounds.max.y.div_euclid(pitch) + 1,
    )
}

/// A corridor for a fine search (ryueda 24.A): the path of a search
/// `scale` times coarser over the whole board, judged
/// optimistically (a coarse grid judged in full is shut in by the pads
/// round a fine-pitch end), as a polyline from the start to the end; `None`
/// when even that finds no way.
fn corridor_of<K: Clone, O: Obstacles<K>, C: Clearances<K>>(
    s: &Search,
    scale: i64,
    obstacles: &O,
    clearances: &C,
    expanded: &mut usize,
) -> Option<Vec<Point>> {
    let coarse = Search {
        pitch: s.pitch.max(1) * scale,
        candidates: 1,
        ..s.clone()
    };
    let pitch = coarse.pitch;
    let mut g = grid(&coarse, obstacles, clearances, true);
    let (sx, sy) = cell_of(s.from, pitch);
    let goal = cell_of(s.to, pitch);
    let via_cost = (VIA_COST_NM / pitch).max(1) * AXIS;
    let (path, _) = astar(
        &mut g,
        (sx, sy, s.layer),
        goal,
        bounds_of(s, pitch),
        &HashMap::new(),
        via_cost,
        expanded,
        &mut None,
    )?;
    Some(polyline(s, &path, pitch))
}

/// A path as a polyline from the start to the end, its corners only.
fn polyline(s: &Search, path: &[Cell], pitch: Nm) -> Vec<Point> {
    let mut pts = vec![s.from];
    // Its cells between the ends; none on a one-cell path (the start's
    // cell is the end's: fuzz route, #2099).
    for c in path
        .get(1..path.len().saturating_sub(1))
        .unwrap_or_default()
    {
        pts.push(Point::new(c.0 * pitch, c.1 * pitch));
    }
    pts.push(s.to);
    pts.dedup();
    // Only the corners: a point in line with its neighbours adds nothing.
    let mut out: Vec<Point> = Vec::new();
    for p in pts {
        if out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            if orient(a, b, p) == 0
                && (b.x - a.x) * (p.x - b.x) >= 0
                && (b.y - a.y) * (p.y - b.y) >= 0
            {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// Up to `s.candidates` distinct guides, cheapest first (by vias, then
/// cost, then their steps), and what the search did.
pub fn guides<K: Clone, O: Obstacles<K>, C: Clearances<K>>(
    s: &Search,
    obstacles: &O,
    clearances: &C,
) -> (Vec<Guide>, Searched) {
    let (g, searched, _) = guides_in(s, obstacles, clearances, true, None);
    (g, searched)
}

/// [`guides`], reusing a shove search's verdicts when `s` is its
/// walkaround repair (same pitch, not shoving; else `prior` is unused),
/// and what this one learnt, for its own repair.
pub fn guides_after<K: Clone, O: Obstacles<K>, C: Clearances<K>>(
    s: &Search,
    obstacles: &O,
    clearances: &C,
    prior: Option<&Prior>,
) -> (Vec<Guide>, Searched, Prior) {
    guides_in(s, obstacles, clearances, true, prior)
}

/// [`guides`], with or without the corridor (its tests compare them).
fn guides_in<K: Clone, O: Obstacles<K>, C: Clearances<K>>(
    s: &Search,
    obstacles: &O,
    clearances: &C,
    corridor: bool,
    prior: Option<&Prior>,
) -> (Vec<Guide>, Searched, Prior) {
    let pitch = s.pitch.max(1);
    let mut searched = Searched {
        pitch,
        ..Searched::default()
    };
    let prior = prior.filter(|p| p.pitch == pitch && !s.shove);
    // A fine pitch searches a corridor first (ryueda 24.A): the shove
    // search's path for its repair, else a coarse search's.
    let band = if !(corridor && pitch <= CORRIDOR_BELOW) {
        None
    } else if let Some(pts) = prior.and_then(|p| p.path.clone()) {
        Some(Band {
            pts,
            r: CORRIDOR_CELLS * CORRIDOR_SCALES[0] * pitch,
            memo: HashMap::new(),
        })
    } else {
        CORRIDOR_SCALES.iter().find_map(|&k| {
            corridor_of(s, k, obstacles, clearances, &mut searched.expanded).map(|pts| Band {
                pts,
                r: CORRIDOR_CELLS * k * pitch,
                memo: HashMap::new(),
            })
        })
    };
    let mut g = grid(s, obstacles, clearances, false);
    g.band = band;
    g.prior = prior;
    let mut first: Option<Vec<Point>> = None;
    let via_cost = (VIA_COST_NM / pitch).max(1) * AXIS;
    let (sx, sy) = cell_of(s.from, pitch);
    let goal = cell_of(s.to, pitch);
    let start = (sx, sy, s.layer);
    let b = bounds_of(s, pitch);
    let mut out: Vec<Guide> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut penalty: HashMap<Cell, i64> = HashMap::new();
    let want = s.candidates.clamp(1, MAX_CANDIDATES);
    let mut margin = WINDOW_MARGIN_NM.div_euclid(pitch).max(2);
    let mut nearest = None;
    'grow: loop {
        // In a corridor, the whole board's window: the corridor bounds it.
        let window = if g.band.is_some() {
            b
        } else {
            (
                (sx.min(goal.0) - margin).max(b.0),
                (sy.min(goal.1) - margin).max(b.1),
                (sx.max(goal.0) + margin).min(b.2),
                (sy.max(goal.1) + margin).min(b.3),
            )
        };
        searched.windows += 1;
        for _ in 0..want * 2 {
            let Some((path, raw)) = astar(
                &mut g,
                start,
                goal,
                window,
                &penalty,
                via_cost,
                &mut searched.expanded,
                &mut nearest,
            ) else {
                break;
            };
            for c in &path {
                *penalty.entry(*c).or_insert(0) += DIVERSITY_COST;
            }
            if first.is_none() {
                first = Some(polyline(s, &path, pitch));
            }
            let mut clear =
                |a: Point, z: Point, l: usize| leg_clear(s, a, z, l, obstacles, clearances);
            let (steps, layers, vias) = steps_of(&path, s, pitch, &mut clear);
            let key = format!("{steps:?}");
            if seen.insert(key) {
                out.push(Guide {
                    steps,
                    layers,
                    vias,
                    cost: raw,
                });
            }
            if out.len() >= want || searched.expanded > SEARCH_EXPANSIONS {
                break 'grow;
            }
        }
        if !out.is_empty() || searched.expanded > SEARCH_EXPANSIONS {
            break;
        }
        // Nothing in the corridor: the windows, as without one.
        if g.band.take().is_some() {
            continue;
        }
        let whole = window.0 <= b.0 && window.1 <= b.1 && window.2 >= b.2 && window.3 >= b.3;
        if whole {
            break;
        }
        margin *= 2;
    }
    out.sort_by(|a, b| {
        (a.vias, a.cost, format!("{:?}", a.steps)).cmp(&(b.vias, b.cost, format!("{:?}", b.steps)))
    });
    if out.is_empty() {
        searched.enclosed = nearest.map(|(h, c)| Enclosed {
            at: Point::new(c.0 * pitch, c.1 * pitch),
            layer: c.2,
            distance_nm: h * pitch / AXIS,
        });
    }
    let learnt = Prior {
        pitch,
        cells: g
            .cells
            .iter()
            .filter(|(_, st)| **st != State::Movable)
            .map(|(c, st)| (*c, *st))
            .collect(),
        vias: g.vias,
        path: first,
    };
    (out, searched, learnt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Flat, Pads, pad};
    use crate::world::Blocks;
    use ryu_board::geom::Point as P;

    const MM: i64 = 1_000_000;

    fn search(from: P, to: P, layers: usize) -> Search {
        Search {
            net: 1,
            from,
            to,
            layer: 0,
            ends: vec![0],
            allowed: vec![true; layers],
            width: vec![200_000; layers],
            via_diameter: 600_000,
            via_span: Some((0, layers - 1)),
            pitch: 400_000,
            shove: false,
            bounds: Rect::new(P::new(-10 * MM, -10 * MM), P::new(30 * MM, 30 * MM)),
            candidates: 1,
            corners: Corners::Deg45,
            posture: Posture::Straight,
        }
    }

    /// A wall of net 9 on `layer` from y0 to y1 at x.
    fn wall(key: u32, layer: usize, x: i64, y0: i64, y1: i64) -> Item<u32> {
        Item {
            key,
            net: Some(9),
            layer,
            fixed: true,
            blocks: Blocks::All,
            body: Body::stroke(P::new(x, y0), P::new(x, y1), 500_000),
        }
    }

    #[test]
    fn a_clear_line_needs_no_step() {
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let (g, done) = guides(&s, &Pads(vec![]), &Flat(150_000));
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].steps, vec![]);
        assert_eq!(g[0].vias, 0);
        assert!(done.expanded > 0);
    }

    #[test]
    fn a_wall_on_one_layer_is_passed_by_a_via_pair_or_round_it() {
        // A wall across the top layer from y = -9 to 29 mm: the top can't
        // pass inside the window, so the guide dives under it.
        let w = Pads(vec![wall(1, 0, 5 * MM, -9 * MM, 29 * MM)]);
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let (g, _) = guides(&s, &w, &Flat(150_000));
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].vias, 2, "{g:?}");
        assert_eq!(g[0].layers, vec![0, 1, 0]);
        let via_xs: Vec<i64> = g[0]
            .steps
            .iter()
            .filter_map(|s| match s {
                Step::Via { at, .. } => Some(at.x),
                _ => None,
            })
            .collect();
        assert!(via_xs[0] < 5 * MM && via_xs[1] > 5 * MM, "{via_xs:?}");
    }

    /// A via keeps its floor from its own net's copper (ryueda 16.A): the
    /// legaliser's test, so a guide's via never lands where DRC's same-net
    /// spacing refuses it.
    #[test]
    fn a_guides_via_keeps_its_floor_from_its_own_net() {
        struct Floored;
        impl crate::world::Clearances<u32> for Floored {
            fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
                150_000
            }
            fn via_floor(&self, net: u32, other: &Item<u32>, _: usize) -> Option<i64> {
                (other.net == Some(net)).then_some(400_000)
            }
            fn reach(&self) -> i64 {
                400_000
            }
        }
        let wall_only = Pads(vec![wall(1, 0, 5 * MM, -9 * MM, 29 * MM)]);
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let first_via = |g: &[Guide]| {
            g[0].steps
                .iter()
                .find_map(|s| match s {
                    Step::Via { at, .. } => Some(*at),
                    _ => None,
                })
                .unwrap()
        };
        let (g, _) = guides(&s, &wall_only, &Floored);
        let at = first_via(&g);
        // A pad of the route's own net where that via stood.
        let mut own = pad(2, at.x, at.y);
        own.net = Some(1);
        own.layer = 0;
        let w = Pads(vec![wall(1, 0, 5 * MM, -9 * MM, 29 * MM), own.clone()]);
        let (g, _) = guides(&s, &w, &Floored);
        assert_eq!(g[0].vias, 2, "{g:?}");
        for st in &g[0].steps {
            if let Step::Via { at, .. } = st {
                let disc = Body::stroke(*at, *at, s.via_diameter);
                assert_eq!(
                    measure::closer(&disc, &own.body, 400_000),
                    Verdict::No,
                    "{at:?} within its floor of its own net's pad"
                );
            }
        }
        // Without a floor its own net's copper doesn't block it.
        let (g, _) = guides(&s, &w, &Flat(150_000));
        assert_eq!(first_via(&g), at);
    }

    /// ryueda 24.A: in shove mode another net's track is pushed aside,
    /// never crossed (a shove has no side for a crossed track), so a guide
    /// past a movable wall across the board changes layer.
    #[test]
    fn a_guide_never_crosses_another_nets_movable_track() {
        let mut t = wall(1, 0, 5 * MM, -9 * MM, 29 * MM);
        t.fixed = false;
        t.body = Body::stroke(P::new(5 * MM, -9 * MM), P::new(5 * MM, 29 * MM), 200_000);
        let mut s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        s.shove = true;
        let (g, _) = guides(&s, &Pads(vec![t]), &Flat(150_000));
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].vias, 2, "{g:?}");
    }

    /// ryueda 24.A: what the caller's router crosses on a second pass (a
    /// courtyard under `warn`, 16.E) is a cost to the search, not a wall.
    #[test]
    fn a_soft_obstacle_is_crossed_at_a_cost() {
        struct Soft;
        impl crate::world::Clearances<u32> for Soft {
            fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
                150_000
            }
            fn reach(&self) -> i64 {
                150_000
            }
            fn soft(&self, _: &Item<u32>) -> bool {
                true
            }
        }
        let w = Pads(vec![
            wall(1, 0, 5 * MM, -11 * MM, 31 * MM),
            wall(2, 1, 5 * MM, -11 * MM, 31 * MM),
        ]);
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let (g, _) = guides(&s, &w, &Flat(150_000));
        assert!(g.is_empty(), "walls on both layers: {g:?}");
        let (g, _) = guides(&s, &w, &Soft);
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].vias, 0, "{g:?}");
    }

    /// ryueda 24.A: a string-pulled shortcut is judged as the router lays
    /// it (a 45° dogleg), not as the straight line between its ends.
    #[test]
    fn a_shortcut_is_judged_as_its_dogleg() {
        let (from, to) = (P::new(0, 0), P::new(10 * MM, 3 * MM));
        // Where the 45° leg's corner lands, well clear of the straight line.
        let corner = leg(from, to, Posture::Straight, Corners::Deg45)[1];
        assert_eq!(corner, P::new(7 * MM, 0));
        let w = Pads(vec![pad(1, corner.x, corner.y)]);
        let mut s = search(from, to, 1);
        let (g, _) = guides(&s, &w, &Flat(150_000));
        assert_eq!(g.len(), 1, "{g:?}");
        assert!(
            !g[0].steps.is_empty(),
            "the dogleg would cross the pad: {g:?}"
        );
        s.corners = Corners::Any;
        let (g, _) = guides(&s, &w, &Flat(150_000));
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].steps, vec![], "a straight leg shortcuts: {g:?}");
    }

    /// ryueda 24.A: a fine pitch searches a coarse corridor first, and
    /// finds the same way through far fewer cells where A* would flood
    /// (a wall on both layers with its only gap far off). In the open, A*
    /// runs nearly straight and the corridor saves little.
    #[test]
    fn a_fine_search_keeps_to_the_corridor() {
        let w = Pads(vec![
            wall(1, 0, 15 * MM, -11 * MM, 25 * MM),
            wall(2, 1, 15 * MM, -11 * MM, 25 * MM),
        ]);
        let mut s = search(P::new(0, 0), P::new(30 * MM, 0), 2);
        s.pitch = 100_000;
        s.bounds = Rect::new(P::new(-10 * MM, -10 * MM), P::new(40 * MM, 30 * MM));
        let (with, a, _) = guides_in(&s, &w, &Flat(150_000), true, None);
        let (without, b, _) = guides_in(&s, &w, &Flat(150_000), false, None);
        assert_eq!(with.len(), 1, "{with:?}");
        assert_eq!(
            (&with[0].layers, with[0].vias),
            (&without[0].layers, without[0].vias)
        );
        // 45,359 against 403,783 when written.
        assert!(
            a.expanded * 5 < b.expanded,
            "{} against {}",
            a.expanded,
            b.expanded
        );
    }

    /// ryueda 24.A: a walkaround repair reusing its shove search's
    /// verdicts finds what it finds alone.
    #[test]
    fn a_repair_reuses_its_shove_searchs_verdicts() {
        let mut t = wall(1, 0, 5 * MM, -9 * MM, 29 * MM);
        t.fixed = false;
        t.body = Body::stroke(P::new(5 * MM, -9 * MM), P::new(5 * MM, 29 * MM), 200_000);
        let w = Pads(vec![t, pad(2, 8 * MM, MM)]);
        let mut s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        s.shove = true;
        let (_, _, prior) = guides_after(&s, &w, &Flat(150_000), None);
        // The repair: everything fixed. The pads world's items are fixed
        // by their flag, so the walk's world is the same items, fixed.
        let mut fixed = w.0.clone();
        for i in &mut fixed {
            i.fixed = true;
        }
        let walled = Pads(fixed);
        s.shove = false;
        let (alone, ..) = guides_after(&s, &walled, &Flat(150_000), None);
        let (reused, ..) = guides_after(&s, &walled, &Flat(150_000), Some(&prior));
        assert!(!alone.is_empty(), "{alone:?}");
        // No corridor at this pitch: the verdicts are the same, so the
        // guides are too.
        assert_eq!(alone, reused);
        // Another pitch's verdicts are never used.
        s.pitch *= 2;
        let (other, ..) = guides_after(&s, &walled, &Flat(150_000), Some(&prior));
        let (fresh, ..) = guides_after(&s, &walled, &Flat(150_000), None);
        assert_eq!(other, fresh);
    }

    /// ryueda 24.A: a search shut in says where it got nearest its end.
    #[test]
    fn a_wall_across_the_board_is_enclosed() {
        let w = Pads(vec![
            wall(1, 0, 5 * MM, -11 * MM, 31 * MM),
            wall(2, 1, 5 * MM, -11 * MM, 31 * MM),
        ]);
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let (g, done) = guides(&s, &w, &Flat(150_000));
        assert!(g.is_empty(), "{g:?}");
        let e = done.enclosed.expect("enclosed");
        // On the start's side, as near the wall as the clearance lets it.
        assert!(e.at.x < 5 * MM && e.at.x > 3 * MM, "{e:?}");
        assert_eq!(e.distance_nm % s.pitch, 0, "{e:?}");
        assert!(e.distance_nm >= 5 * MM, "{e:?}");
        // A search that finds a way isn't enclosed.
        let (g, done) = guides(&s, &Pads(vec![]), &Flat(150_000));
        assert!(!g.is_empty() && done.enclosed.is_none());
    }

    /// Nothing in the corridor isn't nothing: the windows are searched as
    /// without one. A wall the coarse search's optimism passes (a gap
    /// narrower than its judge sees) leaves the fine search to go round.
    #[test]
    fn a_corridor_with_no_way_falls_back_to_the_windows() {
        // Two walls on top with a gap the track can't pass but a coarse
        // cell's point can; the bottom is barred too, far off.
        let w = Pads(vec![
            wall(1, 0, 15 * MM, -9 * MM, -100_000),
            wall(2, 0, 15 * MM, 100_000, 29 * MM),
        ]);
        let mut s = search(P::new(0, 0), P::new(30 * MM, 0), 1);
        s.pitch = 100_000;
        s.via_span = None;
        s.bounds = Rect::new(P::new(-10 * MM, -10 * MM), P::new(40 * MM, 30 * MM));
        let (with, _, _) = guides_in(&s, &w, &Flat(150_000), true, None);
        let (without, _, _) = guides_in(&s, &w, &Flat(150_000), false, None);
        assert_eq!(with, without);
        assert_eq!(with.len(), 1, "{with:?}");
    }

    /// The fuzzer's crash-e242dc15 (route, #2099 review): ends 0.1 mm
    /// apart, one 0.4 mm cell, under a via and a track of another net in
    /// shove mode at 90° corners. The one-cell path sliced its interior
    /// as `path[1..0]`; it is a polyline from the start to the end.
    #[test]
    fn ends_in_one_cell_make_a_polyline_not_a_panic() {
        let w = crate::testing::Tracks(
            vec![
                crate::world::Movable::Track {
                    key: 1,
                    net: 2,
                    layer: 1,
                    pts: vec![P::new(0, 6_400_000), P::new(0, 0)],
                    width: 200_000,
                    radius: 0,
                },
                crate::world::Movable::Via {
                    key: 100,
                    net: 2,
                    at: P::new(0, 0),
                    diameter: 600_000,
                    drill: 300_000,
                    span: (0, 1),
                    diameters: Vec::new(),
                },
            ],
            vec![],
        );
        let mut s = search(P::new(0, 0), P::new(100_000, 0), 2);
        s.ends = vec![0, 1];
        s.shove = true;
        s.candidates = 2;
        s.corners = Corners::Deg90;
        s.bounds = Rect::new(
            P::new(-1_000_000, -1_000_000),
            P::new(21_000_000, 21_000_000),
        );
        let _ = guides(&s, &w, &Flat(150_000));
        assert_eq!(
            polyline(&s, &[(0, 0, 0)], s.pitch),
            [P::new(0, 0), P::new(100_000, 0)]
        );
    }

    /// The fuzzer's crash-7b8a7f0a (route, #2099 review): ends 0.1 mm
    /// apart in one 0.4 mm cell, beside a pad their straight leg is too
    /// close to. The search gave the empty guide unjudged, which the walk
    /// refuses; a guide is only one the walk lays.
    #[test]
    fn ends_in_one_cell_give_no_guide_the_walk_refuses() {
        let w = Pads(vec![Item {
            key: 200,
            net: Some(30),
            layer: 0,
            fixed: true,
            blocks: Blocks::All,
            body: Body::stroke(P::new(500_000, 0), P::new(1_000_000, 0), 600_000),
        }]);
        let mut s = search(P::new(0, 0), P::new(0, 100_000), 2);
        s.ends = vec![0, 1];
        s.candidates = 2;
        s.bounds = Rect::new(
            P::new(-1_000_000, -1_000_000),
            P::new(21_000_000, 21_000_000),
        );
        let (gs, _) = guides(&s, &w, &Flat(150_000));
        let ask = crate::route::Ask {
            net: 1,
            from: s.from,
            to: s.to,
            layer: 0,
            steps: vec![],
            corners: Corners::Deg45,
            posture: Posture::Straight,
            radius: 500_000,
            width: vec![200_000; 2],
            via_diameter: 600_000,
            grid: 50_000,
            via_search: 1_000_000,
            sides: Vec::new(),
            via_prefer: None,
            detour_factor: 4,
            mode: crate::route::Mode::Walkaround,
            caps: crate::shove::Caps::DEFAULT,
        };
        assert!(crate::route::route(&ask, &w, &Flat(150_000)).is_err());
        for g in gs {
            let mut t = ask.clone();
            t.steps = g.steps.clone();
            assert!(
                crate::route::route(&t, &w, &Flat(150_000)).is_ok(),
                "a guide the walk refuses: {g:?}"
            );
        }
    }

    #[test]
    fn a_short_obstacle_is_walked_round_on_one_layer() {
        let w = Pads(vec![pad(1, 5 * MM, 0)]);
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let (g, _) = guides(&s, &w, &Flat(150_000));
        assert_eq!(g[0].vias, 0, "{g:?}");
        assert!(!g[0].steps.is_empty(), "a waypoint round the pad: {g:?}");
    }

    #[test]
    fn candidates_differ_and_come_cheapest_first() {
        let w = Pads(vec![pad(1, 5 * MM, 0)]);
        let mut s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        s.candidates = 3;
        let (g, _) = guides(&s, &w, &Flat(150_000));
        assert!(g.len() >= 2, "{g:?}");
        let keys: BTreeSet<String> = g.iter().map(|x| format!("{:?}", x.steps)).collect();
        assert_eq!(keys.len(), g.len());
        assert!(
            g.windows(2)
                .all(|p| (p[0].vias, p[0].cost) <= (p[1].vias, p[1].cost))
        );
    }

    #[test]
    fn nothing_found_inside_the_board_is_empty() {
        // Walls on both layers round the end.
        let mut items = Vec::new();
        for (k, l) in [(1, 0), (2, 1)] {
            items.push(wall(k, l, 5 * MM, -10 * MM, 30 * MM));
        }
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let (g, done) = guides(&s, &Pads(items), &Flat(150_000));
        assert!(g.is_empty());
        assert!(done.windows >= 2, "{done:?}");
    }

    #[test]
    fn the_same_world_gives_the_same_guides() {
        let w = Pads(vec![pad(1, 5 * MM, 0), pad(2, 6 * MM, MM)]);
        let mut s = search(P::new(0, 0), P::new(10 * MM, 0), 4);
        s.candidates = 4;
        let one = guides(&s, &w, &Flat(150_000));
        let two = guides(&s, &w, &Flat(150_000));
        assert_eq!(one, two);
    }

    #[test]
    fn a_guides_steps_route_where_the_direct_route_is_refused() {
        use crate::leg::{Corners, Posture};
        use crate::route::{Ask, Mode, route};
        let w = Pads(vec![
            wall(1, 0, 5 * MM, -20 * MM, 40 * MM),
            pad(2, 3 * MM, 2 * MM),
        ]);
        let mut ask = Ask {
            net: 1,
            from: P::new(0, 0),
            to: P::new(10 * MM, 0),
            layer: 0,
            steps: vec![],
            corners: Corners::Deg45,
            posture: Posture::Straight,
            radius: 0,
            width: vec![200_000; 2],
            via_diameter: 600_000,
            grid: 50_000,
            via_search: 2 * MM,
            sides: Vec::new(),
            via_prefer: None,
            detour_factor: 3,
            mode: Mode::Walkaround,
            caps: crate::shove::Caps::DEFAULT,
        };
        assert!(route(&ask, &w, &Flat(150_000)).is_err());
        let s = search(P::new(0, 0), P::new(10 * MM, 0), 2);
        let (g, _) = guides(&s, &w, &Flat(150_000));
        ask.steps = g[0].steps.clone();
        let r = route(&ask, &w, &Flat(150_000)).unwrap();
        assert_eq!(r.vias.len(), 2);
        for run in &r.runs {
            assert!(crate::route::edges_clear(
                &run.edges,
                run.layer,
                1,
                200_000,
                &w,
                &Flat(150_000)
            ));
        }
    }
}
