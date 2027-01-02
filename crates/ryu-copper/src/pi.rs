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
//! - **Touches** (#2915): copper joins wherever it touches, not at ends
//!   alone. A strip's segment is cut where it enters and leaves a sheet,
//!   where another strip crosses or touches it, and where a barrel's land
//!   does; what overlaps off the centrelines is joined by the squares
//!   between them. A touch is left out where the copper already goes round
//!   by no more than twice its gap and two cells ([`touches`]).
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
    /// Its land's diameter, or its plated hole's where its land is a
    /// sheet's (a pad): what it touches on each of its layers is joined,
    /// and nothing farther.
    pub land_nm: i64,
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
    /// How far a tap may reach for a node.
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
    /// The most current through each strip at a point, A: along a segment,
    /// or across it from one thing it touches to another.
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
    /// How often the copper's rings wind round each cell's centre.
    wound: Vec<i32>,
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

impl Grid {
    fn centre(&self, h: i64, i: usize, j: usize) -> Point {
        let at = |o: i64, k: usize| o + k as i64 * h + h / 2;
        Point::new(at(self.x0, i), at(self.y0, j))
    }

    /// The copper cells whose centres lie within `most` of line `c`, in
    /// pieces: cells side by side or corner to corner. Each by its index.
    fn pieces(&self, h: i64, c: &Capsule, most: i64) -> Vec<Vec<usize>> {
        let span = |a: i64, b: i64, o: i64, n: usize| {
            let lo = (a.min(b) - most - o).div_euclid(h).clamp(0, n as i64) as usize;
            let hi = ((a.max(b) + most - o).div_euclid(h) + 1).clamp(0, n as i64) as usize;
            lo..hi.max(lo)
        };
        let (across, up) = (
            span(c.a.x, c.b.x, self.x0, self.nx),
            span(c.a.y, c.b.y, self.y0, self.ny),
        );
        let (w, tall) = (across.len(), up.len());
        let near = i128::from(most) * i128::from(most);
        let mut open: Vec<bool> = up
            .clone()
            .flat_map(|j| across.clone().map(move |i| (i, j)))
            .map(|(i, j)| {
                let p = self.centre(h, i, j);
                self.node[j * self.nx + i].is_some() && apart2(p, c.nearest(p)) <= near
            })
            .collect();
        let mut out = Vec::new();
        for k in 0..open.len() {
            if !std::mem::take(&mut open[k]) {
                continue;
            }
            let (mut piece, mut next) = (Vec::new(), vec![k]);
            while let Some(k) = next.pop() {
                let (i, j) = (k % w, k / w);
                piece.push((up.start + j) * self.nx + across.start + i);
                for jj in j.saturating_sub(1)..(j + 2).min(tall) {
                    for ii in i.saturating_sub(1)..(i + 2).min(w) {
                        if std::mem::take(&mut open[jj * w + ii]) {
                            next.push(jj * w + ii);
                        }
                    }
                }
            }
            piece.sort_unstable();
            out.push(piece);
        }
        out
    }
}

impl Net {
    /// The node at `p` on `layer`: its cell's, else the one there, made
    /// when there is none.
    fn at(&mut self, layer: usize, p: Point) -> u32 {
        if let Some(n) = self.cell_of(layer, p) {
            return n;
        }
        if let Some(n) = self.vertex.get(&(layer, p.x, p.y)) {
            return *n;
        }
        let n = self.add(layer, p);
        self.vertex.insert((layer, p.x, p.y), n);
        n
    }

    /// Grid node `n`'s cell in its grid `g`, as its centre says.
    fn cell_in(&self, g: &Grid, n: u32) -> usize {
        let c = self.nodes[n as usize].1;
        let at = |p: i64, o: i64| ((p - o) / self.cell) as usize;
        at(c.y, g.y0) * g.nx + at(c.x, g.x0)
    }

    /// Each grid node's cell in its grid.
    fn cells(&self) -> Vec<u32> {
        let copper = |g: &Grid| {
            let on = g.node.iter().enumerate().filter(|(_, n)| n.is_some());
            on.map(|(k, _)| k as u32).collect::<Vec<_>>()
        };
        self.grids.iter().flat_map(copper).collect()
    }

