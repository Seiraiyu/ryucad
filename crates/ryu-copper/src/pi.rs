//! DC power integrity (design 1144, ryueda 12.E): a rail's copper as a
//! resistive network and its voltages solved. Product-neutral: the caller
//! gives each layer's area copper (pours and pads, merged) as a `Sheet`,
//! each track as a `Strip` (its centreline, width and sheet conductance),
//! each via as a `Barrel`, and the sources (held at a voltage) and loads
//! (drawing a current) as `Tap`s.
//!
//! - **Sheets** are meshed as a square grid of `cell_nm`: a cell is copper
//!   when its centre is in the sheet's copper (an uncertain verdict counts
//!   as copper), and neighbouring copper cells are joined by the sheet's
//!   conductance per square (a square cell is one square).
//! - **Strips** are exact: each segment of the centreline is a resistor of
//!   `L / (w · g)`; a vertex inside a copper cell of its layer is that
//!   cell's node, else a node of its own shared by every strip vertex at
//!   the same point and layer.
//! - **Barrels** join a via's node on each layer it spans to the next.
//! - A tap is the node of the cell containing it, else the strip vertex at
//!   it, else the nearest node of its layer within `reach_nm`.
//! - Nodes no source reaches are left out, and a load among them has no
//!   voltage. The rest is solved by conjugate gradient with an incomplete
//!   Cholesky (IC(0)) preconditioner, the nodes in the order they were
//!   made and every sum in index order, to a relative residual of
//!   [`RESIDUAL`], at most [`MAX_ITERATIONS`] iterations.
//!
//! The same problem gives the same bits on every platform and thread
//! count: the grid's rows are judged in parallel and collected in order,
//! and the solve is sequential.

use crate::poly::Polygons;
use rayon::prelude::*;
use ryu_board::geom::{Point, Rect};
use std::collections::BTreeMap;

/// The relative residual a solve stops at.
pub const RESIDUAL: f64 = 1e-12;
/// The most iterations a solve takes.
pub const MAX_ITERATIONS: usize = 20_000;

/// One layer's area copper: pours and pads merged.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub layer: usize,
    pub copper: Polygons,
    /// Conductance per square, S (copper thickness over resistivity).
    pub g_square: f64,
    /// A corner of the mesh's cells; the copper's own box's least without
    /// one. A part of a layer's copper meshed from the whole's corner has
    /// the whole's cells.
    pub origin: Option<Point>,
}

/// A track: its centreline, width and its copper's conductance per square.
#[derive(Clone, Debug)]
pub struct Strip {
    pub layer: usize,
    pub path: Vec<Point>,
    pub width_nm: i64,
    pub g_square: f64,
}

/// A via: the layers it joins in order and the conductance between each
/// layer and the next (`g.len() == layers.len() - 1`).
#[derive(Clone, Debug)]
pub struct Barrel {
    pub at: Point,
    pub layers: Vec<usize>,
    pub g: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tap {
    pub at: Point,
    pub layer: usize,
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub sheets: Vec<Sheet>,
    pub strips: Vec<Strip>,
    pub barrels: Vec<Barrel>,
    /// Taps held at a voltage, V.
    pub sources: Vec<(Tap, f64)>,
    /// Taps drawing a current, A.
    pub loads: Vec<(Tap, f64)>,
    pub cell_nm: i64,
    /// How far a tap or a barrel may reach for a node.
    pub reach_nm: i64,
    /// The most nodes the network may have.
    pub max_nodes: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PiError {
    /// More nodes than `max_nodes`.
    CapExceeded { nodes: usize, limit: usize },
    /// The solve didn't reach its residual.
    Unconverged { iterations: usize, residual: f64 },
    /// A source's tap finds no copper.
    SourceOff { index: usize },
    /// No source at all.
    NoSource,
}

/// One layer's grid and each copper cell's voltage, for the drop's map.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerMap {
    pub layer: usize,
    pub origin: Point,
    pub cell_nm: i64,
    pub nx: usize,
    pub ny: usize,
    /// Row by row from `origin`; `None` off the copper or unreached.
    pub volts: Vec<Option<f64>>,
}

impl LayerMap {
    /// The voltage of the cell holding `p`, when it has one.
    pub fn at(&self, p: Point) -> Option<f64> {
        if p.x < self.origin.x || p.y < self.origin.y {
            return None;
        }
        let i = ((p.x - self.origin.x) / self.cell_nm) as usize;
        let j = ((p.y - self.origin.y) / self.cell_nm) as usize;
        if i >= self.nx || j >= self.ny {
            return None;
        }
        self.volts[j * self.nx + i]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    /// Each load's voltage, `None` when no source reaches it (or its tap
    /// finds no copper).
    pub loads: Vec<Option<f64>>,
    /// Each strip's largest segment current, A.
    pub strips: Vec<f64>,
    /// Each barrel's largest span current, A.
    pub barrels: Vec<f64>,
    pub maps: Vec<LayerMap>,
    pub nodes: usize,
    pub iterations: usize,
    pub residual: f64,
}

struct Grid {
    layer: usize,
    x0: i64,
    y0: i64,
    nx: usize,
    ny: usize,
    node: Vec<Option<u32>>,
    /// Its first node: a grid's follow one another in its cells' order.
    first: u32,
}

struct Net {
    nodes: Vec<(usize, Point)>,
    edges: Vec<(u32, u32, f64)>,
    grids: Vec<Grid>,
    vertex: BTreeMap<(usize, i64, i64), u32>,
    cell: i64,
}

impl Net {
    fn add(&mut self, layer: usize, p: Point) -> u32 {
        self.nodes.push((layer, p));
        (self.nodes.len() - 1) as u32
    }

