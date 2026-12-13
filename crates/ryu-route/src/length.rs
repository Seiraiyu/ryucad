//! Routed lengths (design 1036, ryueda 8.C): copper measured along its
//! centrelines (segments exactly, arcs as radius times angle) plus via
//! barrels between the layers they join, summed in path order in f64 by
//! `ryu_math`, rounded to the nanometre once. A net's graph and its
//! pad-to-pad paths, by a deterministic shortest-path search.

use ryu_board::geom::Edge;

/// Edges' length, unrounded, in order.
pub fn edges_f(e: &[Edge]) -> f64 {
    let mut sum = 0.0;
    for x in e {
        sum += match x {
            Edge::Segment(s) => {
                let (dx, dy) = ((s.b.x - s.a.x) as f64, (s.b.y - s.a.y) as f64);
                ryu_math::sqrt(dx * dx + dy * dy)
            }
            Edge::Arc(a) => a.radius() * a.sweep().abs(),
        };
    }
    sum
}

/// Edges' length rounded once to the nanometre.
pub fn edges(e: &[Edge]) -> i64 {
    (edges_f(e) + 0.5) as i64
}

/// Each copper layer's centre depth from the top, given the copper and
/// dielectric thicknesses in stack order.
pub fn depths(copper: &[i64], dielectric: &[i64]) -> Vec<f64> {
    let mut z = Vec::with_capacity(copper.len());
    let mut top = 0.0;
    for (i, c) in copper.iter().enumerate() {
        z.push(top + *c as f64 / 2.0);
        top += *c as f64;
        if let Some(d) = dielectric.get(i) {
            top += *d as f64;
        }
    }
    z
}

/// A via barrel's length between layers `a` and `b`.
pub fn barrel(z: &[f64], a: usize, b: usize) -> f64 {
    (z[a] - z[b]).abs()
}

/// An undirected graph of copper: nodes (pads, joints, a via on each of
/// its layers) and lengths between them.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    adj: Vec<Vec<(usize, f64)>>,
}

impl Graph {
    pub fn new(n: usize) -> Graph {
        Graph {
            adj: vec![Vec::new(); n],
        }
    }

    pub fn add_node(&mut self) -> usize {
        self.adj.push(Vec::new());
        self.adj.len() - 1
    }

    pub fn len(&self) -> usize {
        self.adj.len()
    }

    pub fn is_empty(&self) -> bool {
        self.adj.is_empty()
    }

    pub fn edge(&mut self, a: usize, b: usize, len: f64) {
        self.adj[a].push((b, len));
        self.adj[b].push((a, len));
    }

    /// The shortest distance from `s` to every node (`None`: unreached),
    /// each summed in path order. The next node is the nearest, ties by
    /// index, so the result is the same everywhere (O(V²): a net's graph
    /// is small).
    pub fn from(&self, s: usize) -> Vec<Option<f64>> {
        let n = self.adj.len();
        let mut dist: Vec<Option<f64>> = vec![None; n];
        let mut done = vec![false; n];
        dist[s] = Some(0.0);
        loop {
            let mut u: Option<(usize, f64)> = None;
            for i in 0..n {
                if done[i] {
                    continue;
                }
                if let Some(d) = dist[i]
                    && u.is_none_or(|(_, du)| d < du)
                {
                    u = Some((i, d));
                }
            }
            let Some((u, du)) = u else { break };
            done[u] = true;
            for &(v, w) in &self.adj[u] {
                let nd = du + w;
                if dist[v].is_none_or(|dv| nd < dv) {
                    dist[v] = Some(nd);
                }
            }
        }
        dist
    }