    /// Each copper cell beside grid node `u`, diagonals too, and how far:
    /// `cell` is [`Net::cells`].
    fn beside(&self, cell: &[u32], u: u32, each: &mut impl FnMut(u32, f64)) {
        if let Some(&k) = cell.get(u as usize) {
            let g = &self.grids[self.grids.partition_point(|g| g.first <= u) - 1];
            let (i, j) = (k as usize % g.nx, k as usize / g.nx);
            let h = self.cell as f64;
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
    }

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

    /// The node at `p` itself on `layer`: its cell's, else the one there.
    fn on(&self, layer: usize, p: Point) -> Option<u32> {
        self.cell_of(layer, p)
            .or_else(|| self.vertex.get(&(layer, p.x, p.y)).copied())
    }

    /// The node at `p` on `layer`: its cell's, the strip vertex there,
    /// else the nearest node within `reach` (ties by index).
    fn find(&self, layer: usize, p: Point, reach: i64) -> Option<u32> {
        if let Some(n) = self.on(layer, p) {
            return Some(n);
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

/// How often the rings' `edges` wind round each of a row's `nx` cell
/// centres (`x0 + i·h`, at `y`), exactly; copper where not 0: each edge crossing the
/// row (half-open in y) winds round the centres left of where it crosses,
/// counted by integer division.
fn row(edges: &[(Point, Point)], y: i64, x0: i64, h: i64, nx: usize) -> Vec<i32> {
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
            w
        })
        .collect()
}

/// A barrel's spans from layer index `a` to `b` (`b > a`).
fn b_spans(g: &[f64], a: usize, b: usize) -> &[f64] {
    &g[a.min(g.len())..b.min(g.len())]
}

/// Each barrel's edges: the edge, and the spans `from..to` it stands for.
type BarrelEdges = Vec<Vec<(usize, usize, usize)>>;

/// The network a problem makes: its nodes and edges, and each strip's
/// and barrel's edges, and its touches: the nodes each joins, and how far
/// apart they are. Those that carry current are among the net's edges.
/// Links that join nodes: their ends, and how long each is.
type Links = Vec<(u32, u32, f64)>;
/// Links that carry current: each one's edge, and the strips it is copper
/// of.
type Carried = Vec<(usize, [Option<usize>; 2])>;

struct Built {
    net: Net,
    strips: Vec<Vec<usize>>,
    barrels: BarrelEdges,
    links: Links,
    carry: Carried,
}

/// `carry`: whether its edges are to carry current, or it is for lengths
/// alone.
fn build(p: &Problem, carry: bool) -> Result<Built, PiError> {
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
        let rows: Vec<Vec<i32>> = on
            .par_iter()
            .enumerate()
            .map(|(j, edges)| row(edges, y0 + j as i64 * h, at.x + h / 2, h, nx))
            .collect();
        let mut node = vec![None; nx * ny];
        let first = net.nodes.len() as u32;
        for (j, row) in rows.iter().enumerate() {
            for (i, wound) in row.iter().enumerate() {
                if *wound != 0 {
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
            wound: rows.concat(),
        });
    }
    let (cuts, links) = touches(p, &net);
    let mut strip_edges = vec![Vec::new(); p.strips.len()];
    for (k, st) in p.strips.iter().enumerate() {
        let mut prev: Option<(u32, Point)> = None;
        let mut step = |net: &mut Net, v: Point| {
            let n = net.at(st.layer, v);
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
        };
        for (i, &v) in st.path.iter().enumerate() {
            if i > 0 {
                for c in cuts.get(&(k, i - 1)).into_iter().flatten() {
                    step(&mut net, *c);
                }
            }
            step(&mut net, v);
        }
        if net.nodes.len() > p.max_nodes {
            return Err(PiError::CapExceeded {
                nodes: net.nodes.len(),
                limit: p.max_nodes,
            });
        }
    }
    let (links, carry) = join(&mut net, &strip_edges, links, carry);
    let mut barrel_edges = vec![Vec::new(); p.barrels.len()];
    for (k, bar) in p.barrels.iter().enumerate() {
        let ends: Vec<Option<u32>> = bar.layers.iter().map(|l| net.on(*l, bar.at)).collect();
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
    Ok(Built {
        net,
        strips: strip_edges,
        barrels: barrel_edges,
        links,
        carry,
    })
}

/// The touches' nodes, and the edges of those that carry current when
/// `carry`. A strip's own copper reaches what it touches, so a touch beside
/// another join would count it twice (a neck over a gap would carry half
/// its current): nearest first, one carries only when the copper joined so
/// far goes round by more than [`Touch::round`]. A way's length takes every
/// touch.
fn join(
    net: &mut Net,
    strips: &[Vec<usize>],
    mut links: Vec<Touch>,
    carry: bool,
) -> (Links, Carried) {
    // Whichever way round a strip or a pair came, the same order.
    for l in &mut links {
        if (l.b.x, l.b.y) < (l.a.x, l.a.y) {
            std::mem::swap(&mut l.a, &mut l.b);
        }
    }
    links.sort_by_key(|l| (apart2(l.a, l.b), l.layer, l.a.x, l.a.y, l.b.x, l.b.y));
    let mut ways: BTreeMap<u32, Vec<(u32, f64)>> = BTreeMap::new();
    let both = |ways: &mut BTreeMap<u32, Vec<(u32, f64)>>, a: u32, b: u32, d: f64| {
        ways.entry(a).or_default().push((b, d));
        ways.entry(b).or_default().push((a, d));
    };
    let mut cell = Vec::new();
    if carry && !links.is_empty() {
        cell = net.cells();
        for e in strips.iter().flatten() {
            let (a, b, _) = net.edges[*e];
            let d = len(net.nodes[a as usize].1, net.nodes[b as usize].1);
            both(&mut ways, a, b, d);
        }
    }
    let (mut out, mut carried) = (Vec::new(), Vec::new());
    let mut joined = std::collections::BTreeSet::new();
    for l in &links {
        let (a, b) = (net.at(l.layer, l.a), net.at(l.layer, l.b));
        if a == b || !joined.insert((a.min(b), a.max(b))) {
            continue;
        }
        let d = len(l.a, l.b).max(1.0);
        out.push((a, b, d));
        let to = net.nodes[b as usize].1;
        let ahead = |n: u32| len(net.nodes[n as usize].1, to);
        if carry && !meet(net, &cell, &ways, &[(a, 0.0)], &[(b, 0.0)], l.round, ahead) {
            both(&mut ways, a, b, d);
            carried.push((net.edges.len(), l.of));
            net.edges.push((a, b, l.g_square * l.width_nm as f64 / d));
        }
    }
    (out, carried)
}

/// A touch off the centrelines: the two points it joins on a layer, and
/// the copper between them.
struct Touch {
    layer: usize,
    a: Point,
    b: Point,
    g_square: f64,
    width_nm: i64,
    /// The strips whose copper it is.
    of: [Option<usize>; 2],
    /// How far round the copper may already go for it to carry nothing.
    round: f64,
}

/// A strip's segment, or a barrel's land (a segment of no length), for
/// what it touches.
struct Capsule {
    layer: usize,
    a: Point,
    b: Point,
    width_nm: i64,
    g_square: Option<f64>,
    /// The strip and its segment; a land has none.
    strip: Option<(usize, usize)>,
}

impl Capsule {
    /// A bare line.
    fn line(a: Point, b: Point) -> Capsule {
        Capsule {
            layer: 0,
            a,
            b,
            width_nm: 0,
            g_square: None,
            strip: None,
        }
    }

    /// The nearest point on it to `p`, to the nanometre.
    fn nearest(&self, p: Point) -> Point {
        let (dx, dy) = (
            i128::from(self.b.x - self.a.x),
            i128::from(self.b.y - self.a.y),
        );
        let l2 = dx * dx + dy * dy;
        let along = i128::from(p.x - self.a.x) * dx + i128::from(p.y - self.a.y) * dy;
        if along <= 0 || l2 == 0 {
            return self.a;
        }
        if along >= l2 {
            return self.b;
        }
        self.part(along, l2)
    }

    /// The point `n / d` of the way along it, rounded.
    fn part(&self, n: i128, d: i128) -> Point {
        let at = |a: i64, b: i64| a + ((2 * i128::from(b - a) * n + d).div_euclid(2 * d)) as i64;
        Point::new(at(self.a.x, self.b.x), at(self.a.y, self.b.y))
    }

    /// Where its centreline crosses `o`'s, when it does inside both.
    fn crosses(&self, o: &Capsule) -> Option<Point> {
        let side = |a: Point, b: Point, p: Point| {
            i128::from(b.x - a.x) * i128::from(p.y - a.y)
                - i128::from(b.y - a.y) * i128::from(p.x - a.x)
        };
        let (c, d) = (side(o.a, o.b, self.a), side(o.a, o.b, self.b));
        let (e, f) = (side(self.a, self.b, o.a), side(self.a, self.b, o.b));
        let across = |x: i128, y: i128| (x < 0 && y > 0) || (x > 0 && y < 0);
        (across(c, d) && across(e, f)).then(|| self.part(c.abs(), (c - d).abs()))
    }
}

/// Whether copper that winds `wound` times round `p` goes on all the way
/// from `p` to `q`: no edge between leaves it winding none. An edge
/// through `q` isn't crossed; `p` on an edge is the side [`row`] takes it.
fn goes_on(p: Point, q: Point, wound: i32, edges: &[Capsule]) -> bool {
    let side = |a: Point, b: Point, p: Point| {
        i128::from(b.x - a.x) * i128::from(p.y - a.y)
            - i128::from(b.y - a.y) * i128::from(p.x - a.x)
    };
    // Each crossing: how far along (`from / (from - to)`), and its turn.
    let mut crossed: Vec<(i128, i128, i32)> = Vec::new();
    for e in edges {
        if (side(p, q, e.a) >= 0) == (side(p, q, e.b) >= 0) {
            continue;
        }
        let (from, to) = (side(e.a, e.b, p), side(e.a, e.b, q));
        // On the edge: `row` takes a centre a hair right, then up.
        let left = match from {
            0 if e.a.y != e.b.y => e.b.y < e.a.y,
            0 => e.b.x > e.a.x,
            _ => from > 0,
        };
        // Rings wind round what lies on their edges' left.
        if to != 0 && left != (to > 0) {
            let all = (from - to).abs();
            crossed.push((from.abs(), all, if left { -1 } else { 1 }));
        }
    }
    crossed.sort_by(|a, b| (a.0 * b.1).cmp(&(b.0 * a.1)));
    let mut wound = wound;
    for (k, c) in crossed.iter().enumerate() {
        wound += c.2;
        let with = crossed.get(k + 1).is_some_and(|n| n.0 * c.1 == c.0 * n.1);
        if wound == 0 && !with {
            return false;
        }
    }
    true
}

/// The square of the distance from `a` to `b`.
fn apart2(a: Point, b: Point) -> i128 {
    let (dx, dy) = (i128::from(b.x - a.x), i128::from(b.y - a.y));
    dx * dx + dy * dy
}

/// The copper as it joins at its ends alone, asked whether a touch's two
/// sides already meet close by.
struct Plain<'a> {
    net: &'a Net,
    /// Each grid node's cell in its grid.
    cell: Vec<u32>,
    /// Strip vertices off the sheets, numbered after the grids' nodes.
    vertex: BTreeMap<(usize, i64, i64), u32>,
    ways: BTreeMap<u32, Vec<(u32, f64)>>,
}

impl<'a> Plain<'a> {
    fn new(p: &Problem, net: &'a Net) -> Plain<'a> {
        let mut plain = Plain {
            net,
            cell: net.cells(),
            vertex: BTreeMap::new(),
            ways: BTreeMap::new(),
        };
        let mut next = net.nodes.len() as u32;
        for st in &p.strips {
            let mut prev: Option<(u32, Point)> = None;
            for &v in &st.path {
                let n = net.cell_of(st.layer, v).unwrap_or_else(|| {
                    *plain.vertex.entry((st.layer, v.x, v.y)).or_insert_with(|| {
                        next += 1;
                        next - 1
                    })
                });
                if let Some((a, pa)) = prev
                    && a != n
                {
                    let l = len(pa, v);
                    plain.ways.entry(a).or_default().push((n, l));
                    plain.ways.entry(n).or_default().push((a, l));
                }
                prev = Some((n, v));
            }
        }
        plain
    }

    fn node(&self, layer: usize, p: Point) -> Option<u32> {
        self.net
            .cell_of(layer, p)
            .or_else(|| self.vertex.get(&(layer, p.x, p.y)).copied())
    }

    /// The nodes a point of `c` is on or between, and how far each is.
    fn ends(&self, c: &Capsule, p: Point) -> Vec<(u32, f64)> {
        let mut out: Vec<(u32, f64)> = [c.a, c.b]
            .into_iter()
            .filter_map(|e| Some((self.node(c.layer, e)?, len(p, e))))
            .collect();
        out.dedup();
        out
    }

    /// Whether a way no longer than `most` joins any of `from` to any of
    /// `to`.
    fn meet(&self, from: &[(u32, f64)], to: &[(u32, f64)], most: f64) -> bool {
        meet(self.net, &self.cell, &self.ways, from, to, most, |_| 0.0)
    }
}

/// Whether a way no longer than `most` joins any of `from` to any of `to`,
/// through the grids' cells and `ways`; `ahead` is a length each node can't
/// be nearer to them than.
fn meet(
    net: &Net,
    cell: &[u32],
    ways: &BTreeMap<u32, Vec<(u32, f64)>>,
    from: &[(u32, f64)],
    to: &[(u32, f64)],
    most: f64,
    ahead: impl Fn(u32) -> f64,
) -> bool {
    let mut dist: BTreeMap<u32, f64> = BTreeMap::new();
    let mut heap = std::collections::BinaryHeap::new();
    for &(n, d) in from.iter().filter(|x| x.1 + ahead(x.0) <= most) {
        if dist.get(&n).is_none_or(|x| d < *x) {
            dist.insert(n, d);
            heap.push(std::cmp::Reverse((Ordered(d + ahead(n)), Ordered(d), n)));
        }
    }
    while let Some(std::cmp::Reverse((_, Ordered(d), u))) = heap.pop() {
        if dist[&u] < d {
            continue;
        }
        if to.iter().any(|(n, e)| *n == u && d + e <= most) {
            return true;
        }
        let mut each = |v: u32, w: f64| {
            let nd = d + w;
            let whole = nd + ahead(v);
            if whole <= most && dist.get(&v).is_none_or(|x| nd < *x) {
                dist.insert(v, nd);
                heap.push(std::cmp::Reverse((Ordered(whole), Ordered(nd), v)));
            }
        };
        net.beside(cell, u, &mut each);
        for &(v, w) in ways.get(&u).into_iter().flatten() {
            each(v, w);
        }
    }
    false
}

/// The edges of the copper on `c`'s layer whose boxes come within `most`
/// of its own.
fn edges_by(p: &Problem, c: &Capsule, most: i64) -> Vec<Capsule> {
    let over =
        |a: i64, b: i64, c: i64, d: i64| a.min(b) <= c.max(d) + most && c.min(d) <= a.max(b) + most;
    p.sheets
        .iter()
        .filter(|s| s.layer == c.layer)
        .flat_map(|s| &s.copper.polygons)
        .flat_map(|q| q.rings())
        .flat_map(|r| (0..r.len()).map(move |k| (r[k], r[(k + 1) % r.len()])))
        .filter(|(a, b)| over(a.x, b.x, c.a.x, c.b.x) && over(a.y, b.y, c.a.y, c.b.y))
        .map(|(a, b)| Capsule::line(a, b))
        .collect()
}

/// Where a strip or land meets a piece of copper: the point on it, the
/// copper's, and whether they are the same.
type Sample = (Point, Point, bool);

/// The nearest of `piece`'s cells that `line`, `half` wide each side,
/// touches, and the point of the line nearest it: the copper goes on from
/// the cell's centre to under the line, straight to it or to a corner.
fn under(
    g: &Grid,
    h: i64,
    line: &Capsule,
    half: i64,
    piece: &[usize],
    edges: &[Capsule],
) -> Option<(Point, Point)> {
    let mut cells: Vec<(i128, usize, Point, Point)> = piece
        .iter()
        .map(|&k| {
            let c = g.centre(h, k % g.nx, k / g.nx);
            let x = line.nearest(c);
            (apart2(c, x), k, x, c)
        })
        .collect();
    cells.sort_unstable_by_key(|c| (c.0, c.1));
    let over = i128::from(half) * i128::from(half);
    let straight = cells.iter().find(|&&(d, k, x, c)| {
        let all = len(x, c).ceil() as i128;
        let at = || Capsule::line(x, c).part(i128::from(half).min(all), all.max(1));
        d <= over || goes_on(c, at(), g.wound[k], edges)
    });
    if let Some(&(_, _, x, c)) = straight {
        return Some((x, c));
    }
    // A corner under the line is off the way straight to it: to each
    // edge's own nearest point, two nanometres short.
    edges.iter().find_map(|e| {
        let near = [line.a, line.b].map(|p| e.nearest(p));
        let (x, to) = [e.a, e.b, near[0], near[1]]
            .into_iter()
            .map(|q| (line.nearest(q), q))
            .min_by_key(|(x, q)| apart2(*x, *q))?;
        if apart2(x, to) > over {
            return None;
        }
        let sees = |&&(_, k, _, c): &&(i128, usize, Point, Point)| {
            let all = len(to, c).ceil() as i128;
            goes_on(
                c,
                Capsule::line(to, c).part(2.min(all), all.max(1)),
                g.wound[k],
                edges,
            )
        };
        let c = cells.iter().find(sees)?.3;
        Some((line.nearest(c), c))
    })
}

/// Where each strip's segment is cut, in order along it, by strip and
/// segment.
type Cuts = BTreeMap<(usize, usize), Vec<Point>>;

/// Where the problem's strips and barrels' lands touch each other and the
/// sheets (`net` holds the sheets' cells alone). Two strips touch where
/// their centrelines come within half their widths, a strip and a sheet
/// where the sheet's copper goes on from a cell's centre to under the
/// strip, looked for a cell at a time along it and for each separate piece
/// of copper there. A touch is kept only where the
/// copper joined at its ends goes round by more than twice the touch's gap
/// and two cells, so tracks end to end stay as they are.
fn touches(p: &Problem, net: &Net) -> (Cuts, Vec<Touch>) {
    let h = net.cell as f64;
    let plain = Plain::new(p, net);
    let mut all: Vec<Capsule> = Vec::new();
    for (k, st) in p.strips.iter().enumerate() {
        for (i, w) in st.path.windows(2).enumerate() {
            all.push(Capsule {
                layer: st.layer,
                a: w[0],
                b: w[1],
                width_nm: st.width_nm,
                g_square: Some(st.g_square),
                strip: Some((k, i)),
            });
        }
    }
    for b in p.barrels.iter().filter(|b| b.land_nm > 0) {
        for &layer in &b.layers {
            all.push(Capsule {
                layer,
                a: b.at,
                b: b.at,
                width_nm: b.land_nm,
                g_square: None,
                strip: None,
            });
        }
    }
    let least = |c: &Capsule| c.a.x.min(c.b.x) - c.width_nm / 2;
    all.sort_by_key(|c| (c.layer, least(c)));
    let mut cuts: Cuts = BTreeMap::new();
    let mut links: Vec<Touch> = Vec::new();
    let mut cut = |c: &Capsule, at: Point| {
        if let Some(s) = c.strip
            && at != c.a
            && at != c.b
        {
            cuts.entry(s).or_default().push(at);
        }
    };
    // Strips and lands against each other.
    for (i, c) in all.iter().enumerate() {
        let most = c.a.x.max(c.b.x) + c.width_nm / 2;
        let (y0, y1) = (c.a.y.min(c.b.y), c.a.y.max(c.b.y));
        for o in all[i + 1..]
            .iter()
            .take_while(|o| o.layer == c.layer && least(o) <= most + 1)
        {
            let wide = c.width_nm + o.width_nm;
            if o.a.y.min(o.b.y) - y1 > wide / 2 + 1 || y0 - o.a.y.max(o.b.y) > wide / 2 + 1 {
                continue;
            }
            // A strip against itself is its own path.
            if c.strip.is_some() && c.strip.map(|s| s.0) == o.strip.map(|s| s.0) {
                continue;
            }
            let mut at: Vec<(Point, Point)> = match c.crosses(o) {
                Some(x) => vec![(x, x)],
                None => vec![
                    (c.a, o.nearest(c.a)),
                    (c.b, o.nearest(c.b)),
                    (c.nearest(o.a), o.a),
                    (c.nearest(o.b), o.b),
                ],
            };
            at.retain(|(x, y)| 4 * apart2(*x, *y) <= i128::from(wide) * i128::from(wide));
            at.sort_by_key(|(x, y)| (x.x, x.y, y.x, y.y));
            at.dedup();
            for (x, y) in at {
                let on = |c: &Capsule, x: Point| {
                    let mut e = plain.ends(c, x);
                    e.extend(net.cell_of(c.layer, x).map(|n| (n, 0.0)));
                    e
                };
                let gap = len(x, y);
                if plain.meet(&on(c, x), &on(o, y), 2.0 * gap + 2.0 * h) {
                    continue;
                }
                cut(c, x);
                cut(o, y);
                let g = c.g_square.or(o.g_square).or_else(|| {
                    let s = p.sheets.iter().map(|s| s.g_square);
                    s.chain(p.strips.iter().map(|s| s.g_square)).next()
                });
                if let Some(g_square) = g
                    && x != y
                {
                    links.push(Touch {
                        layer: c.layer,
                        a: x,
                        b: y,
                        g_square,
                        width_nm: c.width_nm.min(o.width_nm),
                        of: [c.strip.map(|s| s.0), o.strip.map(|s| s.0)],
                        round: (c.width_nm + o.width_nm) as f64 + 2.0 * h,
                    });
                }
            }
        }
    }
    // And against the sheets, each piece of copper by itself.
    for c in &all {
        let Some(g) = net.grids.iter().find(|g| g.layer == c.layer) else {
            continue;
        };
        let steps = ((len(c.a, c.b) / h) as i128 + 1).max(1);
        let half = c.width_nm / 2;
        // A corner's nearest cell centre is within a cell across and up.
        let reach = half + net.cell + net.cell / 2;
        // The sheets' edges by it, looked up when a cell is near.
        let mut near: Option<Vec<Capsule>> = None;
        // The pieces of copper under it here: each one's cells, and its
        // samples so far.
        let mut runs: Vec<(Vec<usize>, Vec<Sample>)> = Vec::new();
        let mut ended: Vec<Vec<Sample>> = Vec::new();
        for k in 0..=steps {
            let x = c.part(k, steps);
            let part = Capsule::line(
                c.part((2 * k - 1).max(0), 2 * steps),
                c.part((2 * k + 1).min(2 * steps), 2 * steps),
            );
            let here = net.cell_of(c.layer, x).map(|n| net.cell_in(g, n));
            let mut now: Vec<(Vec<usize>, Vec<Sample>)> = Vec::new();
            for piece in g.pieces(net.cell, &part, reach) {
                let sample = if here.is_some_and(|n| piece.binary_search(&n).is_ok()) {
                    Some((x, x, true))
                } else {
                    let near = near.get_or_insert_with(|| edges_by(p, c, reach));
                    under(g, net.cell, &part, half, &piece, near).map(|(x, y)| (x, y, false))
                };
                let Some(sample) = sample else { continue };
                let on = |r: &(Vec<usize>, _)| r.0.iter().any(|n| piece.binary_search(n).is_ok());
                let mut past = match runs.iter().position(on) {
                    Some(r) => runs.swap_remove(r).1,
                    None => Vec::new(),
                };
                past.push(sample);
                now.push((piece, past));
            }
            ended.extend(std::mem::replace(&mut runs, now).into_iter().map(|r| r.1));
            if c.a == c.b {
                break;
            }
        }
        ended.extend(runs.into_iter().map(|r| r.1));
        for run in ended {
            let last = run.len() - 1;
            let nearest = (0..=last).min_by_key(|&k| apart2(run[k].0, run[k].1));
            for (k, &(x, cell, inside)) in run.iter().enumerate() {
                // Where it comes under the strip and leaves it, where the
                // centreline does, and the nearest.
                let turns = inside && (!run[k.max(1) - 1].2 || !run[(k + 1).min(last)].2);
                if !(k == 0 || k == last || turns || (!inside && nearest == Some(k))) {
                    continue;
                }
                let Some(n) = net.cell_of(c.layer, cell) else {
                    continue;
                };
                let gap = if inside { 0.0 } else { len(x, cell) };
                if plain.meet(&plain.ends(c, x), &[(n, 0.0)], 2.0 * gap + 2.0 * h) {
                    continue;
                }
                cut(c, x);
                if !inside {
                    let sheet = p.sheets.iter().find(|s| s.layer == c.layer);
                    links.push(Touch {
                        layer: c.layer,
                        a: x,
                        b: cell,
                        g_square: c.g_square.or(sheet.map(|s| s.g_square)).unwrap_or_default(),
                        width_nm: c.width_nm,
                        of: [c.strip.map(|s| s.0), None],
                        round: 2.0 * c.width_nm as f64 + 2.0 * h,
                    });
                }
            }
        }
    }
    for ((k, i), at) in &mut cuts {
        let a = p.strips[*k].path[*i];
        at.sort_by_key(|q| (apart2(a, *q), q.x, q.y));
        at.dedup();
    }
    (cuts, links)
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
        let Built {
            net,
            strips: strip_edges,
            barrels: barrel_edges,
            links,
            ..
        } = build(p, false).ok()?;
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
        for (x, y, d) in links {
            push(x, y, d);
        }
        let cell = net.cells();
        Some(Paths {
            net,
            cell,
            ways,
            reach: p.reach_nm,
        })
    }

    /// Each node a step from `u`, and how long the step is.
    fn next(&self, u: u32, mut each: impl FnMut(u32, f64)) {
        self.net.beside(&self.cell, u, &mut each);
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
    let Built {
        net,
        strips: strip_edges,
        barrels: barrel_edges,
        carry,
        ..
    } = build(p, true)?;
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
    // An edge's current, into its second node.
    let flow = |e: usize| -> f64 {
        let (a, b, g) = net.edges[e];
        match (volts[a as usize], volts[b as usize]) {
            (Some(va), Some(vb)) => g * (va - vb),
            _ => 0.0,
        }
    };
    let mut strips = through(p, &net, &strip_edges, &carry, flow);
    over_each_other(p, &net, &strip_edges, flow, &mut strips);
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
        strips,
        barrels: barrel_edges
            .iter()
            .map(|es| es.iter().map(|e| flow(e.0).abs()).fold(0.0, f64::max))
            .collect(),
        maps,
        nodes: n,
        iterations,
        residual,
    })
}

/// The most current through each strip: along a segment, or over a stretch
/// as long as it is wide round each of its nodes, the larger of what comes
/// in and what goes out, by the stretch's ends, by the strip's own touches
/// and by all else at each node. All else counts by what it leaves there,
/// so what passes by isn't the strip's; the sheets' counts together over
/// the stretch, as copper under it takes current and gives it back.
fn through(
    p: &Problem,
    net: &Net,
    strips: &[Vec<usize>],
    links: &[(usize, [Option<usize>; 2])],
    flow: impl Fn(usize) -> f64,
) -> Vec<f64> {
    /// What comes in and goes out.
    #[derive(Clone, Copy, Default)]
    struct Io(f64, f64);
    impl Io {
        fn add(&mut self, i: f64) {
            self.0 += i.max(0.0);
            self.1 += (-i).max(0.0);
        }
    }
    let sheets = net.grids.iter().map(|g| g.node.iter().flatten().count());
    let sheets = sheets.sum::<usize>() as u32;
    let mut mine: Vec<Vec<(usize, f64)>> = vec![Vec::new(); strips.len()];
    for &(e, of) in links {
        for k in of.into_iter().flatten() {
            mine[k].push((e, flow(e)));
        }
    }
    let of = |k: usize| {
        let along: Vec<(u32, u32, f64)> = strips[k]
            .iter()
            .map(|&e| (net.edges[e].0, net.edges[e].1, flow(e)))
            .collect();
        // At each node: what the strip's segments and touches bring, and
        // its touches by themselves.
        let mut at: BTreeMap<u32, (f64, Io)> = BTreeMap::new();
        for &(a, b, i) in &along {
            at.entry(a).or_default().0 -= i;
            at.entry(b).or_default().0 += i;
        }
        for &(e, i) in &mine[k] {
            for (n, i) in [(net.edges[e].0, -i), (net.edges[e].1, i)] {
                if let Some(x) = at.get_mut(&n) {
                    x.0 += i;
                    x.1.add(i);
                }
            }
        }
        let mut most = along.iter().map(|e| e.2.abs()).fold(0.0, f64::max);
        for c in at.keys() {
            let middle = net.nodes[*c as usize].1;
            let half = p.strips[k].width_nm as f64 / 2.0;
            let near = |n: u32| len(net.nodes[n as usize].1, middle) <= half;
            let (mut io, mut sheet) = (Io::default(), 0.0);
            for (&n, (net, touch)) in at.iter().filter(|(n, _)| near(**n)) {
                io.0 += touch.0;
                io.1 += touch.1;
                if n < sheets {
                    sheet -= net;
                } else {
                    io.add(-net);
                }
            }
            io.add(sheet);
            for &(a, b, i) in &along {
                match (near(a), near(b)) {
                    (false, true) => io.add(i),
                    (true, false) => io.add(-i),
                    _ => {}
                }
            }
            most = most.max(io.0).max(io.1);
        }
        most
    };
    (0..strips.len()).map(of).collect()
}

/// A strip's piece between two of its nodes, from the lesser, with its
/// current.
struct Flow {
    strip: usize,
    layer: usize,
    a: (f64, f64),
    b: (f64, f64),
    /// Its direction, and how long it is.
    along: (f64, f64),
    long: f64,
    half: f64,
    amps: f64,
}

/// Raises each strip's current in `most` to what its copper carries where
/// strips lie over each other: they are separate conductors to the network,
/// and share copper. A section square across one takes, of another's
/// current, the part of its width that lies over it, by its direction.
fn over_each_other(
    p: &Problem,
    net: &Net,
    strips: &[Vec<usize>],
    flow: impl Fn(usize) -> f64,
    most: &mut [f64],
) {
    let mut all: Vec<Flow> = Vec::new();
    for (k, es) in strips.iter().enumerate() {
        for &e in es {
            let (a, b, _) = net.edges[e];
            let (pa, pb) = (net.nodes[a as usize].1, net.nodes[b as usize].1);
            let (pa, pb, amps) = match (pa.x, pa.y) <= (pb.x, pb.y) {
                true => (pa, pb, flow(e)),
                false => (pb, pa, -flow(e)),
            };
            let long = len(pa, pb);
            if long > 0.0 {
                let to = ((pb.x - pa.x) as f64 / long, (pb.y - pa.y) as f64 / long);
                all.push(Flow {
                    strip: k,
                    layer: p.strips[k].layer,
                    a: (pa.x as f64, pa.y as f64),
                    b: (pb.x as f64, pb.y as f64),
                    along: to,
                    long,
                    half: p.strips[k].width_nm as f64 / 2.0,
                    amps,
                });
            }
        }
    }
    let span = |f: &Flow| {
        let end = f.a.0 + f.along.0 * f.long;
        (f.a.0.min(end) - f.half, f.a.0.max(end) + f.half)
    };
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|&x, &y| {
        let (a, b) = (&all[x], &all[y]);
        (a.layer.cmp(&b.layer))
            .then(span(a).0.total_cmp(&span(b).0))
            .then(x.cmp(&y))
    });
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, &x) in order.iter().enumerate() {
        let end = span(&all[x]).1;
        for &y in order[i + 1..]
            .iter()
            .take_while(|&&y| all[y].layer == all[x].layer && span(&all[y]).0 <= end)
        {
            if all[x].strip != all[y].strip {
                pairs.push((x, y));
                pairs.push((y, x));
            }
        }
    }
    pairs.sort_unstable();
    let h = net.cell as f64;
    for of in pairs.chunk_by(|a, b| a.0 == b.0) {
        let f = &all[of[0].0];
        let steps = (f.long / h).ceil().clamp(1.0, 1000.0);
        for k in 0..steps as usize {
            // Between its nodes: at one, which of the others' pieces cross
            // the section would turn on a rounding.
            let t = f.long * (k as f64 + 0.5) / steps;
            let at = (f.a.0 + f.along.0 * t, f.a.1 + f.along.1 * t);
            let mut sum = f.amps;
            for o in of {
                sum += share(f, at, &all[o.1]);
            }
            most[f.strip] = most[f.strip].max(sum.abs());
        }
    }
}