    fn cell_of(&self, layer: usize, p: Point) -> Option<u32> {
        let g = self.grids.iter().find(|g| g.layer == layer)?;
        if p.x < g.x0 || p.y < g.y0 {
            return None;
        }
        let i = ((p.x - g.x0) / self.cell) as usize;
        let j = ((p.y - g.y0) / self.cell) as usize;
        if i >= g.nx || j >= g.ny {
            return None;
        }
        g.node[j * g.nx + i]
    }

    /// The node at `p` on `layer`: its cell's, the strip vertex there,
    /// else the nearest node within `reach` (ties by index).
    fn find(&self, layer: usize, p: Point, reach: i64) -> Option<u32> {
        if let Some(n) = self.cell_of(layer, p) {
            return Some(n);
        }
        if let Some(n) = self.vertex.get(&(layer, p.x, p.y)) {
            return Some(*n);
        }
        let r2 = (reach as i128) * (reach as i128);
        let mut best: Option<(i128, u32)> = None;
        for (k, (l, q)) in self.nodes.iter().enumerate() {
            if *l != layer {
                continue;
            }
            let (dx, dy) = ((q.x - p.x) as i128, (q.y - p.y) as i128);
            let d = dx * dx + dy * dy;
            if d <= r2 && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, k as u32));
            }
        }
        best.map(|b| b.1)
    }
}

fn len(a: Point, b: Point) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    ryu_math::sqrt(dx * dx + dy * dy)
}

/// Which of a row's `nx` cell centres (`x0 + i·h`, at `y`) the rings'
/// `edges` hold, exactly, by their winding number: each edge crossing the
/// row (half-open in y) winds round the centres left of where it crosses,
/// counted by integer division.
fn row(edges: &[(Point, Point)], y: i64, x0: i64, h: i64, nx: usize) -> Vec<bool> {
    // How the winding changes from one centre to the next.
    let mut step = vec![0i32; nx + 1];
    for (a, b) in edges.iter().filter(|(a, b)| (a.y <= y) != (b.y <= y)) {
        // It crosses at `a.x + along / rise`, `rise` positive.
        let s = if b.y > a.y { 1 } else { -1 };
        let rise = i128::from((b.y - a.y).abs());
        let along = i128::from(s) * i128::from(b.x - a.x) * i128::from(y - a.y);
        let span = i128::from(h) * rise;
        let past = along - i128::from(x0 - a.x) * rise;
        // The least `i` whose centre isn't left of it.
        let left = (past + span - 1).div_euclid(span).clamp(0, nx as i128) as usize;
        step[0] += s;
        step[left] -= s;
    }
    let mut w = 0;
    step[..nx]
        .iter()
        .map(|s| {
            w += s;
            w != 0
        })
        .collect()
}

/// The network a problem makes: its nodes and edges, and each strip's
/// and barrel's edges.
/// A barrel's spans from layer index `a` to `b` (`b > a`).
fn b_spans(g: &[f64], a: usize, b: usize) -> &[f64] {
    &g[a.min(g.len())..b.min(g.len())]
}

/// Each barrel's edges: the edge, and the spans `from..to` it stands for.
type BarrelEdges = Vec<Vec<(usize, usize, usize)>>;