    /// The shortest path from `s` to `t` as its nodes, `s` first; `None`
    /// when `t` isn't reached. As [`Graph::from`]: the next node the
    /// nearest, ties by index, and a node's predecessor replaced only by a
    /// strictly shorter way, so the path is the same everywhere (ryueda
    /// 12.D: a channel's path).
    pub fn path(&self, s: usize, t: usize) -> Option<Vec<usize>> {
        let n = self.adj.len();
        let mut dist: Vec<Option<f64>> = vec![None; n];
        let mut prev: Vec<Option<usize>> = vec![None; n];
        let mut done = vec![false; n];
        dist[s] = Some(0.0);
        loop {
            let mut u: Option<(usize, f64)> = None;
            for i in 0..n {
                if done[i] {
                    continue;
                }
                if let Some(d) = dist[i]
                    && u.is_none_or(|(_, du)| d < du)
                {
                    u = Some((i, d));
                }
            }
            let Some((u, du)) = u else { break };
            if u == t {
                break;
            }
            done[u] = true;
            for &(v, w) in &self.adj[u] {
                let nd = du + w;
                if dist[v].is_none_or(|dv| nd < dv) {
                    dist[v] = Some(nd);
                    prev[v] = Some(u);
                }
            }
        }
        dist[t]?;
        let mut out = vec![t];
        while let Some(p) = prev[*out.last().expect("a node")] {
            out.push(p);
        }
        out.reverse();
        (out[0] == s).then_some(out)
    }

    /// Every node's neighbours, in the order their edges were added.
    pub fn neighbours(&self, u: usize) -> impl Iterator<Item = usize> + '_ {
        self.adj[u].iter().map(|x| x.0)
    }

    /// Every pair of `pads` (in order) with the length of the shortest
    /// path between them, rounded once.
    pub fn pad_pairs(&self, pads: &[usize]) -> Vec<((usize, usize), Option<i64>)> {
        let mut out = Vec::new();
        for (i, &a) in pads.iter().enumerate() {
            let d = self.from(a);
            for &b in &pads[i + 1..] {
                out.push(((a, b), d[b].map(|x| (x + 0.5) as i64)));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::{Arc, Dir, Edge, Point as P};

    #[test]
    fn segments_and_arcs_measure_exactly_and_round_once() {
        let e = [Edge::line(P::new(0, 0), P::new(3_000_000, 4_000_000))];
        assert_eq!(edges(&e), 5_000_000);
        // A quarter circle of radius 1 mm: π/2 mm = 1,570,796.3 nm.
        let q = Arc {
            start: P::new(1_000_000, 0),
            end: P::new(0, 1_000_000),
            centre: P::new(0, 0),
            dir: Dir::Ccw,
        };
        assert_eq!(edges(&[Edge::Arc(q)]), 1_570_796);
    }

    #[test]
    fn a_barrel_is_the_depth_between_two_layers_centres() {
        // jlc-4l: 35 / 210.4 / 15.2 / 1065 / 15.2 / 210.4 / 35 µm.
        let z = depths(
            &[35_000, 15_200, 15_200, 35_000],
            &[210_400, 1_065_000, 210_400],
        );
        assert_eq!(z, [17_500.0, 253_000.0, 1_333_200.0, 1_568_700.0]);
        assert_eq!(barrel(&z, 0, 3), 1_551_200.0);
    }

    #[test]
    fn a_path_is_the_shortest_way_and_its_nodes() {
        // 0-1 (1), 1-3 (1), 0-2 (1.5), 2-3 (0.4); 4 alone.
        let mut g = Graph::new(5);
        g.edge(0, 1, 1.0);
        g.edge(1, 3, 1.0);
        g.edge(0, 2, 1.5);
        g.edge(2, 3, 0.4);
        assert_eq!(g.path(0, 3), Some(vec![0, 2, 3]));
        assert_eq!(g.path(3, 0), Some(vec![3, 2, 0]));
        assert_eq!(g.path(0, 0), Some(vec![0]));
        assert_eq!(g.path(0, 4), None);
        assert_eq!(g.neighbours(0).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn the_longest_pad_to_pad_path_of_a_tee() {
        // Pads 0, 1, 2; a joint 3: 0-3 is 2 mm, 3-1 is 3 mm, 3-2 is 5 mm.
        let mut g = Graph::new(4);
        g.edge(0, 3, 2_000_000.0);
        g.edge(3, 1, 3_000_000.0);
        g.edge(3, 2, 5_000_000.0);
        assert_eq!(
            g.pad_pairs(&[0, 1, 2]),
            [
                ((0, 1), Some(5_000_000)),
                ((0, 2), Some(7_000_000)),
                ((1, 2), Some(8_000_000))
            ]
        );
        let mut open = Graph::new(3);
        open.edge(0, 1, 1.0);
        assert_eq!(open.pad_pairs(&[0, 2]), [((0, 2), None)]);
    }
}
