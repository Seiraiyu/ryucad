//! Splitting a face into pieces in its parameter plane.
//!
//! A face's arcs are its boundary's global edges (each run one way, as the
//! face's loops run it) and the global edges inside it (run both ways),
//! all as pcurves, from the intersection table. At each vertex the arcs
//! leaving it are ordered by angle about the face's outward normal (the
//! surface's directions, so a pole or an apex, where every arc leaves at
//! one point of the parameter plane, orders them too); arcs leaving within
//! [`SAME_DIRECTION`] of one direction are tangent, and are ordered by
//! where they are a little way out. So are arcs leaving a vertex within
//! the touch rule's tangent wedge of each other, `sqrt(2 t / size)` for a
//! vertex of tolerance `t` on a face `size` across: where an arc touches
//! another and the touch was clustered into one vertex, their tangents
//! there are taken at points up to `t` apart and may cross by that much,
//! though a little way out the arcs lie as they really do (issue #280).
//! Walking always turns the same way (arriving at a vertex, take the
//! first arc clockwise from the one arrived by) gives the cycles that
//! bound pieces, each piece on the left of its cycles as the face is on
//! the left of its loops.
//!
//! Which cycles bound one piece is decided by their lifts to the
//! parameter plane: a cycle that closes there (winding zero) is an outer
//! boundary when it runs counterclockwise, else a hole, which belongs to
//! the smallest outer boundary around it (certified winding numbers); a
//! cycle that winds once round a periodic direction is the bottom or top
//! of a band, ordered by where cycles cross a line across the band.
//! Holes and lone vertices outside every outer boundary go to the band
//! they lie in.

use crate::boolean::table::{Boundary, GeId, GvId, Table};
use crate::boolean::{FaceRef, Fail};
use crate::geom::bernstein::{Bernstein, Root};
use crate::geom::chain2::Chain2;
use crate::geom::intersect2::SLACK_2D;
use crate::geom::winding2::winding;
use crate::geom::{Curve2, Point2, Point3, Surface, Vector2, Vector3};
use crate::intersect::face_box;
use crate::interval::Interval;
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, Sense};
use crate::work::Meter;
use core::cmp::Ordering;

/// A piece of a face: its loops, as global edges.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    pub(crate) face: FaceRef,
    pub(crate) loops: Vec<Boundary>,
}

/// Every face of every operand split into pieces, in face order.
pub(crate) fn split_all(ops: &[Body], table: &Table, m: &Meter) -> Result<Vec<Piece>, Fail> {
    let faces: Vec<FaceRef> = table.faces.keys().copied().collect();
    let found: Vec<Vec<Piece>> = m
        .par_map(&faces, |m, &f| {
            // A face split.
            m.charge(1).map_err(|_| Fail::Uncertain(f, f))?;
            split(ops, table, f)
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, _>>()?;
    Ok(found.into_iter().flatten().collect())
}

/// A face's pieces.
pub(crate) fn split(ops: &[Body], table: &Table, f: FaceRef) -> Result<Vec<Piece>, Fail> {
    let work = &table.faces[&f];
    if work.interior.is_empty() && work.nodes.is_empty() {
        return Ok(vec![Piece {
            face: f,
            loops: work.loops.clone(),
        }]);
    }
    let body = &ops[f.op];
    let face = &body.faces[f.face];
    let surface = &body.surfaces[face.surface];
    let sigma = if face.sense == Sense::Forward {
        1.0
    } else {
        -1.0
    };
    let uncertain = || Fail::Uncertain(f, f);
    let mut darts: Vec<Dart> = Vec::new();
    let mut lone: Vec<GvId> = work.nodes.clone();
    let mut own: Vec<GvId> = Vec::new();
    for l in &work.loops {
        match l {
            Boundary::Lone(g) => own.push(*g),
            Boundary::Arcs(arcs) => {
                for &(ge, sense) in arcs {
                    darts.push(Dart::new(table, f, ge, sense, None));
                }
            }
        }
    }
    for &ge in &work.interior {
        let a = darts.len();
        darts.push(Dart::new(table, f, ge, Sense::Forward, Some(a + 1)));
        darts.push(Dart::new(table, f, ge, Sense::Reversed, Some(a)));
    }
    let corners = face_box(body, f.face);
    let arr = Arrangement {
        table,
        surface,
        sigma,
        darts: &darts,
        size: (corners.max() - corners.min()).length(),
        far: false,
    };
    // The face's own lone loop at a pole an arc ends at is on that arc,
    // though a tolerant body's apex vertex lies off the surface's apex and
    // the arc ends at another vertex (#2293): vertices at one row are at
    // one pole, as in `Node::Pole`. (One vertex for both, `table` drops.)
    let row = |g: GvId| match arr.node(g) {
        Node::Pole { row, .. } => Some(row),
        Node::Point => None,
    };
    own.retain(|&g| {
        let at = row(g);
        at.is_none() || !darts.iter().any(|d| row(d.from) == at || row(d.to) == at)
    });
    lone.extend(own);
    let near = arr.walk();
    if let Some(pieces) = near.as_ref().and_then(|c| arr.group(f, c, &lone, false)) {
        return Ok(pieces);
    }
    // A stretch tangent to a boundary arc at their vertex, starting a
    // rounding off it, may be put on the wrong side of the arc by the
    // nearest chords (#626: a plug's wall, its top circle and a remade
    // fillet's stretch along it). Ordered again where they lie apart;
    // every face the near order walks keeps its pieces.
    let far = Arrangement { far: true, ..arr };
    let cycles = far.walk().ok_or_else(uncertain)?;
    if let Some(pieces) = far.group(f, &cycles, &lone, false) {
        return Ok(pieces);
    }
    // Slits (plan 21.D, #658): a cycle holding both darts of every arc it
    // runs along bounds nothing on the surface, but one that turns back
    // at a pole lifts round the pole's whole line, as a winding cycle
    // (STC 10's balls: a slit ending at a tolerant vertex within reach of
    // a pole). Grouped again, near order first, with such cycles as the
    // slits they are; only where both orders refused.
    near.and_then(|c| arr.group(f, &c, &lone, true))
        .or_else(|| far.group(f, &cycles, &lone, true))
        .ok_or_else(uncertain)
}

/// One way along an arc: a global edge, the sense it is run, its end
/// vertices and its pcurve from start to end.
#[derive(Clone, Debug)]
struct Dart {
    ge: GeId,
    sense: Sense,
    from: GvId,
    to: GvId,
    curve: Curve2,
    /// Pcurve parameters at `from` and at `to`.
    s: [f64; 2],
    /// The other way along an arc inside the face.
    twin: Option<usize>,
}

impl Dart {
    fn new(table: &Table, f: FaceRef, ge: GeId, sense: Sense, twin: Option<usize>) -> Self {
        let e = &table.edges[ge];
        let (c, map) = &e.pcurves[&f];
        let s = e.interval.map(|t| map[0] + map[1] * t);
        let (from, to, s) = match sense {
            Sense::Forward => (e.start, e.end, s),
            Sense::Reversed => (e.end, e.start, [s[1], s[0]]),
        };
        Self {
            ge,
            sense,
            from,
            to,
            curve: c.clone(),
            s,
            twin,
        }
    }

    fn uv(&self, end: usize) -> Point2 {
        self.curve.point(self.s[end])
    }

    /// The direction of travel in the parameter plane at an end.
    fn tangent(&self, end: usize) -> Vector2 {
        let dir = if self.s[1] >= self.s[0] { 1.0 } else { -1.0 };
        let d = self.curve.eval(self.s[end]).d1 * dir;
        if d.length() > 0.0 {
            return d;
        }
        // A pcurve that stops at an end: the chord a little way in.
        let k = if end == 0 { 1e-6 } else { 1.0 - 1e-6 };
        let q = self.curve.point(self.s[0] + (self.s[1] - self.s[0]) * k);
        if end == 0 {
            q - self.uv(0)
        } else {
            self.uv(1) - q
        }
    }

    /// A point a fraction `k` of the way along the dart.
    fn at(&self, k: f64) -> Point2 {
        self.curve.point(self.s[0] + (self.s[1] - self.s[0]) * k)
    }

    fn chain(&self) -> Chain2 {
        Chain2::new(&self.curve, self.s[0], self.s[1])
    }
}

/// One end of an arc at a vertex: the dart leaving the vertex along it
/// and the dart arriving along it, either of which may be missing (a
/// boundary arc runs one way only).
#[derive(Clone, Copy, Debug)]
struct Slot {
    out: Option<usize>,
    arrive: Option<usize>,
}

/// The slots at each vertex in order, and each dart's slot at its start
/// and at its end.
type Slots = (Vec<Vec<Slot>>, Vec<[usize; 2]>);

struct Arrangement<'a> {
    table: &'a Table,
    surface: &'a Surface,
    sigma: f64,
    darts: &'a [Dart],
    /// The face's box diagonal, for the angle tangents may be off by at
    /// a tolerant vertex.
    size: f64,
    /// Tied darts ordered at common distances from their vertex, the
    /// farthest first ([`Arrangement::far_cmp`]), not at fractions of
    /// each, the nearest first: the retry when the near order leaves the
    /// face unwalkable (#626).
    far: bool,
}

/// How a vertex is reached in the parameter plane: at a point, or (at a
/// sphere's pole or a cone's apex) anywhere along a line of `u`, the
/// `sign` saying which way along it clockwise turns about the face's
/// normal go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Node {
    Point,
    /// `free` is the parameter running along the pole's line: `u` (0)
    /// at a collapsed end of `v`, `v` (1) at one of `u`.
    Pole {
        sign: f64,
        free: usize,
        /// The collapsed row of the domain it is, `[k, e]`: end `e` of
        /// parameter `k` (a cone's one apex is `[1, 0]`). Vertices at one
        /// row are at one pole (plan 21.D).
        row: [usize; 2],
    },
}