fn build(p: &Problem) -> Result<(Net, Vec<Vec<usize>>, BarrelEdges), PiError> {
    let h = p.cell_nm.max(1);
    let mut net = Net {
        nodes: Vec::new(),
        edges: Vec::new(),
        grids: Vec::new(),
        vertex: BTreeMap::new(),
        cell: h,
    };
    for s in &p.sheets {
        let Some(b) = s.copper.bounds() else { continue };
        let from =
            |least: i64, o: Option<i64>| o.map_or(least, |o| least - (least - o).rem_euclid(h));
        let at = Point::new(
            from(b.min.x, s.origin.map(|o| o.x)),
            from(b.min.y, s.origin.map(|o| o.y)),
        );
        let nx = ((b.max.x - at.x) / h + 1).max(1) as usize;
        let ny = ((b.max.y - at.y) / h + 1).max(1) as usize;
        if nx.saturating_mul(ny) > p.max_nodes.saturating_mul(4) {
            return Err(PiError::CapExceeded {
                nodes: nx * ny,
                limit: p.max_nodes,
            });
        }
        let edges: Vec<(Point, Point)> = s
            .copper
            .polygons
            .iter()
            .flat_map(|p| p.rings())
            .flat_map(|r| (0..r.len()).map(move |k| (r[k], r[(k + 1) % r.len()])))
            .collect();
        // Each row's edges: those crossing it, half-open as `row` asks.
        let mut on: Vec<Vec<(Point, Point)>> = vec![Vec::new(); ny];
        let y0 = at.y + h / 2;
        for e in &edges {
            let (lo, hi) = (e.0.y.min(e.1.y), e.0.y.max(e.1.y));
            // The least row at or over `y`.
            let least = |y: i64| (y - y0 + h - 1).div_euclid(h).clamp(0, ny as i64) as usize;
            for r in &mut on[least(lo)..least(hi)] {
                r.push(*e);
            }
        }
        let rows: Vec<Vec<bool>> = on
            .par_iter()
            .enumerate()
            .map(|(j, edges)| row(edges, y0 + j as i64 * h, at.x + h / 2, h, nx))
            .collect();
        let mut node = vec![None; nx * ny];
        let first = net.nodes.len() as u32;
        for (j, row) in rows.iter().enumerate() {
            for (i, inside) in row.iter().enumerate() {
                if *inside {
                    let c = Point::new(at.x + i as i64 * h + h / 2, at.y + j as i64 * h + h / 2);
                    node[j * nx + i] = Some(net.add(s.layer, c));
                    if net.nodes.len() > p.max_nodes {
                        return Err(PiError::CapExceeded {
                            nodes: net.nodes.len(),
                            limit: p.max_nodes,
                        });
                    }
                }
            }
        }
        for j in 0..ny {
            for i in 0..nx {
                let Some(a) = node[j * nx + i] else { continue };
                if i + 1 < nx
                    && let Some(r) = node[j * nx + i + 1]
                {
                    net.edges.push((a, r, s.g_square));
                }
                if j + 1 < ny
                    && let Some(u) = node[(j + 1) * nx + i]
                {
                    net.edges.push((a, u, s.g_square));
                }
            }
        }
        net.grids.push(Grid {
            layer: s.layer,
            x0: at.x,
            y0: at.y,
            nx,
            ny,
            node,
            first,
        });
    }
    let mut strip_edges = vec![Vec::new(); p.strips.len()];
    for (k, st) in p.strips.iter().enumerate() {
        let mut prev: Option<(u32, Point)> = None;
        for &v in &st.path {
            let n = match net.cell_of(st.layer, v) {
                Some(n) => n,
                None => match net.vertex.get(&(st.layer, v.x, v.y)) {
                    Some(n) => *n,
                    None => {
                        let n = net.add(st.layer, v);
                        net.vertex.insert((st.layer, v.x, v.y), n);
                        n
                    }
                },
            };
            if let Some((a, pa)) = prev
                && a != n
            {
                let l = len(pa, v);
                if l > 0.0 {
                    strip_edges[k].push(net.edges.len());
                    net.edges.push((a, n, st.g_square * st.width_nm as f64 / l));
                }
            }
            prev = Some((n, v));
        }
        if net.nodes.len() > p.max_nodes {
            return Err(PiError::CapExceeded {
                nodes: net.nodes.len(),
                limit: p.max_nodes,
            });
        }
    }
    let mut barrel_edges = vec![Vec::new(); p.barrels.len()];
    for (k, bar) in p.barrels.iter().enumerate() {
        let ends: Vec<Option<u32>> = bar
            .layers
            .iter()
            .map(|l| net.find(*l, bar.at, p.reach_nm))
            .collect();
        // A layer with no copper of the net at the barrel is passed
        // through: the barrel joins the copper either side of it, its
        // spans' resistances in series.
        let found: Vec<(usize, u32)> = ends
            .iter()
            .enumerate()
            .filter_map(|(s, e)| e.map(|n| (s, n)))
            .collect();
        for w in found.windows(2) {
            let ((a, x), (b, y)) = (w[0], w[1]);
            let r: f64 = b_spans(&bar.g, a, b).iter().map(|g| 1.0 / g).sum();
            if x != y && r > 0.0 {
                barrel_edges[k].push((net.edges.len(), a, b));
                net.edges.push((x, y, 1.0 / r));
            }
        }
    }
    Ok((net, strip_edges, barrel_edges))
}

/// The ways through a problem's copper, built once to measure many
/// distances ([`Paths::distance`]).
pub struct Paths {
    net: Net,
    /// Each grid node's cell in its grid.
    cell: Vec<u32>,
    /// The strips' and barrels' ways, by node. A grid's are its cells'
    /// neighbours, looked up as a search comes to them.
    ways: BTreeMap<u32, Vec<(u32, f64)>>,
    reach: i64,
}