/// How much of `o`'s current goes through the section square across `f`
/// at `at`. A track that crosses it and comes back does so in two pieces,
/// each counted its own way; a joint is on one side of it or the other, so
/// the pieces either side of one count once.
fn share(f: &Flow, at: (f64, f64), o: &Flow) -> f64 {
    let past = |p: (f64, f64)| (p.0 - at.0) * f.along.0 + (p.1 - at.1) * f.along.1;
    let (a, b) = (past(o.a), past(o.b));
    let cos = f.along.0 * o.along.0 + f.along.1 * o.along.1;
    if (a >= 0.0) == (b >= 0.0) || cos.abs() < 1e-3 {
        return 0.0;
    }
    // Where `o`'s centreline meets the section's line, and how far out.
    let t = o.long * a / (a - b);
    let q = (o.a.0 - at.0 + o.along.0 * t, o.a.1 - at.1 + o.along.1 * t);
    let out = f.along.0 * q.1 - f.along.1 * q.0;
    let half = o.half / cos.abs();
    let over = (f.half.min(out + half) - (-f.half).max(out - half)).max(0.0);
    o.amps * over / (2.0 * half) * cos.signum()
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
        fn plain(edges: &[(Point, Point)], y: i64, x0: i64, h: i64, nx: usize) -> Vec<i32> {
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
                    w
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

    /// A track on `layer`, half a millimetre wide.
    fn track(layer: usize, path: &[(i64, i64)]) -> Strip {
        Strip {
            layer,
            path: path.iter().map(|&(x, y)| Point::new(x, y)).collect(),
            width_nm: MM / 2,
            g_square: G,
        }
    }

    fn tap(layer: usize, x: i64, y: i64) -> Tap {
        Tap {
            at: Point::new(x, y),
            layer,
        }
    }

    /// The way from `a` to `b`, in millimetres.
    fn mm(p: &Problem, a: Tap, b: Tap) -> Option<f64> {
        distance(p, a, &[b], &vec![vec![1e6; 3]; p.barrels.len()]).map(|d| d / 1e6)
    }

    fn near(d: Option<f64>, want: f64, by: f64) {
        assert!(d.is_some_and(|d| (d - want).abs() <= by), "{d:?} {want}");
    }

    /// A track ending on another's middle, or crossing it, joins there
    /// (#2915), and carries its current: 4 mm of one and 3 mm of the other.
    #[test]
    fn a_track_joins_where_it_meets_anothers_middle() {
        for from in [0, -2 * MM] {
            let mut p = problem();
            p.strips.push(track(0, &[(0, 0), (10 * MM, 0)]));
            p.strips.push(track(0, &[(4 * MM, from), (4 * MM, 3 * MM)]));
            let (a, b) = (tap(0, 0, 0), tap(0, 4 * MM, 3 * MM));
            near(mm(&p, a, b), 7.0, 1e-9);
            p.sources.push((a, 1.0));
            p.loads.push((b, 1.0));
            let v = solve(&p).unwrap().loads[0].unwrap();
            assert!((v - (1.0 - 14.0 / G)).abs() < 1e-12, "{v}");
        }
    }

    /// Two tracks side by side join where their copper overlaps, by the
    /// gap between their centrelines, and don't a nanometre farther.
    #[test]
    fn tracks_join_where_their_sides_overlap() {
        let at = |gap: i64| {
            let mut p = problem();
            p.strips.push(track(0, &[(0, 0), (5 * MM, 0)]));
            p.strips.push(track(0, &[(4 * MM, gap), (9 * MM, gap)]));
            mm(&p, tap(0, 0, 0), tap(0, 9 * MM, gap))
        };
        near(at(MM / 2), 9.5, 1e-6);
        assert_eq!(at(MM / 2 + 1), None);
    }

    /// Tracks on two layers that cross don't meet.
    #[test]
    fn tracks_of_two_layers_cross_apart() {
        let mut p = problem();
        p.strips.push(track(0, &[(0, 0), (10 * MM, 0)]));
        p.strips.push(track(1, &[(4 * MM, -MM), (4 * MM, MM)]));
        assert_eq!(mm(&p, tap(0, 0, 0), tap(1, 4 * MM, MM)), None);
    }

    /// Tracks end to end round a corner, one shorter than the track is
    /// wide, join at their ends alone: the same network as one track's.
    #[test]
    fn short_tracks_end_to_end_gain_no_shortcut() {
        let path = [(0, 0), (4 * MM, 0), (4 * MM, MM / 5), (8 * MM, MM / 5)];
        let mut p = problem();
        p.strips.extend(path.windows(2).map(|w| track(0, w)));
        let (a, b) = (tap(0, 0, 0), tap(0, 8 * MM, MM / 5));
        p.sources.push((a, 1.0));
        p.loads.push((b, 1.0));
        let v = solve(&p).unwrap().loads[0].unwrap();
        assert!((v - (1.0 - 16.4 / G)).abs() < 1e-12, "{v}");
    }

    /// A pad joins the track through it or along its side, and not one
    /// that misses it.
    #[test]
    fn a_pad_joins_the_track_over_it_or_beside_it() {
        let at = |y: i64| {
            let mut p = problem();
            p.sheets.push(Sheet {
                layer: 0,
                copper: rect(4 * MM, -MM / 2, 5 * MM, MM / 2),
                g_square: G,
                origin: None,
            });
            p.strips.push(track(0, &[(0, y), (10 * MM, y)]));
            mm(&p, tap(0, 0, y), tap(0, 9 * MM / 2, 0))
        };
        near(at(0), 4.5, 0.2);
        near(at(MM * 74 / 100), 4.9, 0.4);
        assert_eq!(at(MM * 76 / 100), None);
    }

    /// A track passing under a pour and out again joins it where it goes
    /// in and where it comes out.
    #[test]
    fn a_track_joins_a_pour_at_its_edges() {
        let mut p = problem();
        p.sheets.push(Sheet {
            layer: 0,
            copper: rect(2 * MM, -MM, 8 * MM, MM),
            g_square: G,
            origin: None,
        });
        p.strips.push(track(0, &[(0, 0), (10 * MM, 0)]));
        near(mm(&p, tap(0, 0, 0), tap(0, 2 * MM + 50_000, 0)), 2.05, 0.15);
        near(
            mm(&p, tap(0, 10 * MM, 0), tap(0, 8 * MM - 50_000, 0)),
            2.05,
            0.15,
        );
    }

    fn sheet(layer: usize, rects: &[[i64; 4]]) -> Sheet {
        let of = |r: &[i64; 4]| rect(r[0], r[1], r[2], r[3]).polygons;
        Sheet {
            layer,
            copper: Polygons {
                polygons: rects.iter().flat_map(of).collect(),
                bound: 0,
            },
            g_square: G,
            origin: None,
        }
    }

    /// A plated pad joins a plane on another layer only when the plane
    /// comes to its hole, and a via only when it comes to its land
    /// (#2924's review): both used to reach half a millimetre.
    #[test]
    fn a_barrel_joins_nothing_it_does_not_touch() {
        let way = |land: i64, edge: i64| {
            let (r, far) = (300_000, 3 * MM);
            let mut p = problem();
            p.reach_nm = MM / 2;
            p.sheets.push(sheet(0, &[[-r, -r, r, r]]));
            p.sheets.push(sheet(
                1,
                &[
                    [-far, -far, -edge, far],
                    [edge, -far, far, far],
                    [-edge, edge, edge, far],
                    [-edge, -far, edge, -edge],
                ],
            ));
            p.barrels.push(Barrel {
                at: Point::new(0, 0),
                land_nm: land,
                layers: vec![0, 1],
                g: vec![1000.0],
            });
            mm(&p, tap(0, 0, 0), tap(1, 2 * MM, 0))
        };
        for land in [350_000, 600_000] {
            // At most half round the land longer than straight.
            near(way(land, land / 2 - 20_000), 3.3, 0.5);
            for gap in [1_000, 50_000, 200_000] {
                assert_eq!(way(land, land / 2 + gap), None, "{land} {gap}");
            }
        }
    }

    /// A via or a track between two pours, over the edges of both, joins
    /// them, and one that stops short of the second doesn't.
    #[test]
    fn what_lies_over_two_pours_joins_both() {
        let way = |x: i64, via: bool| {
            let mut p = problem();
            let right = [23 * MM / 10, 0, 4 * MM, 2 * MM];
            p.sheets.push(sheet(0, &[[0, 0, 2 * MM, 2 * MM], right]));
            if via {
                p.barrels.push(Barrel {
                    at: Point::new(x, MM),
                    land_nm: 600_000,
                    layers: vec![0, 1],
                    g: vec![1000.0],
                });
            } else {
                p.strips.push(track(0, &[(x, MM / 2), (x, 3 * MM / 2)]));
            }
            mm(&p, tap(0, MM, MM), tap(0, 3 * MM, MM))
        };
        for via in [true, false] {
            near(way(2_150_000, via), 2.2, 0.3);
            assert_eq!(way(1_900_000, via), None, "{via}");
        }
    }

    /// A track across the gap between two pours carries all the current,
    /// through its own resistance alone: nothing of it is counted twice.
    #[test]
    fn a_track_over_a_gap_carries_it_all() {
        for lean in [0, MM / 2, MM] {
            let mut p = problem();
            p.cell_nm = 50_000;
            p.sheets.push(sheet(
                0,
                &[[0, 0, 5 * MM, 2 * MM], [0, 3 * MM, 5 * MM, 5 * MM]],
            ));
            p.strips.push(Strip {
                width_nm: MM,
                ..track(0, &[(2 * MM, 3 * MM / 2), (2 * MM + lean, 7 * MM / 2)])
            });
            p.sources.push((tap(0, 2 * MM, MM / 4), 1.0));
            p.loads.push((tap(0, 2 * MM + lean, 19 * MM / 4), 3.0));
            let s = solve(&p).unwrap();
            assert!((s.strips[0] - 3.0).abs() < 1e-9, "{lean}: {:?}", s.strips);
        }
    }

    /// A gap of 13 µm between a track and a pour isn't joined because
    /// another pour's edge is under the track.
    #[test]
    fn a_pours_edge_says_nothing_of_another_pour() {
        let mut p = problem();
        let (a, b) = ([48, 20, 52, 35], [40, 40, 44, 52]);
        let (a, b) = (a.map(|v| v * MM / 10), b.map(|v| v * MM / 10));
        p.sheets.push(sheet(0, &[a, b]));
        p.strips.push(Strip {
            layer: 0,
            path: vec![
                Point::new(2_587_609, 617_364),
                Point::new(4_941_996, 4_223_266),
            ],
            width_nm: 637_300,
            g_square: G,
        });
        let joined: Vec<bool> = [(50, 27), (42, 46)]
            .iter()
            .map(|&(x, y)| {
                let pour = tap(0, x * MM / 10, y * MM / 10);
                mm(&p, tap(0, 2_587_609, 617_364), pour).is_some()
            })
            .collect();
        assert_eq!(joined.iter().filter(|j| **j).count(), 1);
    }

    /// A via joins a track through its land, off its centre, and a second
    /// one beside the first.
    #[test]
    fn a_via_joins_what_its_land_touches() {
        let mut p = problem();
        p.strips.push(track(0, &[(0, 0), (10 * MM, 0)]));
        p.strips
            .push(track(1, &[(4 * MM, MM / 2), (4 * MM, 5 * MM)]));
        p.strips.push(track(0, &[(4 * MM, MM), (0, MM)]));
        p.barrels.push(Barrel {
            at: Point::new(4 * MM, MM / 2),
            land_nm: MM * 6 / 10,
            layers: vec![0, 1],
            g: vec![1000.0],
        });
        let end = tap(1, 4 * MM, 5 * MM);
        near(mm(&p, tap(0, 0, 0), end), 4.0 + 0.5 + 1.0 + 4.5, 1e-9);
        near(mm(&p, tap(0, 0, MM), end), 4.0 + 0.5 + 1.0 + 4.5, 1e-9);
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
            land_nm: 0,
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
            land_nm: 0,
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