impl Arrangement<'_> {
    /// Whether a vertex is a pole of the surface.
    fn node(&self, g: GvId) -> Node {
        let v = &self.table.vertices[g];
        let reach = v.tolerance.max(LINEAR_RESOLUTION) * 4.0;
        match self.surface {
            Surface::Sphere(s) => {
                let f = self.surface.frame().expect("analytic");
                for sign in [1.0, -1.0] {
                    let pole = f.origin() + f.z().get() * (s.radius() * sign);
                    if pole.distance(v.point) <= reach {
                        // The outward normal at the pole is along `sign z`;
                        // `+z` is the top of `v`.
                        return Node::Pole {
                            sign: -sign * self.sigma,
                            free: 0,
                            row: [1, usize::from(sign > 0.0)],
                        };
                    }
                }
                Node::Point
            }
            Surface::Cone(c) => {
                let f = self.surface.frame().expect("analytic");
                let apex = f.origin() + f.z().get() * c.apex_v();
                if apex.distance(v.point) <= reach {
                    // The outward normal at the apex is along `-z`.
                    Node::Pole {
                        sign: self.sigma,
                        free: 0,
                        row: [1, 0],
                    }
                } else {
                    Node::Point
                }
            }
            _ => self.collapsed_pole(v.point, reach),
        }
    }

    /// A collapsed row of a spline or swept surface (a pole, or an apex)
    /// within `reach` of `p`: its free parameter, and which way along it
    /// clockwise turns about the face's outward normal go, read from how
    /// the row's neighbours circle it about the normal there.
    fn collapsed_pole(&self, p: Point3, reach: f64) -> Node {
        let rows = crate::mesh::uv::collapsed_rows(self.surface);
        let domain = self.surface.domain();
        for k in 0..2 {
            for e in 0..2 {
                if !rows[k][e] {
                    continue;
                }
                let free = 1 - k;
                let [f0, f1] = domain[free];
                let at = |f: f64, x: f64| {
                    if k == 1 {
                        self.surface.point(f, x)
                    } else {
                        self.surface.point(x, f)
                    }
                };
                let edge = domain[k][e];
                let pole = at(f0, edge);
                if pole.distance(p) > reach {
                    continue;
                }
                // Points a little inside the row, a quarter of the free
                // parameter apart: their turn about the normal there.
                let inside = edge + (domain[k][1 - e] - edge) * 1e-3;
                let q: Vec<Vector3> = (0..4)
                    .map(|i| at(f0 + (f1 - f0) * f64::from(i) / 4.0, inside) - pole)
                    .collect();
                let mut turn = Vector3::ZERO;
                for i in 0..4 {
                    turn += q[i].cross(q[(i + 1) % 4]);
                }
                let Some(n) = self.pole_normal(k, e) else {
                    return Node::Point;
                };
                let c = turn.dot(n);
                if c == 0.0 {
                    return Node::Point;
                }
                // Turning with increasing `free` is counterclockwise
                // about the outward normal when `c` is positive.
                return Node::Pole {
                    sign: if c > 0.0 { -1.0 } else { 1.0 },
                    free,
                    row: [k, e],
                };
            }
        }
        Node::Point
    }

    /// The outward normal turns are measured about at collapsed row
    /// `(k, e)`: the surface's own there where it is one all round (a
    /// pole), else (an apex) the mean of the normals round it, a little
    /// inside where the surface has none on the row.
    fn pole_normal(&self, k: usize, e: usize) -> Option<Vector3> {
        let domain = self.surface.domain();
        let free = 1 - k;
        let [f0, f1] = domain[free];
        let round = |x: f64| -> Option<Vec<Vector3>> {
            (0..4)
                .map(|i| {
                    let f = f0 + (f1 - f0) * f64::from(i) / 4.0;
                    let (u, v) = if k == 1 { (f, x) } else { (x, f) };
                    Some(self.surface.normal(u, v)?.get())
                })
                .collect()
        };
        let edge = domain[k][e];
        let inside = edge + (domain[k][1 - e] - edge) * 1e-3;
        let normals = round(edge).or_else(|| round(inside))?;
        let first = normals[0];
        if normals
            .iter()
            .all(|n| first.cross(*n).length() <= SAME_DIRECTION)
        {
            return Some(first * self.sigma);
        }
        let sum = normals.into_iter().fold(Vector3::ZERO, |s, n| s + n);
        sum.normalize().map(|n| n.get() * self.sigma)
    }

    /// The normal turns are measured about at a dart's end: the face's
    /// outward normal, or at a pole or an apex the one all round it
    /// ([`Arrangement::pole_normal`]; a cone's axis outwards). An apex has
    /// a normal on each ruling, and about one of them the ruling opposite
    /// is turned the wrong way where the cone is steeper than 45°
    /// (#2293).
    fn normal(&self, d: &Dart, end: usize) -> Option<Vector3> {
        let g = if end == 0 { d.from } else { d.to };
        let uv = d.uv(end);
        let apex = match self.surface {
            Surface::Cone(_) => match self.node(g) {
                Node::Pole { .. } => Some(self.surface.frame()?.z().get() * -self.sigma),
                Node::Point => None,
            },
            Surface::Nurbs(_) | Surface::Revolution(_) => match self.node(g) {
                Node::Pole {
                    free, row: [k, e], ..
                } => {
                    // The row the dart ends on, not only near.
                    let edge = self.surface.domain()[k][e];
                    let x = if free == 0 { uv.y } else { uv.x };
                    let other = self.surface.domain()[k][1 - e];
                    ((x - edge).abs() <= (x - other).abs())
                        .then(|| self.pole_normal(k, e))
                        .flatten()
                }
                Node::Point => None,
            },
            _ => None,
        };
        apex.or_else(|| {
            let n = self.surface.normal(uv.x, uv.y)?;
            Some(n.get() * self.sigma)
        })
    }

    /// The direction a dart leaves (`end` 0) or arrives back along (`end`
    /// 1, reversed) its vertex, in the tangent plane about `n`.
    fn direction(&self, d: &Dart, end: usize, n: Vector3) -> Vector2 {
        let uv = d.uv(end);
        let e = self.surface.eval(uv.x, uv.y);
        let t = d.tangent(end);
        let t = if end == 0 { t } else { -t };
        let mut v = e.du * t.x + e.dv * t.y;
        if v.length() == 0.0 {
            // A pole: the chord a little way along.
            let k = if end == 0 { 1e-6 } else { 1.0 - 1e-6 };
            let q = d.at(k);
            v = self.surface.point(q.x, q.y) - e.point;
        }
        project(v, n)
    }

    /// The direction of a point a fraction `k` along a dart from the end
    /// at the vertex, for breaking ties.
    fn chord(&self, d: &Dart, end: usize, k: f64, n: Vector3) -> Vector2 {
        let uv = d.uv(end);
        let at = if end == 0 { d.at(k) } else { d.at(1.0 - k) };
        let v = self.surface.point(at.x, at.y) - self.surface.point(uv.x, uv.y);
        project(v, n)
    }

    /// How far a dart's point a fraction `k` along it lies from its end
    /// `end` (0 its start).
    fn reach(&self, d: &Dart, end: usize, k: f64) -> f64 {
        let uv = d.uv(end);
        let at = if end == 0 { d.at(k) } else { d.at(1.0 - k) };
        self.surface
            .point(at.x, at.y)
            .distance(self.surface.point(uv.x, uv.y))
    }

    /// The fraction along a dart from its end `end`, at most `k`, where
    /// it is `r` from that end, as [`Arrangement::chord`] measures. Tied
    /// darts are compared at one distance, not at one fraction of each:
    /// a long arc's point a fraction along lies farther out, where it has
    /// turned more, and a less curved arc leaving tangent to a more
    /// curved one could be ordered past it (#1948: the R200 wall's circle
    /// on the underside, 300 mm long, against its R19.25 corner's,
    /// 14 mm, at their tangent vertex).
    fn chord_out_to(&self, d: &Dart, end: usize, r: f64, k: f64) -> f64 {
        if self.reach(d, end, k) <= r {
            return k;
        }
        let (mut lo, mut hi) = (0.0, k);
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            if self.reach(d, end, mid) < r {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }

    /// The angle within which arcs leaving a vertex of tolerance `t` are
    /// tied: the touch rule's tangent wedge, `sqrt(2 t / size)`, where two
    /// arcs within `t` of each other may leave at angles that far apart
    /// and still lie as their chords say a little way out.
    fn tied(&self, t: f64) -> f64 {
        if self.size > 0.0 && t > 0.0 {
            crate::math::sqrt(2.0 * t / self.size).max(SAME_DIRECTION)
        } else {
            SAME_DIRECTION
        }
    }

    /// How far from vertex `g` the darts there are ordered, when one of
    /// them runs on a tolerant edge (past [`crate::tol::TOUCH_TOLERANCE`],
    /// design 299) and their ends lie measurably apart in its tube: out of
    /// the tube, twice its radius. `None` otherwise: ordered at the
    /// vertex. A body whose edges are all within `TOUCH_TOLERANCE` (every
    /// primitive, sweep and boolean of them: fits are refused past it)
    /// never takes the tube's order, whatever its touches cluster (issue
    /// #345).
    fn tube(&self, g: GvId, list: &[(Slot, usize, usize)]) -> Option<f64> {
        let tolerant = list.iter().any(|&(_, d, _)| {
            self.table.edges[self.darts[d].ge].tolerance > crate::tol::TOUCH_TOLERANCE
        });
        if !tolerant {
            return None;
        }
        let v = &self.table.vertices[g];
        let spread = list
            .iter()
            .map(|&(_, d, end)| {
                let uv = self.darts[d].uv(end);
                self.surface.point(uv.x, uv.y).distance(v.point)
            })
            .fold(0.0, f64::max);
        (spread > crate::tol::TOUCH_TOLERANCE).then(|| 2.0 * v.tolerance.max(spread))
    }

    /// The fraction along a dart from its end at vertex `g` (`end` 0 its
    /// start) where it is `reach` from the vertex, at most half way.
    fn out_to(&self, d: &Dart, end: usize, g: GvId, reach: f64) -> f64 {
        let p = self.table.vertices[g].point;
        let dist = |k: f64| {
            let q = if end == 0 { d.at(k) } else { d.at(1.0 - k) };
            self.surface.point(q.x, q.y).distance(p)
        };
        if dist(0.5) <= reach {
            return 0.5;
        }
        let (mut lo, mut hi) = (0.0, 0.5);
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            if dist(mid) < reach {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }

    /// The direction from vertex `g` to the point a fraction `k` along a
    /// dart from its end there.
    fn toward(&self, d: &Dart, end: usize, g: GvId, k: f64, n: Vector3) -> Vector2 {
        let at = if end == 0 { d.at(k) } else { d.at(1.0 - k) };
        project(
            self.surface.point(at.x, at.y) - self.table.vertices[g].point,
            n,
        )
    }

    /// The order of two tied darts at vertex `g`, each `(dart, end)`,
    /// where they lie apart: their directions from the vertex to their
    /// points at one distance from it, from the nearer of their middles'
    /// distances inwards. Arcs of one face meet only at vertices, so
    /// where the two are certified apart their order holds all the way
    /// in; near the vertex a stretch's start may lie a rounding off it,
    /// on the wrong side of a boundary arc it leaves tangent to (#626).
    /// `None` when no distance parts them.
    fn far_cmp(
        &self,
        g: GvId,
        (da, ea): (usize, usize),
        (db, eb): (usize, usize),
        n: Vector3,
    ) -> Option<Ordering> {
        let p = self.table.vertices[g].point;
        let middle = |d: usize| {
            let q = self.darts[d].at(0.5);
            self.surface.point(q.x, q.y).distance(p)
        };
        let reach = middle(da).min(middle(db));
        for f in [1.0, 0.3, 0.1, 0.03, 0.01] {
            let r = reach * f;
            let (a, b) = (&self.darts[da], &self.darts[db]);
            let ca = self.toward(a, ea, g, self.out_to(a, ea, g, r), n);
            let cb = self.toward(b, eb, g, self.out_to(b, eb, g, r), n);
            let c = ca.cross(cb);
            if c.abs() > SAME_DIRECTION * ca.length() * cb.length() {
                return Some(if c > 0.0 {
                    Ordering::Less
                } else {
                    Ordering::Greater
                });
            }
        }
        None
    }

    /// The slots at every vertex, sorted counterclockwise about the
    /// normal, with each dart's slot at its end.
    fn slots(&self) -> Option<Slots> {
        let nv = self.table.vertices.len();
        let mut at: Vec<Vec<(Slot, usize, usize)>> = vec![Vec::new(); nv];
        let mut placed = vec![[usize::MAX; 2]; self.darts.len()];
        // Each arc end once: a dart's start is a slot with it leaving; its
        // twin (if any) arrives there.
        for (i, d) in self.darts.iter().enumerate() {
            at[d.from].push((
                Slot {
                    out: Some(i),
                    arrive: d.twin,
                },
                i,
                0,
            ));
            if d.twin.is_none() {
                at[d.to].push((
                    Slot {
                        out: None,
                        arrive: Some(i),
                    },
                    i,
                    1,
                ));
            }
        }
        let mut sorted: Vec<Vec<Slot>> = vec![Vec::new(); nv];
        for (g, list) in at.into_iter().enumerate() {
            if list.is_empty() {
                continue;
            }
            let (d0, e0) = (list[0].1, list[0].2);
            let n = self.normal(&self.darts[d0], e0)?;
            // In a tolerant vertex's tube the darts' own directions say
            // nothing of their order: each is read where it leaves the
            // tube, from the vertex (design 299).
            let tube = self.tube(g, &list);
            let outs: Vec<f64> = list
                .iter()
                .map(|&(_, d, end)| tube.map_or(0.0, |r| self.out_to(&self.darts[d], end, g, r)))
                .collect();
            let dirs: Vec<Vector2> = list
                .iter()
                .zip(&outs)
                .map(|(&(_, d, end), &k)| match tube {
                    Some(_) => self.toward(&self.darts[d], end, g, k, n),
                    None => self.direction(&self.darts[d], end, n),
                })
                .collect();
            // Directions within SAME_DIRECTION of each other, or within
            // the tangent wedge of the vertex's tolerance, are tied at
            // first order: groups of them, in order of angle, each group
            // ordered a little way out.
            let tied = self.tied(self.table.vertices[g].tolerance);
            let angle =
                |v: Vector2| crate::math::atan2(v.y, v.x).rem_euclid(core::f64::consts::TAU);
            let mut by_angle: Vec<(f64, usize)> = dirs
                .iter()
                .enumerate()
                .map(|(i, &d)| (angle(d), i))
                .collect();
            by_angle.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            let m = by_angle.len();
            let close = |a: f64, b: f64| {
                let d = (a - b).abs();
                d.min(core::f64::consts::TAU - d) <= tied
            };
            // Start the groups after a gap, so no group straddles the wrap.
            let start = (0..m)
                .find(|&i| !close(by_angle[(i + m - 1) % m].0, by_angle[i].0))
                .unwrap_or(0);
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for step in 0..m {
                let (a, i) = by_angle[(start + step) % m];
                match groups.last_mut() {
                    Some(last)
                        if step > 0 && close(angle(dirs[*last.last().expect("a member")]), a) =>
                    {
                        last.push(i)
                    }
                    _ => groups.push(vec![i]),
                }
            }
            let mut failed = false;
            for group in &mut groups {
                group.sort_by(|&a, &b| {
                    if self.far && tube.is_none() {
                        return match self.far_cmp(
                            g,
                            (list[a].1, list[a].2),
                            (list[b].1, list[b].2),
                            n,
                        ) {
                            Some(o) => o,
                            None => {
                                failed |= a != b;
                                a.cmp(&b)
                            }
                        };
                    }
                    for k in [1e-4, 1e-3, 1e-2, 1e-1, 0.3] {
                        let (da, ea) = (list[a].1, list[a].2);
                        let (db, eb) = (list[b].1, list[b].2);
                        let (ca, cb) = match tube {
                            // Further out than the tube, from the vertex.
                            Some(_) => {
                                let at = |o: f64| (o + (0.5 - o) * k / 0.3).min(0.5);
                                (
                                    self.toward(&self.darts[da], ea, g, at(outs[a]), n),
                                    self.toward(&self.darts[db], eb, g, at(outs[b]), n),
                                )
                            }
                            // At one distance from the vertex: the nearer
                            // of the two darts' points `k` along (#1948).
                            None => {
                                let (a, b) = (&self.darts[da], &self.darts[db]);
                                let r = self.reach(a, ea, k).min(self.reach(b, eb, k));
                                (
                                    self.chord(a, ea, self.chord_out_to(a, ea, r, k), n),
                                    self.chord(b, eb, self.chord_out_to(b, eb, r, k), n),
                                )
                            }
                        };
                        // Both near one direction: compare by the turn
                        // from one to the other.
                        let c = ca.cross(cb);
                        if c.abs() > SAME_DIRECTION * ca.length() * cb.length() {
                            return if c > 0.0 {
                                Ordering::Less
                            } else {
                                Ordering::Greater
                            };
                        }
                    }
                    failed |= a != b;
                    a.cmp(&b)
                });
            }
            if failed {
                return None;
            }
            let order: Vec<usize> = groups.into_iter().flatten().collect();
            for (k, &o) in order.iter().enumerate() {
                let (slot, d, end) = list[o];
                sorted[g].push(slot);
                placed[d][end] = k;
                if let (0, Some(t)) = (end, slot.arrive) {
                    placed[t][1] = k;
                }
            }
        }
        Some((sorted, placed))
    }

    /// The cycles of darts, each piece on their left.
    fn walk(&self) -> Option<Vec<Vec<usize>>> {
        let (slots, placed) = self.slots()?;
        let mut used = vec![false; self.darts.len()];
        let mut cycles = Vec::new();
        for start in 0..self.darts.len() {
            if used[start] {
                continue;
            }
            let mut cycle = Vec::new();
            let mut d = start;
            loop {
                if used[d] {
                    return None;
                }
                used[d] = true;
                cycle.push(d);
                let v = self.darts[d].to;
                let list = &slots[v];
                let k = placed[d][1];
                let n = list.len();
                // The first slot clockwise that leaves, else turn back.
                let mut next = None;
                for step in 1..n {
                    if let Some(o) = list[(k + n - step) % n].out {
                        next = Some(o);
                        break;
                    }
                }
                let next = next.or(list[k].out)?;
                if next == start {
                    break;
                }
                d = next;
                if cycle.len() > self.darts.len() {
                    return None;
                }
            }
            cycles.push(cycle);
        }
        Some(cycles)
    }

    /// The parameter-plane shift that carries dart `next`'s start on from
    /// where dart `prev` ended, passing along a pole's line by the turn.
    fn carry(&self, prev: &Dart, end: Point2, next: &Dart) -> Vector2 {
        let start = next.uv(0);
        let (pu, pv) = self.surface.periods();
        let snap = |gap: f64, p: Option<f64>| match p {
            Some(p) => (gap / p).round() * p,
            None => 0.0,
        };
        match self.node(prev.to) {
            Node::Point => Vector2::new(snap(end.x - start.x, pu), snap(end.y - start.y, pv)),
            Node::Pole { sign, free, .. }
                if !matches!(self.surface, Surface::Sphere(_) | Surface::Cone(_)) =>
            {
                // Along the pole's line by the free parameter: the way
                // clockwise turns go, less than a whole period unless the
                // way out is the way back.
                let (period, gap_end, gap_start) = if free == 0 {
                    (pu, end.x, start.x)
                } else {
                    (pv, end.y, start.y)
                };
                let Some(per) = period else {
                    return Vector2::new(snap(end.x - start.x, pu), snap(end.y - start.y, pv));
                };
                let mut d = (sign * (gap_start - gap_end)).rem_euclid(per);
                if d == 0.0 {
                    d = per;
                }
                let along = gap_end + sign * d - gap_start;
                if free == 0 {
                    Vector2::new(along, snap(end.y - start.y, pv))
                } else {
                    Vector2::new(snap(end.x - start.x, pu), along)
                }
            }
            Node::Pole { sign, .. } => {
                let n = self.normal(prev, 1).unwrap_or(Vector3::new(0.0, 0.0, 1.0));
                let back = self.direction(prev, 1, n);
                let out = self.direction(next, 0, n);
                // The clockwise turn from the way back to the way out.
                let a = crate::math::atan2(back.y, back.x);
                let b = crate::math::atan2(out.y, out.x);
                let mut turn = (a - b).rem_euclid(core::f64::consts::TAU);
                if turn == 0.0 {
                    turn = core::f64::consts::TAU;
                }
                let gap = sign * turn;
                Vector2::new(end.x + gap - start.x, snap(end.y - start.y, pv))
            }
        }
    }

    /// A cycle's darts lifted into one continuous path: their chains,
    /// moved, the stretches between them along a pole's line, and the
    /// shift that closes it (whole periods it winds, plus nothing else).
    fn lift(&self, cycle: &[usize]) -> (Vec<Chain2>, Vec<[Vector2; 2]>, Vector2) {
        let mut chains = Vec::with_capacity(cycle.len());
        let mut gaps = Vec::new();
        let first = self.darts[cycle[0]].uv(0);
        let mut end = first;
        let mut gap = |a: Point2, b: Point2| {
            if a.distance(b) > 1e-12 {
                gaps.push([a.to_vector(), b.to_vector()]);
            }
        };
        for (k, &d) in cycle.iter().enumerate() {
            let dart = &self.darts[d];
            let offset = if k == 0 {
                Vector2::ZERO
            } else {
                self.carry(&self.darts[cycle[k - 1]], end, dart)
            };
            if k > 0 {
                gap(end, dart.uv(0) + offset);
            }
            chains.push(moved(&dart.chain(), offset));
            end = dart.uv(1) + offset;
        }
        let last = &self.darts[cycle[cycle.len() - 1]];
        let close = self.carry(last, end, &self.darts[cycle[0]]);
        gap(end, first + close);
        (chains, gaps, close)
    }

    /// Groups the cycles into pieces, and places the lone vertices.
    fn group(
        &self,
        f: FaceRef,
        cycles: &[Vec<usize>],
        lone: &[GvId],
        slits: bool,
    ) -> Option<Vec<Piece>> {
        let (pu, pv) = self.surface.periods();
        let mut lifted = Vec::new();
        for c in cycles {
            let (chains, gaps, shift) = self.lift(c);
            // With `slits`, a cycle running both ways along every arc it
            // uses is a slit: it winds nowhere and bounds no area, so it
            // is placed as a hole is (plan 21.D).
            let slit = slits && self.is_slit(c);
            let wind = if slit {
                [0, 0]
            } else {
                [
                    pu.map_or(0, |p| (shift.x / p).round() as i64),
                    pv.map_or(0, |p| (shift.y / p).round() as i64),
                ]
            };
            let area = if slit {
                0.0
            } else {
                signed_area(&chains) * self.sigma
            };
            lifted.push(Lifted {
                chains,
                gaps,
                wind,
                area,
            });
        }
        let arcs_of = |c: &[usize]| -> Boundary {
            Boundary::Arcs(
                c.iter()
                    .map(|&d| (self.darts[d].ge, self.darts[d].sense))
                    .collect(),
            )
        };
        // The direction of the bands: u for cycles winding round u.
        let winding: Vec<usize> = (0..lifted.len())
            .filter(|&i| lifted[i].wind != [0, 0])
            .collect();
        let along_u = winding.iter().all(|&i| lifted[i].wind[1] == 0);
        let along_v = winding.iter().all(|&i| lifted[i].wind[0] == 0);
        if !winding.is_empty() && !along_u && !along_v {
            return None;
        }
        let swap = !winding.is_empty() && !along_u;
        let mut pieces: Vec<Piece> = Vec::new();
        // A slit: a cycle that runs every arc of it both ways (a tree of
        // arcs inside the face, walked round). It bounds nothing, so it is
        // a hole of the piece around it whatever its area: exactly it is
        // zero, but between tolerant vertices the gaps leave it a little
        // either way, and as an outer boundary it made a piece of its own
        // that merging then grew into the whole face (#909: a torus
        // touched along a circle and a line came out as two tori).
        let slit = |c: &[usize]| self.is_slit(c);
        // Outer boundaries: counterclockwise cycles that close.
        let outers: Vec<usize> = (0..lifted.len())
            .filter(|&i| lifted[i].wind == [0, 0] && lifted[i].area > 0.0 && !slit(&cycles[i]))
            .collect();
        let holes: Vec<usize> = (0..lifted.len())
            .filter(|&i| lifted[i].wind == [0, 0] && (lifted[i].area <= 0.0 || slit(&cycles[i])))
            .collect();
        for &o in &outers {
            if lifted[o].area.abs() < 1e-24 {
                return None;
            }
            pieces.push(Piece {
                face: f,
                loops: vec![arcs_of(&cycles[o])],
            });
        }
        // Bands between winding cycles, sorted by height.
        let edges: Vec<Vec<GeId>> = cycles
            .iter()
            .map(|c| {
                let mut g: Vec<GeId> = c.iter().map(|&d| self.darts[d].ge).collect();
                g.sort_unstable();
                g
            })
            .collect();
        let bands = self.bands(&lifted, &edges, &winding, swap)?;
        let band_base = pieces.len();
        for b in &bands {
            pieces.push(Piece {
                face: f,
                loops: b.iter().map(|&i| arcs_of(&cycles[i])).collect(),
            });
        }
        // A face with no winding cycles on a closed surface has one region
        // outside every outer boundary.
        let whole = winding.is_empty() && self.surface.closed_genus().is_some();
        let whole_index = pieces.len();
        if whole {
            pieces.push(Piece {
                face: f,
                loops: Vec::new(),
            });
        }
        // Holes and lone vertices go to the smallest outer boundary around
        // them, else to their band.
        let ges = |c: &[usize]| -> Vec<GeId> { c.iter().map(|&d| self.darts[d].ge).collect() };
        // A hole that shares an arc with an outer boundary is across that
        // arc from it: outside it.
        let place = |p: Point2, shared: &[GeId]| -> Option<usize> {
            let mut best: Option<(f64, usize)> = None;
            for (k, &o) in outers.iter().enumerate() {
                if ges(&cycles[o]).iter().any(|g| shared.contains(g)) {
                    continue;
                }
                if self.inside(p, &lifted[o].chains)? {
                    let a = lifted[o].area;
                    if best.is_none_or(|(b, _)| a < b) {
                        best = Some((a, k));
                    }
                }
            }
            if let Some((_, k)) = best {
                return Some(k);
            }
            if whole {
                return Some(whole_index);
            }
            let b = self.band_of(p, &lifted, &bands, swap)?;
            Some(band_base + b)
        };
        // Each cycle's piece: an outer boundary's own, a band's, and a
        // hole's once placed (plan 21.D).
        let mut owner: Vec<Option<usize>> = vec![None; cycles.len()];
        for (k, &o) in outers.iter().enumerate() {
            owner[o] = Some(k);
        }
        for (b, cs) in bands.iter().enumerate() {
            for &c in cs {
                owner[c] = Some(band_base + b);
            }
        }
        for &h in &holes {
            let p = self.sample(&lifted[h])?;
            let k = place(p, &ges(&cycles[h]))?;
            owner[h] = Some(k);
            pieces[k].loops.push(arcs_of(&cycles[h]));
        }
        for &g in lone {
            let node = self.node(g);
            let (u, w) = self.surface.project(self.table.vertices[g].point).param;
            let mut p = Point2::new(u, w);
            if let Node::Pole { free, .. } = node {
                // A pole or an apex: a point just inside the face's side,
                // on a line of the free parameter clear of every vertex.
                let all: Vec<usize> = (0..lifted.len()).collect();
                let f = if free == 0 { u } else { w };
                let f = match if free == 0 { pu } else { pv } {
                    Some(per) => self.across(&lifted, &all, free == 1, per).unwrap_or(f),
                    None => f,
                };
                p = self.just_inside(p, free, f);
            }
            let k = match place(p, &[]) {
                // The region outside every outer boundary takes no pole
                // a cycle of the face passes: that cycle's piece has the
                // pole on its boundary (plan 21.D, question 1042).
                Some(k) if whole && k == whole_index => match node {
                    Node::Pole { row, .. } => match self.passing_pole(cycles, row).as_slice() {
                        [c] => owner[*c].unwrap_or(k),
                        _ => k,
                    },
                    Node::Point => k,
                },
                Some(k) => k,
                // Poles in the split (design 683, plan 21.D): only where
                // that point lies in no piece.
                None => self.pole_piece(g, node, cycles, &lifted, &owner, &|q| place(q, &[]))?,
            };
            pieces[k].loops.push(Boundary::Lone(g));
        }
        // The region outside every outer boundary may be no region at all.
        if whole && pieces[whole_index].loops.is_empty() {
            pieces.remove(whole_index);
        }
        Some(pieces)
    }

    /// A point just inside the face's side at pole `p` (its parameters),
    /// on the free parameter's line at `f`: a millionth (of the other
    /// parameter's range, on a spline or swept surface) off the nearer
    /// end of the other parameter's domain.
    fn just_inside(&self, p: Point2, free: usize, f: f64) -> Point2 {
        let [x0, x1] = self.surface.domain()[1 - free];
        let x = if free == 0 { p.y } else { p.x };
        let step = 1e-6
            * if matches!(self.surface, Surface::Sphere(_) | Surface::Cone(_)) {
                1.0
            } else {
                x1 - x0
            };
        let x = if (x - x0).abs() < (x - x1).abs() {
            x + step
        } else {
            x - step
        };
        if free == 0 {
            Point2::new(f, x)
        } else {
            Point2::new(x, f)
        }
    }

    /// Whether every dart of cycle `c` has its twin in `c`: an arc inside
    /// the face walked both ways, or a tree of them (plan 21.D).
    fn is_slit(&self, c: &[usize]) -> bool {
        c.iter()
            .all(|&d| self.darts[d].twin.is_some_and(|t| c.contains(&t)))
    }

    /// The cycles passing the pole at `row`: those arriving at a vertex
    /// on it (plan 21.D).
    fn passing_pole(&self, cycles: &[Vec<usize>], row: [usize; 2]) -> Vec<usize> {
        let at = |v: GvId| matches!(self.node(v), Node::Pole { row: r, .. } if r == row);
        passing(cycles, |d| self.darts[d].to, at)
    }

    /// Where lone vertex `g` at a pole goes when the point `group` places
    /// it by lies in no piece (design 683, plan 21.D): the piece of the
    /// one cycle passing that pole, which has the pole on its boundary;
    /// where none passes, the piece holding a point just inside the
    /// face's side on the free parameter's line through the middle of the
    /// span the face's own cycles cover. `None` where two or more cycles
    /// pass it, or that point can't be placed, as before.
    fn pole_piece(
        &self,
        g: GvId,
        node: Node,
        cycles: &[Vec<usize>],
        lifted: &[Lifted],
        owner: &[Option<usize>],
        place: &dyn Fn(Point2) -> Option<usize>,
    ) -> Option<usize> {
        let Node::Pole { free, row, .. } = node else {
            return None;
        };
        match self.passing_pole(cycles, row).as_slice() {
            [c] => return owner[*c],
            [] => {}
            _ => return None,
        }
        let own: Vec<[f64; 2]> = cycles
            .iter()
            .zip(lifted)
            .filter(|(c, _)| c.iter().any(|&d| self.darts[d].twin.is_none()))
            .map(|(_, l)| {
                let (lo, hi) = bounds(&l.chains);
                if free == 0 {
                    [lo.x, hi.x]
                } else {
                    [lo.y, hi.y]
                }
            })
            .collect();
        let (u, w) = self.surface.project(self.table.vertices[g].point).param;
        place(self.just_inside(Point2::new(u, w), free, middle(&own)?))
    }

    /// The bands: for each winding cycle with the band on its left above
    /// it, that cycle and the next one up, which must have the band on its
    /// left below it. On a sphere (and at a cone's apex) the band past the
    /// last cycle reaches the pole; on a torus the bands go round.
    fn bands(
        &self,
        lifted: &[Lifted],
        edges: &[Vec<GeId>],
        winding: &[usize],
        swap: bool,
    ) -> Option<Vec<Vec<usize>>> {
        if winding.is_empty() {
            return Some(Vec::new());
        }
        let (pu, pv) = self.surface.periods();
        let period = if swap { pv } else { pu }?;
        // A line across the bands, away from every vertex.
        let across = self.across(lifted, winding, swap, period)?;
        let mut keyed: Vec<(f64, bool, usize)> = Vec::new();
        for &i in winding {
            let hits = crossings(&lifted[i], across, swap, period)?;
            let lowest = hits.into_iter().fold(f64::INFINITY, f64::min);
            if !lowest.is_finite() {
                return None;
            }
            keyed.push((lowest, self.up(&lifted[i], swap), i));
        }
        // The two sides of the same arcs (a closed stretch inside the
        // face, walked each way) lie at one height, though their
        // crossings, found along opposite runs, may differ by rounding.
        for a in 0..keyed.len() {
            for b in 0..keyed.len() {
                if edges[keyed[a].2] == edges[keyed[b].2] && keyed[b].0 < keyed[a].0 {
                    keyed[a].0 = keyed[b].0;
                }
            }
        }
        // Lowest first; at one height a band's top before the next
        // band's bottom.
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let n = keyed.len();
        let mut out = Vec::new();
        if (if swap { pu } else { pv }).is_some() {
            // Round a torus: bands pair a bottom with the next top.
            let start = keyed.iter().position(|x| x.1)?;
            if n % 2 == 1 {
                return None;
            }
            for k in (0..n).step_by(2) {
                let (_, up, a) = keyed[(start + k) % n];
                let (_, up2, b) = keyed[(start + k + 1) % n];
                if !up || up2 {
                    return None;
                }
                out.push(vec![a, b]);
            }
            return Some(out);
        }
        let mut i = 0;
        while i < n {
            let (_, up, c) = keyed[i];
            match (up, keyed.get(i + 1)) {
                (true, Some(&(_, false, t))) => {
                    out.push(vec![c, t]);
                    i += 2;
                }
                (true, Some(_)) => return None,
                (true, None) => {
                    // Up to the top end, if the surface closes there.
                    if !self.closes_at(true, swap) {
                        return None;
                    }
                    out.push(vec![c]);
                    i += 1;
                }
                (false, _) => {
                    // A top with nothing below it: down to the bottom end.
                    if !self.closes_at(false, swap) {
                        return None;
                    }
                    out.push(vec![c]);
                    i += 1;
                }
            }
        }
        Some(out)
    }

    /// Whether a winding cycle has its band above it: on its left, so
    /// above when it winds forwards (seen from outside).
    fn up(&self, l: &Lifted, swap: bool) -> bool {
        let w = if swap { -l.wind[1] } else { l.wind[0] };
        (w as f64) * self.sigma > 0.0
    }

    /// Whether the surface closes up at its top (`true`) or bottom end of
    /// `v`: a sphere at both poles, a cone at its apex.
    /// (`swap`: the end of `u`, where the bands run round `v`.) A spline
    /// or swept surface closes where that row collapses.
    fn closes_at(&self, top: bool, swap: bool) -> bool {
        match self.surface {
            Surface::Sphere(_) => true,
            Surface::Cone(_) => !top,
            _ => {
                let rows = crate::mesh::uv::collapsed_rows(self.surface);
                rows[usize::from(!swap)][usize::from(top)]
            }
        }
    }

    /// A line `u = const` (or `v = const` when swapped) away from every
    /// vertex of the winding cycles.
    fn across(&self, lifted: &[Lifted], winding: &[usize], swap: bool, period: f64) -> Option<f64> {
        // Every vertex, and every joint between Bézier pieces.
        let mut at: Vec<f64> = Vec::new();
        for &i in winding {
            for c in &lifted[i].chains {
                for piece in &c.pieces {
                    let p = piece.pts[0].p;
                    let x = if swap { p.y } else { p.x };
                    at.push(x.rem_euclid(period));
                }
            }
        }
        at.sort_by(f64::total_cmp);
        at.dedup();
        if at.is_empty() {
            return Some(0.37 * period);
        }
        // The middle of the widest gap between vertices.
        let mut best = (0.0, 0.0);
        for k in 0..at.len() {
            let a = at[k];
            let b = if k + 1 < at.len() {
                at[k + 1]
            } else {
                at[0] + period
            };
            if b - a > best.0 {
                best = (b - a, (a + b) / 2.0);
            }
        }
        (best.0 > 1e-9 * period).then_some(best.1)
    }

    /// The band a point lies in: above its bottom and below its top.
    fn band_of(
        &self,
        p: Point2,
        lifted: &[Lifted],
        bands: &[Vec<usize>],
        swap: bool,
    ) -> Option<usize> {
        let (pu, pv) = self.surface.periods();
        let period = if swap { pv } else { pu }?;
        let (x0, y) = if swap { (p.y, p.x) } else { (p.x, p.y) };
        // A line through a vertex can't be counted across: one a little
        // either side of it serves, still in the point's band.
        let x = [0.0, 1e-7, -1e-7, 1e-5, -1e-5]
            .into_iter()
            .map(|d| x0 + d * period)
            .find(|&x| {
                bands
                    .iter()
                    .flatten()
                    .all(|&c| crossings(&lifted[c], x, swap, period).is_some())
            })?;
        let above = |c: usize| -> Option<bool> {
            let hits = crossings(&lifted[c], x, swap, period)?;
            Some(hits.iter().filter(|&&h| h < y).count() % 2 == 1)
        };
        let mut found = None;
        for (k, b) in bands.iter().enumerate() {
            let mut inside = true;
            for &c in b {
                // The band is above a bottom cycle and below a top one.
                if above(c)? != self.up(&lifted[c], swap) {
                    inside = false;
                }
            }
            if inside {
                if found.is_some() {
                    return None;
                }
                found = Some(k);
            }
        }
        found
    }

    /// Whether `p` (at any shift by periods) lies inside a closed lifted
    /// cycle.
    fn inside(&self, p: Point2, chains: &[Chain2]) -> Option<bool> {
        let (lo, hi) = bounds(chains);
        let (pu, pv) = self.surface.periods();
        let shifts = |x: f64, lo: f64, hi: f64, per: Option<f64>| -> Vec<f64> {
            match per {
                None => vec![x],
                Some(q) => {
                    let first = ((lo - x) / q).ceil() as i64;
                    let last = ((hi - x) / q).floor() as i64;
                    (first..=last).map(|k| x + k as f64 * q).collect()
                }
            }
        };
        for x in shifts(p.x, lo.x, hi.x, pu) {
            for y in shifts(p.y, lo.y, hi.y, pv) {
                let q = Vector2::new(x, y);
                // A loop whose bounds exclude the point winds round it no
                // times: the race block's top placed each of its 1,000
                // holes by every outer loop's winding number (#254).
                if beyond(q, lo, hi) {
                    continue;
                }
                if winding(q, chains)? != 0 {
                    return Some(true);
                }
            }
        }
        Some(false)
    }

    /// A point of a cycle away from its vertices: the middle of its
    /// longest dart.
    fn sample(&self, l: &Lifted) -> Option<Point2> {
        let c = l.chains.iter().max_by(|a, b| {
            let len = |c: &Chain2| (c.hi - c.lo).length();
            len(a).total_cmp(&len(b))
        })?;
        let piece = &c.pieces[c.pieces.len() / 2];
        Some(Point2::ORIGIN + piece.split(0.5)[1].pts[0].p)
    }
}

/// A cycle lifted to the parameter plane.
struct Lifted {
    chains: Vec<Chain2>,
    /// Where it passes along a pole's line between chains: from the end
    /// of one to the start of the next (or of the first, moved by the
    /// shift that closes the cycle).
    gaps: Vec<[Vector2; 2]>,
    /// Whole periods it winds round in `u` and `v`.
    wind: [i64; 2],
    /// Its signed area, positive counterclockwise seen from outside.
    area: f64,
}

/// `v` in the tangent plane about unit normal `n`, in a fixed frame.
fn project(v: Vector3, n: Vector3) -> Vector2 {
    let a = if n.x.abs() < 0.6 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let e1 = (a - n * a.dot(n)).normalize().map(|u| u.get()).unwrap_or(a);
    let e2 = n.cross(e1);
    Vector2::new(v.dot(e1), v.dot(e2))
}

/// Directions this close (in angle, or the sine of the angle between
/// chords) are the same: tangents are computed in floating point, so an
/// exact test on them would order tangent arcs by rounding.
const SAME_DIRECTION: f64 = 1e-9;

/// A chain moved by `d`.
fn moved(c: &Chain2, d: Vector2) -> Chain2 {
    let mut c = c.clone();
    if d == Vector2::ZERO {
        return c;
    }
    for p in &mut c.pieces {
        for h in &mut p.pts {
            h.p += d;
        }
    }
    c.lo += d;
    c.hi += d;
    c
}

fn bounds(chains: &[Chain2]) -> (Vector2, Vector2) {
    chains.iter().fold(
        (
            Vector2::new(f64::INFINITY, f64::INFINITY),
            Vector2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        ),
        |(lo, hi), c| {
            (
                Vector2::new(lo.x.min(c.lo.x), lo.y.min(c.lo.y)),
                Vector2::new(hi.x.max(c.hi.x), hi.y.max(c.hi.y)),
            )
        },
    )
}

/// Whether `q` lies outside the box `[lo, hi]` of a loop's chains by more
/// than [`winding`]'s piece slack (`SLACK_2D`) and the rounding `moved`
/// may leave between a chain's bounds and its pieces' hulls: then every
/// piece's grown hull excludes `q`, each subtends the angle between its
/// ends, and round a closed path `q` lies outside those sum to no turn,
/// so `winding` gives 0 there.
fn beyond(q: Vector2, lo: Vector2, hi: Vector2) -> bool {
    let scale = [q.x, q.y, lo.x, lo.y, hi.x, hi.y]
        .iter()
        .fold(1.0f64, |m, v| m.max(v.abs()));
    let m = 2.0 * SLACK_2D + 8.0 * f64::EPSILON * scale;
    q.x < lo.x - m || q.x > hi.x + m || q.y < lo.y - m || q.y > hi.y + m
}

/// The signed area of a closed path of chains (the gaps between them
/// closed by straight lines), from points along each piece.
fn signed_area(chains: &[Chain2]) -> f64 {
    let mut pts: Vec<Vector2> = Vec::new();
    for c in chains {
        for piece in &c.pieces {
            for k in 0..16 {
                let s = f64::from(k) / 16.0;
                let q = if k == 0 {
                    piece.pts[0].p
                } else {
                    piece.split(s)[1].pts[0].p
                };
                pts.push(q);
            }
        }
        pts.push(c.pieces[c.pieces.len() - 1].pts[c.pieces[c.pieces.len() - 1].pts.len() - 1].p);
    }
    let n = pts.len();
    (0..n).map(|i| pts[i].cross(pts[(i + 1) % n]) / 2.0).sum()
}

/// Where a lifted winding cycle crosses the line `u = x` (or `v = x`
/// when swapped), at any shift by the period: the other parameter at each
/// crossing, on its chains or along a pole's line between them. `None`
/// when a crossing can't be certified.
fn crossings(l: &Lifted, x: f64, swap: bool, period: f64) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    let coord = |v: Vector2| if swap { (v.y, v.x) } else { (v.x, v.y) };
    // A stretch along a pole's line keeps the other parameter; the line
    // never passes through its ends, which are vertices `across` avoids.
    for &[a, b] in &l.gaps {
        let ((xa, y), (xb, _)) = (coord(a), coord(b));
        let (lo, hi) = (xa.min(xb), xa.max(xb));
        let first = ((lo - x) / period).floor() as i64;
        let last = ((hi - x) / period).ceil() as i64;
        for k in first..=last {
            let at = x + k as f64 * period;
            if at > lo && at < hi {
                out.push(y);
            }
        }
    }
    for c in &l.chains {
        let (lo, hi) = (coord(c.lo).0, coord(c.hi).0);
        let first = ((lo - x) / period).floor() as i64;
        let last = ((hi - x) / period).ceil() as i64;
        for k in first..=last {
            let at = x + k as f64 * period;
            if at < lo || at > hi {
                continue;
            }
            for piece in &c.pieces {
                let (plo, phi) = piece.hull();
                let (a, b) = (coord(plo).0, coord(phi).0);
                if at < a || at > b {
                    continue;
                }
                let coeffs: Vec<Interval> = piece
                    .pts
                    .iter()
                    .map(|h| {
                        (Interval::point(coord(h.p).0) - Interval::point(at)) * Interval::point(h.w)
                    })
                    .collect();
                for r in Bernstein::new(coeffs).roots(1e-13) {
                    let Root::Simple { .. } = r else {
                        return None;
                    };
                    let [s0, s1] = r.range();
                    let s = (s0 + s1) / 2.0;
                    // At a joint both pieces find it: one crossing.
                    let q = if s <= 1e-9 {
                        piece.pts[0].p
                    } else if s >= 1.0 - 1e-9 {
                        piece.pts[piece.pts.len() - 1].p
                    } else {
                        piece.split(s)[1].pts[0].p
                    };
                    let y = coord(q).1;
                    if !out
                        .iter()
                        .any(|&o: &f64| (o - y).abs() <= 1e-9 * (1.0 + y.abs()))
                    {
                        out.push(y);
                    }
                }
            }
        }
    }
    Some(out)
}