impl Paths {
    /// The problem's copper as a graph: neighbouring copper cells (diagonals
    /// too, `√2` cells), strips' segments, and barrels by `barrel_nm` per
    /// span (the caller's depths). `None` when the copper can't be meshed.
    pub fn new(p: &Problem, barrel_nm: &[Vec<f64>]) -> Option<Paths> {
        let (net, strip_edges, barrel_edges) = build(p).ok()?;
        let mut ways: BTreeMap<u32, Vec<(u32, f64)>> = BTreeMap::new();
        let mut push = |x: u32, y: u32, d: f64| {
            ways.entry(x).or_default().push((y, d));
            ways.entry(y).or_default().push((x, d));
        };
        for es in &strip_edges {
            for e in es {
                let (x, y, _) = net.edges[*e];
                let d = len(net.nodes[x as usize].1, net.nodes[y as usize].1);
                push(x, y, d);
            }
        }
        for (k, es) in barrel_edges.iter().enumerate() {
            for &(e, a, b) in es {
                let (x, y, _) = net.edges[e];
                let d = barrel_nm
                    .get(k)
                    .map_or(0.0, |v| b_spans(v, a, b).iter().sum());
                push(x, y, d);
            }
        }
        let cell = net
            .grids
            .iter()
            .flat_map(|g| {
                g.node
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.is_some())
                    .map(|(k, _)| k as u32)
            })
            .collect();
        Some(Paths {
            net,
            cell,
            ways,
            reach: p.reach_nm,
        })
    }

    /// Each node a step from `u`, and how long the step is.
    fn next(&self, u: u32, mut each: impl FnMut(u32, f64)) {
        if let Some(&k) = self.cell.get(u as usize) {
            let g = &self.net.grids[self.net.grids.partition_point(|g| g.first <= u) - 1];
            let (i, j) = (k as usize % g.nx, k as usize / g.nx);
            let h = self.net.cell as f64;
            for jj in j.saturating_sub(1)..=(j + 1).min(g.ny - 1) {
                for ii in i.saturating_sub(1)..=(i + 1).min(g.nx - 1) {
                    if (ii, jj) == (i, j) {
                        continue;
                    }
                    if let Some(v) = g.node[jj * g.nx + ii] {
                        let slant = ii != i && jj != j;
                        each(
                            v,
                            if slant {
                                h * std::f64::consts::SQRT_2
                            } else {
                                h
                            },
                        );
                    }
                }
            }
        }
        for &(v, w) in self.ways.get(&u).into_iter().flatten() {
            each(v, w);
        }
    }

    /// The shortest way from tap `a` to the nearest of `to`, nanometres;
    /// `None` when no way joins them.
    pub fn distance(&self, a: Tap, to: &[Tap]) -> Option<f64> {
        self.search(a, to, f64::INFINITY).way()
    }

    /// [`Paths::distance`], going no farther than `most`, and what was found
    /// when it finds no way.
    pub fn search(&self, a: Tap, to: &[Tap], most: f64) -> Found {
        let n = self.net.nodes.len();
        let Some(start) = self.net.find(a.layer, a.at, self.reach) else {
            return Found::Ends(None);
        };
        let mut reached: Option<Rect> = None;
        let mut goal = vec![false; n];
        for t in to {
            if let Some(g) = self.net.find(t.layer, t.at, self.reach) {
                goal[g as usize] = true;
            }
        }
        // Dijkstra; the next node the nearest, ties by index.
        let mut dist = vec![f64::INFINITY; n];
        let mut done = vec![false; n];
        let mut heap = std::collections::BinaryHeap::new();
        dist[start as usize] = 0.0;
        heap.push(std::cmp::Reverse((Ordered(0.0), start)));
        while let Some(std::cmp::Reverse((Ordered(d), u))) = heap.pop() {
            if d > most {
                return Found::Past;
            }
            if done[u as usize] {
                continue;
            }
            if goal[u as usize] {
                return Found::Way(d);
            }
            done[u as usize] = true;
            let at = Rect::of_point(self.net.nodes[u as usize].1);
            reached = Some(reached.map_or(at, |r| r.union(at)));
            self.next(u, |v, w| {
                let nd = d + w;
                if nd < dist[v as usize] {
                    dist[v as usize] = nd;
                    heap.push(std::cmp::Reverse((Ordered(nd), v)));
                }
            });
        }
        Found::Ends(reached)
    }
}

/// What [`Paths::search`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    /// The shortest way, nanometres.
    Way(f64),
    /// No way up to the most asked, and copper that goes on past it.
    Past,
    /// All the copper joined to the start, which is none of the ends: the
    /// box it reaches over, `None` with no copper at the start.
    Ends(Option<Rect>),
}

impl Found {
    pub fn way(self) -> Option<f64> {
        match self {
            Found::Way(d) => Some(d),
            _ => None,
        }
    }
}

/// The shortest way through the problem's copper from tap `a` to the
/// nearest of `to`, nanometres ([`Paths`] built for one distance).
pub fn distance(p: &Problem, a: Tap, to: &[Tap], barrel_nm: &[Vec<f64>]) -> Option<f64> {
    Paths::new(p, barrel_nm)?.distance(a, to)
}

/// An `f64` ordered by `total_cmp`, for the heap.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ordered(f64);

impl Eq for Ordered {}

impl PartialOrd for Ordered {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Ordered {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

/// The problem solved.
pub fn solve(p: &Problem) -> Result<Solution, PiError> {
    solve_from(p, &[])
}

/// The problem solved from a guess: each node starts at the voltage of
/// the `guess` cell it lies in (a coarser mesh's maps), else at the
/// sources' first voltage. The answer is the same to the residual; only
/// the iterations differ.
pub fn solve_from(p: &Problem, guess: &[LayerMap]) -> Result<Solution, PiError> {
    if p.sources.is_empty() {
        return Err(PiError::NoSource);
    }
    let (net, strip_edges, barrel_edges) = build(p)?;
    let n = net.nodes.len();
    let mut fixed: Vec<Option<f64>> = vec![None; n];
    for (k, (t, v)) in p.sources.iter().enumerate() {
        let node = net
            .find(t.layer, t.at, p.reach_nm)
            .ok_or(PiError::SourceOff { index: k })?;
        fixed[node as usize] = Some(*v);
    }
    // Adjacency, in edge order.
    let mut adj: Vec<Vec<(u32, f64)>> = vec![Vec::new(); n];
    for &(a, b, g) in &net.edges {
        adj[a as usize].push((b, g));
        adj[b as usize].push((a, g));
    }
    // Nodes a source reaches, breadth first from the sources in order.
    let mut reached = vec![false; n];
    let mut queue = std::collections::VecDeque::new();
    for (i, f) in fixed.iter().enumerate() {
        if f.is_some() {
            reached[i] = true;
            queue.push_back(i);
        }
    }
    while let Some(u) = queue.pop_front() {
        for &(v, _) in &adj[u] {
            if !reached[v as usize] {
                reached[v as usize] = true;
                queue.push_back(v as usize);
            }
        }
    }
    let load_nodes: Vec<Option<u32>> = p
        .loads
        .iter()
        .map(|(t, _)| net.find(t.layer, t.at, p.reach_nm))
        .collect();
    let mut inject = vec![0.0; n];
    for ((_, i), node) in p.loads.iter().zip(&load_nodes) {
        if let Some(node) = node {
            inject[*node as usize] -= *i;
        }
    }
    // The unknowns: reached nodes not held.
    let mut index = vec![usize::MAX; n];
    let mut free = Vec::new();
    for i in 0..n {
        if reached[i] && fixed[i].is_none() {
            index[i] = free.len();
            free.push(i);
        }
    }
    let m = free.len();
    // A in CSR, columns ascending; b.
    let mut rows: Vec<Vec<(usize, f64)>> = vec![Vec::new(); m];
    let mut rhs = vec![0.0; m];
    for (r, &u) in free.iter().enumerate() {
        let mut diag = 0.0;
        let mut cols: BTreeMap<usize, f64> = BTreeMap::new();
        for &(v, g) in &adj[u] {
            diag += g;
            let v = v as usize;
            match fixed[v] {
                Some(vv) => rhs[r] += g * vv,
                None => *cols.entry(index[v]).or_insert(0.0) -= g,
            }
        }
        rhs[r] += inject[u];
        cols.insert(r, diag);
        rows[r] = cols.into_iter().collect();
    }
    let start = p.sources[0].1;
    let x0: Vec<f64> = free
        .iter()
        .map(|&u| {
            let (layer, at) = net.nodes[u];
            guess
                .iter()
                .find(|g| g.layer == layer)
                .and_then(|g| g.at(at))
                .unwrap_or(start)
        })
        .collect();
    let (x, iterations, residual) = pcg(&rows, &rhs, x0)?;
    let mut volts: Vec<Option<f64>> = vec![None; n];
    for i in 0..n {
        volts[i] = match fixed[i] {
            Some(v) => Some(v),
            None if reached[i] => Some(x[index[i]]),
            None => None,
        };
    }
    let current = |e: usize| -> f64 {
        let (a, b, g) = net.edges[e];
        match (volts[a as usize], volts[b as usize]) {
            (Some(va), Some(vb)) => (g * (va - vb)).abs(),
            _ => 0.0,
        }
    };
    let most = |es: &Vec<usize>| es.iter().map(|e| current(*e)).fold(0.0, f64::max);
    let maps = net
        .grids
        .iter()
        .map(|g| LayerMap {
            layer: g.layer,
            origin: Point::new(g.x0, g.y0),
            cell_nm: net.cell,
            nx: g.nx,
            ny: g.ny,
            volts: g
                .node
                .iter()
                .map(|c| c.and_then(|c| volts[c as usize]))
                .collect(),
        })
        .collect();
    Ok(Solution {
        loads: load_nodes
            .iter()
            .map(|node| node.and_then(|node| volts[node as usize]))
            .collect(),
        strips: strip_edges.iter().map(most).collect(),
        barrels: barrel_edges
            .iter()
            .map(|es| es.iter().map(|e| current(e.0)).fold(0.0, f64::max))
            .collect(),
        maps,
        nodes: n,
        iterations,
        residual,
    })
}

/// A sparse matrix's rows, flat: row `i`'s columns and values are
/// `col[ptr[i]..ptr[i + 1]]`, ascending.
struct Csr {
    ptr: Vec<usize>,
    col: Vec<u32>,
    val: Vec<f64>,
}

impl Csr {
    fn of(rows: &[Vec<(usize, f64)>], keep: impl Fn(usize, usize) -> bool) -> Csr {
        let mut c = Csr {
            ptr: Vec::with_capacity(rows.len() + 1),
            col: Vec::new(),
            val: Vec::new(),
        };
        c.ptr.push(0);
        for (i, r) in rows.iter().enumerate() {
            for &(k, v) in r {
                if keep(i, k) {
                    c.col.push(k as u32);
                    c.val.push(v);
                }
            }
            c.ptr.push(c.col.len());
        }
        c
    }

    fn row(&self, i: usize) -> (&[u32], &[f64]) {
        let (a, b) = (self.ptr[i], self.ptr[i + 1]);
        (&self.col[a..b], &self.val[a..b])
    }