/// The cycles with a dart arriving at a vertex `at` picks (`to` is each
/// dart's end vertex): at a pole's row, the cycles running along its
/// line, since `carry` passes along the line at every vertex there (plan
/// 21.D).
fn passing(
    cycles: &[Vec<usize>],
    to: impl Fn(usize) -> GvId,
    at: impl Fn(GvId) -> bool,
) -> Vec<usize> {
    (0..cycles.len())
        .filter(|&i| cycles[i].iter().any(|&d| at(to(d))))
        .collect()
}

/// The middle of the smallest span holding all of `spans`; `None` when
/// there are none or it has no length (plan 21.D).
fn middle(spans: &[[f64; 2]]) -> Option<f64> {
    let lo = spans.iter().map(|s| s[0]).fold(f64::INFINITY, f64::min);
    let hi = spans.iter().map(|s| s[1]).fold(f64::NEG_INFINITY, f64::max);
    (lo.is_finite() && hi.is_finite() && hi > lo).then_some((lo + hi) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::table::build;
    use crate::geom::{Point3, Rigid};
    use crate::name::OpKey;
    use crate::primitive;

    /// A point `beyond` a loop's bounds has winding number 0 about it, as
    /// `winding` counts it, so `inside` may skip the loop (#254); and a
    /// point well inside is not beyond.
    #[test]
    fn points_beyond_a_loops_bounds_wind_round_it_zero_times() {
        use crate::geom::chain2::Chain2;
        use crate::geom::winding2::winding;
        use crate::geom::{Curve2, KnotVector, NurbsCurve2, Point2, Vector2};
        // The race pin's wavy closed cubic, about (3, -2).
        let n = 12;
        let pts = (0..n)
            .map(|i| {
                let t = core::f64::consts::TAU * f64::from(i) / f64::from(n);
                let r = 0.3 * (1.0 + 0.06 * crate::math::cos(3.0 * t));
                let (s, c) = crate::math::sin_cos(t);
                Point2::new(3.0 + r * c, -2.0 + r * s)
            })
            .collect();
        let knots: Vec<f64> = (0..=n).map(f64::from).collect();
        let k = KnotVector::periodic(3, &knots, &vec![1; knots.len()]).unwrap();
        let c = Curve2::Nurbs2(std::sync::Arc::new(NurbsCurve2::new(k, pts, None).unwrap()));
        let chains = vec![Chain2::new(&c, 0.0, 12.0)];
        let (lo, hi) = bounds(&chains);
        let mut beyond_count = 0;
        for i in -40..=40 {
            for j in -40..=40 {
                let q = Vector2::new(3.0 + 0.0125 * f64::from(i), -2.0 + 0.0125 * f64::from(j));
                if beyond(q, lo, hi) {
                    beyond_count += 1;
                    assert_eq!(winding(q, &chains), Some(0), "{q:?}");
                }
            }
        }
        assert!(beyond_count > 3000, "{beyond_count}");
        assert!(!beyond(Vector2::new(3.0, -2.0), lo, hi));
        assert_eq!(winding(Vector2::new(3.0, -2.0), &chains), Some(1));
        // Just past the bounds by less than the margin is not beyond.
        assert!(!beyond(Vector2::new(hi.x + 1e-11, -2.0), lo, hi));
    }

    fn at(x: f64, y: f64, z: f64) -> Rigid {
        Rigid::translation(Vector3::new(x, y, z))
    }

    /// The pieces of the first face of operand `op` whose surface passes
    /// `test`, with each piece's loop count.
    fn pieces_of(ops: &[Body], op: usize, test: impl Fn(&Surface) -> bool) -> Vec<usize> {
        let t = build(ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        let b = &ops[op];
        let face = b
            .faces()
            .find(|&f| test(&b.surfaces[b.faces[f].surface]))
            .expect("a face");
        let mut out: Vec<usize> = split(ops, &t, FaceRef { op, face })
            .unwrap()
            .iter()
            .map(|p| p.loops.len())
            .collect();
        out.sort_unstable();
        out
    }

    fn plane_at(p: Point3, n: Vector3) -> impl Fn(&Surface) -> bool {
        move |s: &Surface| {
            matches!(s, Surface::Plane(_))
                && s.distance(p) < 1e-12
                && s.frame().unwrap().z().get().cross(n).length() < 1e-12
        }
    }

    #[test]
    fn a_rod_through_a_plate() {
        let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &at(2.0, 2.0, -1.0))
            .unwrap()
            .0;
        let ops = [plate, rod];
        let up = Vector3::new(0.0, 0.0, 1.0);
        // The top: a disc, and the square with a round hole.
        assert_eq!(
            pieces_of(&ops, 0, plane_at(Point3::new(0.0, 0.0, 1.0), up)),
            [1, 2]
        );
        assert_eq!(pieces_of(&ops, 0, plane_at(Point3::ORIGIN, up)), [1, 2]);
        // The rod's side: three bands.
        assert_eq!(
            pieces_of(&ops, 1, |s| matches!(s, Surface::Cylinder(_))),
            [2, 2, 2]
        );
        // A side of the plate is whole.
        assert_eq!(
            pieces_of(
                &ops,
                0,
                plane_at(Point3::ORIGIN, Vector3::new(1.0, 0.0, 0.0))
            ),
            [1]
        );
    }

    #[test]
    fn crossing_blocks() {
        let a = primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let b = primitive::block(OpKey(2), 2.0, 1.0, 1.0, &at(1.0, 0.5, 0.5))
            .unwrap()
            .0;
        let ops = [a, b];
        let x = Vector3::new(1.0, 0.0, 0.0);
        assert_eq!(
            pieces_of(&ops, 0, plane_at(Point3::new(2.0, 0.0, 0.0), x)),
            [1, 2]
        );
        let y = Vector3::new(0.0, 1.0, 0.0);
        assert_eq!(
            pieces_of(&ops, 1, plane_at(Point3::new(0.0, 0.5, 0.0), y)),
            [1, 1]
        );
    }

    #[test]
    fn spheres_cut_across_and_through_their_poles() {
        let sphere = primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let is_sphere = |s: &Surface| matches!(s, Surface::Sphere(_));
        // A slab's top across the sphere: two caps.
        let slab = primitive::block(OpKey(2), 4.0, 4.0, 2.0, &at(-2.0, -2.0, -1.7))
            .unwrap()
            .0;
        assert_eq!(pieces_of(&[sphere.clone(), slab], 0, is_sphere), [1, 1]);
        // A block's side through both poles: two halves.
        let half = primitive::block(OpKey(3), 2.0, 4.0, 4.0, &at(0.0, -2.0, -2.0))
            .unwrap()
            .0;
        assert_eq!(pieces_of(&[sphere.clone(), half], 0, is_sphere), [1, 1]);
        // A small box poking into the side: a disc and the rest.
        let poke = primitive::block(OpKey(4), 1.0, 0.4, 0.4, &at(0.7, -0.2, -0.2))
            .unwrap()
            .0;
        let got = pieces_of(&[sphere.clone(), poke], 0, is_sphere);
        assert_eq!(got, [1, 1]);
        // A block's corner at the centre, its edge through both poles: an
        // octant reaching one pole, and the rest round the other, whose
        // boundary passes along that pole's line between two meridians.
        let corner = primitive::block(OpKey(5), 2.0, 2.0, 2.0, &at(-2.0, -2.0, -2.0))
            .unwrap()
            .0;
        assert_eq!(pieces_of(&[sphere, corner], 0, is_sphere), [1, 1]);
    }

    #[test]
    fn bands_of_cylinders_cones_and_tori() {
        // A cylinder cut by a tilted slab: three bands.
        let cyl = primitive::cylinder(OpKey(1), 1.0, 4.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let tilt = Rigid::rotation(Vector3::new(1.0, 0.0, 0.0).normalize().unwrap(), 0.3);
        let slab = primitive::block(
            OpKey(2),
            6.0,
            6.0,
            1.0,
            &tilt.then_after(&at(-3.0, -3.0, 1.5)),
        )
        .unwrap()
        .0;
        assert_eq!(
            pieces_of(&[cyl, slab], 0, |s| matches!(s, Surface::Cylinder(_))),
            [2, 2, 2]
        );
        // A cone's tip cut off: the tip keeps the apex.
        let cone = primitive::cone(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let top = primitive::block(OpKey(2), 4.0, 4.0, 2.0, &at(-2.0, -2.0, 1.0))
            .unwrap()
            .0;
        assert_eq!(
            pieces_of(&[cone, top], 0, |s| matches!(s, Surface::Cone(_))),
            [2, 2]
        );
        // A torus cut by a slab through its middle: four bands round the
        // tube.
        let torus = primitive::torus(OpKey(1), 3.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let slab = primitive::block(OpKey(2), 10.0, 10.0, 0.6, &at(-5.0, -5.0, -0.3))
            .unwrap()
            .0;
        assert_eq!(
            pieces_of(&[torus, slab], 0, |s| matches!(s, Surface::Torus(_))),
            [2, 2, 2, 2]
        );
    }

    /// A cylinder whose rims were moved 1e-5 off its faces and kept
    /// tolerant (design 299), on a flush block whose faces at y = 0 and
    /// y = 0.01 it touches along the block's own edges: at the block's
    /// corners the rim starts 8 µm from the block's edge, inside the
    /// corner vertex's tube, and leaves it turned the other way, so the
    /// block's top splits only when its darts are ordered where they
    /// leave the tube.
    #[test]
    fn darts_in_a_tolerant_vertexs_tube_are_ordered_out_of_it() {
        let s = 0.01;
        let cyl = primitive::cylinder(OpKey(1), s / 2.0, s, &at(s / 2.0, s / 2.0, 0.0))
            .unwrap()
            .0;
        let dir = |k: usize| {
            let v = [
                Vector3::new(1.0, 2.0, -1.0),
                Vector3::new(-2.0, 1.0, 1.0),
                Vector3::new(1.0, -1.0, 2.0),
                Vector3::new(2.0, 1.0, 1.0),
                Vector3::new(-1.0, -2.0, 1.0),
            ][k % 5];
            v * (1.0 / v.length())
        };
        let mut shape = crate::heal::seamed(&cyl, 1e-7).unwrap();
        for e in 0..shape.edges.len() {
            let c =
                shape.curves[shape.edges[e].curve].transformed(&Rigid::translation(dir(e) * 1e-5));
            shape.curves.push(c);
            shape.edges[e].curve = shape.curves.len() - 1;
        }
        for v in 0..shape.vertices.len() {
            shape.vertices[v].point += dir(v + 2) * 5e-6;
        }
        let opts = crate::heal::HealOptions {
            tighten: false,
            ..crate::heal::HealOptions::default()
        };
        let (tolerant, _, _) = crate::heal::heal(OpKey(9), &shape, &opts).unwrap();
        let block = primitive::block(OpKey(6), s, s, s, &at(s / 2.0, 0.0, 0.0))
            .unwrap()
            .0;
        let ops = [tolerant, block];
        let up = Vector3::new(0.0, 0.0, 1.0);
        // The block's top: the half disc the rim cuts off, and the rest.
        assert_eq!(
            pieces_of(&ops, 1, plane_at(Point3::new(0.0, 0.0, s), up)),
            [1, 1]
        );
    }

    /// Plan 21.D: a pole knows its row of the domain. A sphere's north
    /// and south poles are the two ends of `v`; a vertex within its reach
    /// of a pole is that pole; a point off them is none; a cone's apex is
    /// its one row.
    #[test]
    fn poles_know_their_rows() {
        use crate::boolean::table::Gv;
        use crate::geom::{Cone, Frame, Sphere};
        use std::collections::BTreeSet;
        let gv = |p: Point3| Gv {
            point: p,
            tolerance: LINEAR_RESOLUTION,
            originals: Vec::new(),
            faces: BTreeSet::new(),
        };
        let ball = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap());
        let table = Table {
            vertices: vec![
                gv(Point3::new(0.0, 0.0, 1.0)),
                gv(Point3::new(0.0, 0.0, -1.0)),
                gv(Point3::new(1.0, 0.0, 0.0)),
                gv(Point3::new(0.0, 0.0, 1.0 + 1e-9)),
            ],
            ..Table::default()
        };
        let arr = Arrangement {
            table: &table,
            surface: &ball,
            sigma: 1.0,
            darts: &[],
            size: 2.0,
            far: false,
        };
        assert!(matches!(
            arr.node(0),
            Node::Pole {
                free: 0,
                row: [1, 1],
                ..
            }
        ));
        assert!(matches!(
            arr.node(1),
            Node::Pole {
                free: 0,
                row: [1, 0],
                ..
            }
        ));
        assert_eq!(arr.node(2), Node::Point);
        assert!(matches!(arr.node(3), Node::Pole { row: [1, 1], .. }));
        // A cone's apex.
        let cone = Surface::Cone(Cone::new(Frame::WORLD, 0.5, 0.4).unwrap());
        let Surface::Cone(c) = &cone else {
            unreachable!()
        };
        let table = Table {
            vertices: vec![gv(Point3::new(0.0, 0.0, c.apex_v()))],
            ..Table::default()
        };
        let arr = Arrangement {
            table: &table,
            surface: &cone,
            sigma: 1.0,
            darts: &[],
            size: 2.0,
            far: false,
        };
        assert!(matches!(
            arr.node(0),
            Node::Pole {
                free: 0,
                row: [1, 0],
                ..
            }
        ));
    }

    /// Plan 21.D: the cycles passing a pole are those with a dart arriving
    /// at a vertex on its row.
    #[test]
    fn cycles_passing_a_pole_arrive_at_it() {
        // Darts 0 to 5 arrive at vertices 10, 11, 12, 10, 13 and 14;
        // vertices 10 and 12 are at the pole.
        let ends: [GvId; 6] = [10, 11, 12, 10, 13, 14];
        let at = |g: GvId| g == 10 || g == 12;
        let cycles = vec![vec![0, 1], vec![4, 5], vec![2], vec![3]];
        assert_eq!(passing(&cycles, |d| ends[d], at), [0, 2, 3]);
        assert!(passing(&[vec![1, 4, 5]], |d| ends[d], at).is_empty());
        assert!(passing(&[], |d| ends[d], at).is_empty());
    }

    /// Plan 21.D: the middle of the spans' hull; none for no spans or no
    /// length.
    #[test]
    fn the_middle_of_spans_is_their_hulls() {
        assert_eq!(middle(&[[0.25, 1.0], [0.5, 2.25]]), Some(1.25));
        assert_eq!(middle(&[[-1.0, 3.0]]), Some(1.0));
        assert_eq!(middle(&[[1.0, 1.0]]), None);
        assert_eq!(middle(&[]), None);
    }

    use core::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI};

    /// Where the sectors' apex and pole are: on +y, a unit up.
    const APEX: Point3 = Point3::new(0.0, 1.0, 0.0);

    /// A line segment of a profile from `a` to `b`.
    fn line(key: u128, a: (f64, f64), b: (f64, f64)) -> crate::sweep::Segment {
        use crate::geom::{Line2, Point2};
        let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
        crate::sweep::Segment {
            key: crate::sweep::SegmentKey(key),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    }

    /// A closed polygon of lines through `pts` (x the radius, y the
    /// height).
    fn polygon(pts: &[(f64, f64)]) -> Vec<crate::sweep::Segment> {
        let n = pts.len();
        (0..n)
            .map(|i| line(10 + i as u128, pts[i], pts[(i + 1) % n]))
            .collect()
    }

    /// The profile `segments` in the world's xy plane, turned about +y
    /// from 0 to `turn` (plan 22.C).
    fn turned(segments: Vec<crate::sweep::Segment>, turn: f64) -> Body {
        use crate::geom::{Axis, Frame};
        use crate::sweep::{Loop, LoopKey, Profile, ValidProfile, revolve};
        let profile = ValidProfile::new(Profile {
            frame: Frame::WORLD,
            loops: vec![Loop {
                key: LoopKey(1),
                segments,
            }],
        })
        .unwrap();
        let axis = Axis::new(Point3::ORIGIN, Vector3::new(0.0, 1.0, 0.0)).unwrap();
        revolve(OpKey(0x22c0), &profile, axis, 0.0, turn).unwrap().0
    }

    /// A unit ball's octant: the quarter disc from (0, 0) along x, round
    /// the unit circle to (0, 1) and down the axis, turned a quarter.
    fn ball_octant() -> Body {
        use crate::geom::{Circle2, Frame2};
        let f = Frame2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0), true).unwrap();
        let arc = crate::sweep::Segment {
            key: crate::sweep::SegmentKey(11),
            curve: Curve2::Circle2(Circle2::new(f, 1.0).unwrap()),
            t0: 0.0,
            t1: FRAC_PI_2,
        };
        turned(
            vec![
                line(10, (0.0, 0.0), (1.0, 0.0)),
                arc,
                line(12, (0.0, 1.0), (0.0, 0.0)),
            ],
            FRAC_PI_2,
        )
    }

    /// The one face of `b` whose surface passes `test`.
    fn face_on(b: &Body, test: impl Fn(&Surface) -> bool) -> crate::topo::FaceId {
        let found: Vec<_> = b
            .faces()
            .filter(|&f| test(&b.surfaces[b.faces[f].surface]))
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found[0]
    }

    /// Whether a vertex of face `f`'s loops lies at `p`.
    fn check_face_reaches(b: &Body, f: crate::topo::FaceId, p: Point3) -> bool {
        b.face_loops(f).any(|l| {
            b.loop_fins(l).any(|fin| {
                let e = b.fins[fin].edge;
                [b.edges[e].start, b.edges[e].end]
                    .into_iter()
                    .any(|v| b.vertices[v].point.distance(p) < 1e-12)
            })
        })
    }

    /// Face `f` of `b` split, met with a block far off (so the table has
    /// two operands, as every real one does), with a lone vertex added to
    /// its table at each of `points`, as a touch there would leave one
    /// (plan 22.C): a vertex of its own, at a pole or apex when the point
    /// is one. The pieces, and the lone vertices' ids.
    fn split_lone(
        b: &Body,
        f: crate::topo::FaceId,
        points: &[Point3],
    ) -> (Result<Vec<Piece>, Fail>, Vec<GvId>) {
        split_lone_with(b, None, f, points)
    }

    /// [`split_lone`] with `tool` in place of the far block.
    fn split_lone_with(
        b: &Body,
        tool: Option<Body>,
        f: crate::topo::FaceId,
        points: &[Point3],
    ) -> (Result<Vec<Piece>, Fail>, Vec<GvId>) {
        use crate::boolean::table::Gv;
        use std::collections::BTreeSet;
        let far = tool.unwrap_or_else(|| {
            primitive::block(OpKey(9), 0.1, 0.1, 0.1, &at(5.0, 5.0, 5.0))
                .unwrap()
                .0
        });
        let ops = [b.clone(), far];
        // unmetered: a test
        let mut t = build(&ops, &crate::work::Meter::free()).unwrap();
        let face = FaceRef { op: 0, face: f };
        let mut lone = Vec::new();
        for &p in points {
            t.vertices.push(Gv {
                point: p,
                tolerance: LINEAR_RESOLUTION,
                originals: Vec::new(),
                faces: BTreeSet::from([face]),
            });
            let g = t.vertices.len() - 1;
            t.faces
                .get_mut(&face)
                .expect("the face's work")
                .nodes
                .push(g);
            lone.push(g);
        }
        (split(&ops, &t, face), lone)
    }

    /// Plan 22.C's sectors: a cone's quarter, turned from a triangle on
    /// its axis, has one face on the cone whose loop runs through the
    /// apex; a unit ball's octant has one on the sphere through its pole;
    /// neither face winds round its surface.
    #[test]
    fn turned_sectors_reach_their_apex_and_pole() {
        let cone = turned(polygon(&[(0.0, 0.0), (0.5, 0.0), (0.0, 1.0)]), FRAC_PI_2);
        let f = face_on(&cone, |s| matches!(s, Surface::Cone(_)));
        assert!(check_face_reaches(&cone, f, APEX));
        let ball = ball_octant();
        let g = face_on(&ball, |s| matches!(s, Surface::Sphere(_)));
        assert!(check_face_reaches(&ball, g, APEX));
        let (pieces, lone) = split_lone(&cone, f, &[]);
        assert!(lone.is_empty());
        assert_eq!(pieces.unwrap().len(), 1);
    }

    /// Plan 22.C (#948): a cone's quarter with a lone vertex at its apex.
    /// The cone has no closed genus and its face winds nowhere, so the
    /// point just inside the apex that `group` places a pole by (on the
    /// line `across` finds, in the widest gap, outside the quarter) lies
    /// in no piece, and `pole_piece` runs. The face's own loop passes the
    /// apex, so the vertex goes to that cycle's piece.
    #[test]
    fn a_lone_apex_goes_to_the_one_cycle_passing_it() {
        let s = turned(polygon(&[(0.0, 0.0), (0.5, 0.0), (0.0, 1.0)]), FRAC_PI_2);
        let f = face_on(&s, |x| matches!(x, Surface::Cone(_)));
        let (pieces, lone) = split_lone(&s, f, &[APEX]);
        let pieces = pieces.expect("split");
        assert_eq!(pieces.len(), 1);
        assert!(pieces[0].loops.contains(&Boundary::Lone(lone[0])));
        assert!(
            pieces[0]
                .loops
                .iter()
                .any(|l| matches!(l, Boundary::Arcs(_)))
        );
    }

    /// Plan 22.C (#948): a cone's quarter stopping 5e-7 below its apex
    /// (its top corners 5.6e-7 from it, beyond a pole's reach of 4e-8),
    /// with a lone vertex at the apex. No cycle passes the apex, so
    /// `pole_piece` takes the point 1e-6 inside the apex on the line
    /// through the middle of the span the face's own cycles cover (a
    /// quarter turn, so an eighth), which lies in the face.
    #[test]
    fn a_lone_apex_no_cycle_passes_goes_to_the_middle_of_their_span() {
        let top = 1.0 - 5e-7;
        let s = turned(
            polygon(&[(0.0, 0.0), (0.5, 0.0), (0.5 * (1.0 - top), top), (0.0, top)]),
            FRAC_PI_2,
        );
        let f = face_on(&s, |x| matches!(x, Surface::Cone(_)));
        assert!(!check_face_reaches(&s, f, APEX));
        let (pieces, lone) = split_lone(&s, f, &[APEX]);
        let pieces = pieces.expect("split");
        assert_eq!(pieces.len(), 1);
        assert!(pieces[0].loops.contains(&Boundary::Lone(lone[0])));
    }

    /// A half turn about +y of a profile whose top side is a quadratic
    /// NURBS from (0.5, 0) to the axis at [`APEX`]: one face on a surface
    /// of revolution, with no closed genus, whose loop runs through the
    /// pole the profile makes there.
    fn turned_bow() -> Body {
        use crate::geom::{KnotVector, NurbsCurve2};
        let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let bow = Curve2::Nurbs2(std::sync::Arc::new(
            NurbsCurve2::new(
                k,
                vec![
                    Point2::new(0.5, 0.0),
                    Point2::new(0.4, 0.7),
                    Point2::new(0.0, 1.0),
                ],
                None,
            )
            .unwrap(),
        ));
        let top = crate::sweep::Segment {
            key: crate::sweep::SegmentKey(11),
            curve: bow,
            t0: 0.0,
            t1: 1.0,
        };
        turned(
            vec![
                line(10, (0.0, 0.0), (0.5, 0.0)),
                top,
                line(12, (0.0, 1.0), (0.0, 0.0)),
            ],
            PI,
        )
    }

    /// Plan 22.C (#948): [`turned_bow`]'s face cut along one meridian, a
    /// third of the way round, by a block's side through the axis. Its
    /// two pieces both pass the pole, so a lone vertex there belongs to
    /// neither: the point `group` places it by lies in no piece (no closed
    /// genus, no winding cycle), and `pole_piece` answers `None`, so the
    /// face doesn't split. Without the vertex it splits in two.
    ///
    /// Plan 22.C asked for a cone's half here. A cone's apex can't be
    /// split with an arc ending at it: the darts' directions there all run
    /// along v in the parameter plane, so `slots` can't order the face's
    /// two boundary rulings and refuses before any grouping. A surface of
    /// revolution's pole is ordered along the pole's line instead.
    #[test]
    fn two_cycles_passing_a_lone_apex_place_it_nowhere() {
        let s = turned_bow();
        let f = face_on(&s, |x| matches!(x, Surface::Revolution(_)));
        assert!(check_face_reaches(&s, f, APEX));
        let y = Vector3::new(0.0, 1.0, 0.0).normalize().unwrap();
        let block = || {
            primitive::block(
                OpKey(9),
                2.0,
                3.0,
                4.0,
                &Rigid::rotation(y, -FRAC_PI_6).then_after(&at(-2.0, -1.0, -2.0)),
            )
            .unwrap()
            .0
        };
        let (pieces, _) = split_lone_with(&s, Some(block()), f, &[]);
        assert_eq!(pieces.expect("split").len(), 2);
        let (pieces, _) = split_lone_with(&s, Some(block()), f, &[APEX]);
        assert!(pieces.is_err(), "{pieces:?}");
    }

    /// Plan 22.C (#948), Step 3b: a unit ball's octant with a lone vertex
    /// at its pole. A sphere has closed genus 0 and the face winds
    /// nowhere, so the point `group` places the pole by (outside the
    /// octant) lies in the region outside every outer boundary. One cycle
    /// passes the pole, so the vertex goes to its piece, and the region
    /// outside, left empty, is no piece.
    #[test]
    fn a_lone_pole_the_rest_would_take_goes_to_the_cycle_passing_it() {
        let s = ball_octant();
        let f = face_on(&s, |x| matches!(x, Surface::Sphere(_)));
        let (pieces, lone) = split_lone(&s, f, &[APEX]);
        let pieces = pieces.expect("split");
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert!(pieces[0].loops.contains(&Boundary::Lone(lone[0])));
        assert!(
            pieces[0]
                .loops
                .iter()
                .any(|l| matches!(l, Boundary::Arcs(_)))
        );
    }

    /// STC 10 #3044's sphere faces (#658, census VI, plan 21.D): its
    /// working body at the rung that refused (rung 2's narrowed retry),
    /// met at the pairs the re-trim meets them in, with the held seams it
    /// meets them along (built from the input body's edges as the re-trim
    /// builds them). Each face holds a lone vertex (a touch on its
    /// equator) and a slit: an arc inside it, walked both ways, ending at
    /// a tolerant vertex within reach of a pole, so the slit lifts as a
    /// winding cycle. It splits, and each lone vertex lies in exactly one
    /// piece with a boundary of its own (never alone in the region
    /// outside every outer boundary).
    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "slow in a debug build: CI runs it in release"
    )]
    fn stc_10s_balls_split_with_slits_to_their_poles() {
        use crate::boolean::table::{Scope, build_seamed};
        use crate::intersect::{SeamKind, Seams};
        use crate::topo::{EdgeId, FaceId, Id};
        use std::collections::BTreeSet;
        let input = crate::codec::decode_body(include_bytes!(
            "../../tests/data/nist_stc_10_pole_input.body"
        ))
        .unwrap();
        let work = crate::codec::decode_body(include_bytes!(
            "../../tests/data/nist_stc_10_pole_work.body"
        ))
        .unwrap();
        let mut spheres = Vec::new();
        let mut pairs = BTreeSet::new();
        let mut held = Vec::new();
        let face = |s: &str| FaceId::from_index(s.parse().unwrap());
        for line in include_str!("../../tests/data/nist_stc_10_pole_pairs.txt").lines() {
            let line = line.split('#').next().unwrap().trim();
            match line.split_whitespace().collect::<Vec<_>>().as_slice() {
                [] => {}
                ["sphere", f] => spheres.push(face(f)),
                ["seam", e, a, b, kind, stopped] => {
                    let kind = match *kind {
                        "Frontier" => SeamKind::Frontier,
                        "Fixed" => SeamKind::Fixed,
                        "Running" => SeamKind::Running,
                        _ => panic!("{line}"),
                    };
                    let e = EdgeId::from_index(e.parse().unwrap());
                    held.push((e, face(a), face(b), kind, *stopped == "true"));
                }
                [a, b] => {
                    let (a, b) = (face(a), face(b));
                    pairs.insert((a.min(b), a.max(b)));
                }
                _ => panic!("{line}"),
            }
        }
        assert_eq!(spheres.len(), 2);
        // The seams as `WorkBody::seams` makes them, at the pairs met.
        let mut seams = Seams::new();
        for (e, wa, wb, kind, stopped) in held {
            let mut seam =
                crate::tweak::retrim::body::seam_for(&input, e, (&work, wa), (&work, wb), kind)
                    .unwrap();
            seam.stopped = stopped;
            let key = if wa < wb {
                (wa, wb)
            } else {
                seam.pcurves.swap(0, 1);
                (wb, wa)
            };
            if pairs.contains(&key) {
                seams.entry(key).or_default().push(seam);
            }
        }
        assert!(!seams.is_empty());
        let ops = [work];
        // unmetered: a unit test.
        let m = crate::work::Meter::free();
        let t = build_seamed(&ops, Scope::Pairs(&pairs), &seams, &m).unwrap();
        for f in spheres {
            let f = FaceRef { op: 0, face: f };
            let w = &t.faces[&f];
            let mut lone = w.nodes.clone();
            lone.extend(w.loops.iter().filter_map(|l| match l {
                Boundary::Lone(g) => Some(*g),
                Boundary::Arcs(_) => None,
            }));
            assert!(!lone.is_empty(), "{f:?} holds no lone vertex");
            let pieces = split(&ops, &t, f).unwrap_or_else(|e| panic!("{f:?}: {e:?}"));
            for g in lone {
                let holding: Vec<&Piece> = pieces
                    .iter()
                    .filter(|p| p.loops.contains(&Boundary::Lone(g)))
                    .collect();
                assert_eq!(holding.len(), 1, "{f:?}: lone {g} in {holding:?}");
                assert!(
                    holding[0]
                        .loops
                        .iter()
                        .any(|l| matches!(l, Boundary::Arcs(_))),
                    "{f:?}: lone {g} alone in the region outside the face"
                );
            }
        }
    }
}