    /// `out = self · x`, each row's sum in column order.
    fn mul(&self, x: &[f64], out: &mut [f64]) {
        for (i, o) in out.iter_mut().enumerate() {
            let (c, v) = self.row(i);
            *o = c
                .iter()
                .zip(v)
                .fold(0.0, |s, (c, v)| s + v * x[*c as usize]);
        }
    }
}

fn dot(a: &[f64], c: &[f64]) -> f64 {
    a.iter().zip(c).fold(0.0, |s, (x, y)| s + x * y)
}

/// Conjugate gradient preconditioned by IC(0), every sum in index order.
fn pcg(
    rows: &[Vec<(usize, f64)>],
    b: &[f64],
    x0: Vec<f64>,
) -> Result<(Vec<f64>, usize, f64), PiError> {
    let m = b.len();
    if m == 0 {
        return Ok((Vec::new(), 0, 0.0));
    }
    let a = Csr::of(rows, |_, _| true);
    let l = ic0(rows);
    let bnorm = ryu_math::sqrt(dot(b, b));
    if bnorm == 0.0 {
        return Ok((vec![0.0; m], 0, 0.0));
    }
    let mut x = x0;
    let mut r = vec![0.0; m];
    a.mul(&x, &mut r);
    for (ri, bi) in r.iter_mut().zip(b) {
        *ri = bi - *ri;
    }
    if ryu_math::sqrt(dot(&r, &r)) / bnorm <= RESIDUAL {
        return Ok((x, 0, ryu_math::sqrt(dot(&r, &r)) / bnorm));
    }
    let mut z = vec![0.0; m];
    l.apply(&r, &mut z);
    let mut p = z.clone();
    let mut ap = vec![0.0; m];
    let mut rz = dot(&r, &z);
    for it in 1..=MAX_ITERATIONS {
        a.mul(&p, &mut ap);
        let alpha = rz / dot(&p, &ap);
        for i in 0..m {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        let res = ryu_math::sqrt(dot(&r, &r)) / bnorm;
        if res <= RESIDUAL {
            return Ok((x, it, res));
        }
        l.apply(&r, &mut z);
        let rz2 = dot(&r, &z);
        let beta = rz2 / rz;
        rz = rz2;
        for i in 0..m {
            p[i] = z[i] + beta * p[i];
        }
    }
    let res = ryu_math::sqrt(dot(&r, &r)) / bnorm;
    Err(PiError::Unconverged {
        iterations: MAX_ITERATIONS,
        residual: res,
    })
}

/// An incomplete Cholesky factor `L` with `A`'s lower pattern.
struct Ic0 {
    /// Row `i`'s entries left of the diagonal, columns ascending.
    lower: Csr,
    diag: Vec<f64>,
}

impl Ic0 {
    /// `out = (L·Lᵀ)⁻¹·r`.
    fn apply(&self, r: &[f64], out: &mut [f64]) {
        let m = r.len();
        for i in 0..m {
            let (c, v) = self.lower.row(i);
            let s = c
                .iter()
                .zip(v)
                .fold(r[i], |s, (c, v)| s - v * out[*c as usize]);
            out[i] = s / self.diag[i];
        }
        // Lᵀ·x = y: column sweeps from the bottom.
        for i in (0..m).rev() {
            out[i] /= self.diag[i];
            let xi = out[i];
            let (c, v) = self.lower.row(i);
            for (c, v) in c.iter().zip(v) {
                out[*c as usize] -= v * xi;
            }
        }
    }
}

fn ic0(rows: &[Vec<(usize, f64)>]) -> Ic0 {
    let m = rows.len();
    let mut lower = Csr::of(rows, |i, c| c < i);
    let mut diag = vec![0.0; m];
    for i in 0..m {
        let aii = rows[i].iter().find(|(c, _)| *c == i).map_or(0.0, |x| x.1);
        // L[i][j] = (A[i][j] − Σ_k L[i][k]·L[j][k]) / L[j][j], k < j, on
        // the pattern.
        let (start, end) = (lower.ptr[i], lower.ptr[i + 1]);
        for idx in start..end {
            let j = lower.col[idx] as usize;
            let mut s = lower.val[idx];
            let (mut a, mut b) = (start, lower.ptr[j]);
            let bend = lower.ptr[j + 1];
            while a < idx && b < bend {
                match lower.col[a].cmp(&lower.col[b]) {
                    std::cmp::Ordering::Less => a += 1,
                    std::cmp::Ordering::Greater => b += 1,
                    std::cmp::Ordering::Equal => {
                        s -= lower.val[a] * lower.val[b];
                        a += 1;
                        b += 1;
                    }
                }
            }
            lower.val[idx] = s / diag[j];
        }
        let s = lower.val[start..end].iter().fold(aii, |s, v| s - v * v);
        // A breakdown (not expected on an M-matrix) falls back to the
        // diagonal, which keeps the preconditioner positive.
        diag[i] = ryu_math::sqrt(if s > 0.0 { s } else { aii });
    }
    Ic0 { lower, diag }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poly::{Rings, merge_layer};
    use ryu_board::model::Polarity;

    const MM: i64 = 1_000_000;
    /// 35 µm of copper at 1.72e-8 Ω·m: the conductance per square.
    const G: f64 = 35e-6 / 1.72e-8;

    fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Polygons {
        let r = Rings {
            rings: vec![vec![
                Point::new(x0, y0),
                Point::new(x1, y0),
                Point::new(x1, y1),
                Point::new(x0, y1),
            ]],
            bound: 0,
        };
        merge_layer(&[(Polarity::Positive, r)], &[])
    }

    fn problem() -> Problem {
        Problem {
            sheets: Vec::new(),
            strips: Vec::new(),
            barrels: Vec::new(),
            sources: Vec::new(),
            loads: Vec::new(),
            cell_nm: 100_000,
            reach_nm: 200_000,
            max_nodes: 1_000_000,
        }
    }

    /// [`super::row`] against each centre judged by each edge's side.
    #[test]
    fn a_row_holds_what_each_centres_winding_says() {
        fn plain(edges: &[(Point, Point)], y: i64, x0: i64, h: i64, nx: usize) -> Vec<bool> {
            let crossing: Vec<&(Point, Point)> = edges
                .iter()
                .filter(|(a, b)| (a.y <= y) != (b.y <= y))
                .collect();
            (0..nx)
                .map(|i| {
                    let x = x0 + i as i64 * h;
                    let mut w = 0i32;
                    for (a, b) in &crossing {
                        // The crossing lies right of x when the point is left of
                        // an upward edge (right of a downward one).
                        let cross = i128::from(b.x - a.x) * i128::from(y - a.y)
                            - i128::from(b.y - a.y) * i128::from(x - a.x);
                        if b.y > a.y && cross > 0 {
                            w += 1;
                        } else if b.y < a.y && cross < 0 {
                            w -= 1;
                        }
                    }
                    w != 0
                })
                .collect()
        }
        let mut s = 7u64;
        let mut draw = |n: i64| {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (s >> 33) as i64 % n
        };
        for _ in 0..4000 {
            let pts: Vec<Point> = (0..3 + draw(6))
                .map(|_| Point::new(draw(25) - 12, draw(25) - 12))
                .collect();
            let edges: Vec<_> = (0..pts.len())
                .map(|k| (pts[k], pts[(k + 1) % pts.len()]))
                .collect();
            let (y, x0, h) = (draw(27) - 13, draw(30) - 20, 1 + draw(4));
            assert_eq!(
                row(&edges, y, x0, h, 20),
                plain(&edges, y, x0, h, 20),
                "{edges:?} {y} {x0} {h}"
            );
        }
    }

    #[test]
    fn a_track_drops_its_resistance_times_its_current() {
        // 20 mm of 0.5 mm track: 40 squares, R = 40/G.
        let mut p = problem();
        p.strips.push(Strip {
            layer: 0,
            path: vec![
                Point::new(0, 0),
                Point::new(10 * MM, 0),
                Point::new(20 * MM, 0),
            ],
            width_nm: MM / 2,
            g_square: G,
        });
        p.sources.push((
            Tap {
                at: Point::new(0, 0),
                layer: 0,
            },
            3.3,
        ));
        p.loads.push((
            Tap {
                at: Point::new(20 * MM, 0),
                layer: 0,
            },
            2.0,
        ));
        let s = solve(&p).unwrap();
        let want = 3.3 - 2.0 * 40.0 / G;
        assert!(
            (s.loads[0].unwrap() - want).abs() < 1e-12,
            "{:?} {want}",
            s.loads
        );
        assert!((s.strips[0] - 2.0).abs() < 1e-12);
    }

    #[test]
    fn a_via_joins_two_layers_in_series() {
        let mut p = problem();
        for l in [0, 1] {
            p.strips.push(Strip {
                layer: l,
                path: vec![Point::new(0, 0), Point::new(10 * MM, 0)],
                width_nm: MM,
                g_square: G,
            });
        }
        p.barrels.push(Barrel {
            at: Point::new(10 * MM, 0),
            layers: vec![0, 1],
            g: vec![1000.0],
        });
        p.sources.push((
            Tap {
                at: Point::new(0, 0),
                layer: 0,
            },
            1.0,
        ));
        p.loads.push((
            Tap {
                at: Point::new(0, 0),
                layer: 1,
            },
            1.0,
        ));
        let s = solve(&p).unwrap();
        let r = 10.0 / G * 2.0 + 1.0 / 1000.0;
        assert!((s.loads[0].unwrap() - (1.0 - r)).abs() < 1e-12);
        assert!((s.barrels[0] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_pour_drops_about_its_squares_and_refines_toward_it() {
        // A 10 mm by 2 mm sheet fed and drawn through 2 mm wide tracks at
        // its ends: about 5 squares between them, plus spreading.
        let at = |cell: i64| {
            let mut p = problem();
            p.cell_nm = cell;
            p.sheets.push(Sheet {
                layer: 0,
                copper: rect(0, 0, 10 * MM, 2 * MM),
                g_square: G,
                origin: None,
            });
            for (a, b) in [(-MM, MM / 10), (10 * MM + MM, 10 * MM - MM / 10)] {
                p.strips.push(Strip {
                    layer: 0,
                    path: vec![Point::new(a, MM), Point::new(b, MM)],
                    width_nm: 2 * MM,
                    g_square: G,
                });
            }
            p.sources.push((
                Tap {
                    at: Point::new(-MM, MM),
                    layer: 0,
                },
                1.0,
            ));
            p.loads.push((
                Tap {
                    at: Point::new(11 * MM, MM),
                    layer: 0,
                },
                10.0,
            ));
            solve(&p).unwrap().loads[0].unwrap()
        };
        let (coarse, fine) = (at(200_000), at(100_000));
        let ideal = 1.0 - 10.0 * (5.0 + 0.5 + 0.5) / G;
        assert!((fine - ideal).abs() < 0.2 * (1.0 - ideal), "{fine} {ideal}");
        assert!(
            (fine - coarse).abs() < 0.1 * (1.0 - ideal),
            "{coarse} {fine}"
        );
    }

    #[test]
    fn distances_run_along_tracks_pours_and_barrels() {
        let mut p = problem();
        p.strips.push(Strip {
            layer: 0,
            path: vec![
                Point::new(0, 0),
                Point::new(3 * MM, 0),
                Point::new(3 * MM, 4 * MM),
            ],
            width_nm: MM / 4,
            g_square: G,
        });
        let a = Tap {
            at: Point::new(0, 0),
            layer: 0,
        };
        let b = Tap {
            at: Point::new(3 * MM, 4 * MM),
            layer: 0,
        };
        assert_eq!(distance(&p, a, &[b], &[]), Some(7.0 * MM as f64));
        // No way: the copper goes on past the most asked, or ends, and then
        // over what box.
        let paths = Paths::new(&p, &[]).unwrap();
        assert_eq!(paths.search(a, &[b], 7.0 * MM as f64), Found::Way(7e6));
        assert_eq!(paths.search(a, &[b], 2.9e6), Found::Past);
        let none = Tap {
            at: Point::new(20 * MM, 0),
            layer: 0,
        };
        let all = Rect::new(Point::new(0, 0), Point::new(3 * MM, 4 * MM));
        assert_eq!(
            paths.search(a, &[none], f64::INFINITY),
            Found::Ends(Some(all))
        );
        assert_eq!(paths.search(none, &[a], f64::INFINITY), Found::Ends(None));
        // Across a pour's cells, diagonals included: about the straight
        // line, never under it.
        let mut q = problem();
        q.sheets.push(Sheet {
            layer: 0,
            copper: rect(0, 0, 10 * MM, 10 * MM),
            g_square: G,
            origin: None,
        });
        let d = distance(
            &q,
            Tap {
                at: Point::new(MM / 2, MM / 2),
                layer: 0,
            },
            &[Tap {
                at: Point::new(9 * MM + MM / 2, 6 * MM + MM / 2),
                layer: 0,
            }],
            &[],
        )
        .unwrap();
        let straight = ryu_math::sqrt(81.0 + 36.0) * MM as f64;
        assert!(d >= straight && d < 1.1 * straight, "{d} {straight}");
        // Through a barrel: its span's length.
        let mut r = problem();
        for l in [0, 1] {
            r.strips.push(Strip {
                layer: l,
                path: vec![Point::new(0, 0), Point::new(MM, 0)],
                width_nm: MM / 4,
                g_square: G,
            });
        }
        r.barrels.push(Barrel {
            at: Point::new(MM, 0),
            layers: vec![0, 1],
            g: vec![1.0],
        });
        let d = distance(
            &r,
            Tap {
                at: Point::new(0, 0),
                layer: 0,
            },
            &[Tap {
                at: Point::new(0, 0),
                layer: 1,
            }],
            &[vec![1_500_000.0]],
        );
        assert_eq!(d, Some(3.5 * MM as f64));
        assert_eq!(
            distance(
                &r,
                a,
                &[Tap {
                    at: Point::new(50 * MM, 0),
                    layer: 0
                }],
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_load_no_source_reaches_has_no_voltage() {
        let mut p = problem();
        p.strips.push(Strip {
            layer: 0,
            path: vec![Point::new(0, 0), Point::new(MM, 0)],
            width_nm: MM,
            g_square: G,
        });
        p.strips.push(Strip {
            layer: 0,
            path: vec![Point::new(5 * MM, 0), Point::new(6 * MM, 0)],
            width_nm: MM,
            g_square: G,
        });
        p.sources.push((
            Tap {
                at: Point::new(0, 0),
                layer: 0,
            },
            1.0,
        ));
        p.loads.push((
            Tap {
                at: Point::new(MM, 0),
                layer: 0,
            },
            1.0,
        ));
        p.loads.push((
            Tap {
                at: Point::new(6 * MM, 0),
                layer: 0,
            },
            1.0,
        ));
        let s = solve(&p).unwrap();
        assert!(s.loads[0].is_some() && s.loads[1].is_none());
        let mut q = problem();
        q.loads.push((
            Tap {
                at: Point::new(0, 0),
                layer: 0,
            },
            1.0,
        ));
        assert_eq!(solve(&q).unwrap_err(), PiError::NoSource);
    }

    #[test]
    fn random_ladders_agree_with_their_series_and_parallel_sums() {
        // Two parallel strips of seeded widths between a source and a load,
        // the second through two rungs: their conductances add.
        let mut x = 5u64;
        let mut next = || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) as i64
        };
        for _ in 0..20 {
            let (w1, w2) = (100_000 + next() % 900_000, 100_000 + next() % 900_000);
            let l = MM + next() % (9 * MM);
            let mut p = problem();
            for (w, y) in [(w1, 0), (w2, 5 * MM)] {
                p.strips.push(Strip {
                    layer: 0,
                    path: vec![Point::new(0, y), Point::new(l, y)],
                    width_nm: w,
                    g_square: G,
                });
            }
            for (a, b) in [(0, 0), (l, l)] {
                p.strips.push(Strip {
                    layer: 0,
                    path: vec![Point::new(a, 0), Point::new(b, 5 * MM)],
                    width_nm: 1,
                    g_square: 1e12,
                });
            }
            p.sources.push((
                Tap {
                    at: Point::new(0, 0),
                    layer: 0,
                },
                1.0,
            ));
            p.loads.push((
                Tap {
                    at: Point::new(l, 0),
                    layer: 0,
                },
                1.0,
            ));
            let s = solve(&p).unwrap();
            // The second branch has its two rungs in series.
            let rung = 5.0 * MM as f64 / 1e12;
            let g2 = 1.0 / (l as f64 / (G * w2 as f64) + 2.0 * rung);
            let g = G * w1 as f64 / l as f64 + g2;
            assert!(
                (s.loads[0].unwrap() - (1.0 - 1.0 / g)).abs() < 1e-9,
                "{:?}",
                s.loads
            );
        }
    }
}
