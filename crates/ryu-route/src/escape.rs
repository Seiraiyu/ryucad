//! Escape patterns (ryueda 17.C, design 1358): a footprint's pad array
//! recognised from its pads' centres and sizes, never from its name, and
//! a via site proposed for each pad. A site is only a proposal: the
//! caller judges each one as it judges any via, and a pad whose site
//! fails falls back to its own site finder.
//!
//! Everything is in the part's own frame (unrotated, any origin), in
//! integer nanometres: no float, no root.

use ryu_board::geom::{Nm, Point};

/// Pad centres this close along an axis share a row or a column: rotated
/// footprints round to the nanometre.
pub const SAME_NM: Nm = 10_000;
/// A pad at least this many times the median pad's area is a large pad
/// (an exposed or thermal pad): no pattern site, and it takes no part in
/// recognising the array.
pub const LARGE_FACTOR: i128 = 4;

/// The kind of pad array a footprint has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Array {
    /// Two rows (SOIC, TSSOP, SOT, a two-pad passive): dogbones outward,
    /// staggered on alternate pads where the pitch is tight.
    TwoRows,
    /// Pads round four sides (QFN, QFP): outward dogbones staggered in
    /// two rings.
    Quad,
    /// A full lattice (BGA, LGA): quadrant dogbones, the outer two rings
    /// escaping on their own layer.
    Grid,
    /// Anything else (a Tag-Connect's legs, a connector): no pattern.
    Irregular,
}

impl Array {
    pub fn name(self) -> &'static str {
        match self {
            Array::TwoRows => "two_rows",
            Array::Quad => "quad",
            Array::Grid => "grid",
            Array::Irregular => "irregular",
        }
    }
}

/// A pad in the part's frame: its centre and half its extent along x
/// and y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pad {
    pub at: Point,
    pub half: [Nm; 2],
}

/// Which way a site goes from its pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// The recognised array's pattern (outward).
    Pattern,
    /// Straight out from the part's centre along the pad's larger
    /// offset, no recognition and no stagger.
    Out,
    /// The same, inward.
    In,
}

/// What the pattern proposes for one pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    /// A via here, in the part's frame.
    Via(Point),
    /// A grid's outer two rings: it can escape on its own layer between
    /// the balls, so it needs a via only for a plane.
    Surface(Point),
    /// No pattern site (a large pad, an irregular array): the caller's
    /// site finder.
    Find,
}

/// The vias' size and spacing a pattern keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    /// The via's diameter.
    pub via: Nm,
    /// What the via keeps from the pad it serves's copper, and from the
    /// next via: the net's clearance.
    pub gap: Nm,
    /// Offsets are rounded up to this (the routing grid).
    pub grid: Nm,
}

fn area(p: &Pad) -> i128 {
    p.half[0] as i128 * p.half[1] as i128
}

/// Which pads are large: at least [`LARGE_FACTOR`] times the median
/// pad's area (the median of all pads, so one pad alone is never large).
pub fn large(pads: &[Pad]) -> Vec<bool> {
    if pads.len() < 3 {
        return vec![false; pads.len()];
    }
    let mut a: Vec<i128> = pads.iter().map(area).collect();
    a.sort_unstable();
    let median = a[a.len() / 2];
    pads.iter()
        .map(|p| median > 0 && area(p) >= LARGE_FACTOR * median)
        .collect()
}

/// The rows of `vals`: sorted, each the first value of a run whose
/// neighbours are within [`SAME_NM`].
fn rows(vals: impl Iterator<Item = Nm>) -> Vec<Nm> {
    let mut v: Vec<Nm> = vals.collect();
    v.sort_unstable();
    let mut out: Vec<Nm> = Vec::new();
    let mut last: Option<Nm> = None;
    for x in v {
        if last.is_none_or(|l| x - l > SAME_NM) {
            out.push(x);
        }
        last = Some(x);
    }
    out
}

/// The row `v` falls in (its index in `rows`).
fn row_of(rows: &[Nm], v: Nm) -> usize {
    rows.iter().rposition(|&r| v >= r - SAME_NM).unwrap_or(0)
}

/// The array the small pads make.
pub fn classify(pads: &[Pad]) -> Array {
    let big = large(pads);
    let small: Vec<&Pad> = pads
        .iter()
        .zip(&big)
        .filter(|(_, b)| !**b)
        .map(|(p, _)| p)
        .collect();
    if small.len() < 2 {
        return Array::Irregular;
    }
    let xs = rows(small.iter().map(|p| p.at.x));
    let ys = rows(small.iter().map(|p| p.at.y));
    let on_side = |p: &Pad| {
        let (cx, cy) = (row_of(&xs, p.at.x), row_of(&ys, p.at.y));
        [cx == 0, cx + 1 == xs.len(), cy == 0, cy + 1 == ys.len()]
    };
    if xs.len() >= 3 && ys.len() >= 3 {
        let sides: Vec<[bool; 4]> = small.iter().map(|p| on_side(p)).collect();
        if sides.iter().any(|s| !s.iter().any(|x| *x)) {
            return Array::Grid;
        }
        let per_side: [usize; 4] = std::array::from_fn(|k| sides.iter().filter(|s| s[k]).count());
        if per_side.iter().all(|&c| c >= 2) {
            return Array::Quad;
        }
        return Array::Irregular;
    }
    if xs.len() == 2 || ys.len() == 2 {
        return Array::TwoRows;
    }
    Array::Irregular
}

/// `v` rounded up to `grid`.
fn up(v: Nm, grid: Nm) -> Nm {
    let g = grid.max(1);
    (v + g - 1).div_euclid(g) * g
}

/// The dogbone's offset from a pad along one axis: half the pad, the
/// gap and half the via, rounded up to the grid.
fn dogbone(half: Nm, s: &Sizes) -> Nm {
    up(half + s.gap + s.via.div_euclid(2) + s.via % 2, s.grid)
}

/// The centre of the pads' box, rounded down.
fn centre(pads: &[&Pad]) -> Point {
    let x0 = pads.iter().map(|p| p.at.x).min().unwrap_or(0);
    let x1 = pads.iter().map(|p| p.at.x).max().unwrap_or(0);
    let y0 = pads.iter().map(|p| p.at.y).min().unwrap_or(0);
    let y1 = pads.iter().map(|p| p.at.y).max().unwrap_or(0);
    Point::new((x0 + x1).div_euclid(2), (y0 + y1).div_euclid(2))
}

fn sign(v: Nm) -> Nm {
    if v < 0 { -1 } else { 1 }
}

/// A pad's site straight out from `c` (or in, with `k` = -1) along its
/// larger offset; the x axis wins a tie.
fn straight(p: &Pad, c: Point, k: Nm, s: &Sizes) -> Point {
    let (dx, dy) = (p.at.x - c.x, p.at.y - c.y);
    if dx.abs() >= dy.abs() {
        Point::new(p.at.x + k * sign(dx) * dogbone(p.half[0], s), p.at.y)
    } else {
        Point::new(p.at.x, p.at.y + k * sign(dy) * dogbone(p.half[1], s))
    }
}

/// Each pad's proposed site, in `pads`' order, and the array recognised
/// (`Irregular` for `Out` and `In`, which recognise nothing).
pub fn sites(pads: &[Pad], dir: Direction, s: &Sizes) -> (Array, Vec<Site>) {
    let big = large(pads);
    let small: Vec<&Pad> = pads
        .iter()
        .zip(&big)
        .filter(|(_, b)| !**b)
        .map(|(p, _)| p)
        .collect();
    let c = centre(&small);
    let k = match dir {
        Direction::In => -1,
        _ => 1,
    };
    if dir != Direction::Pattern {
        let out = pads
            .iter()
            .zip(&big)
            .map(|(p, b)| {
                if *b {
                    Site::Find
                } else {
                    Site::Via(straight(p, c, k, s))
                }
            })
            .collect();
        return (Array::Irregular, out);
    }
    let array = classify(pads);
    let xs = rows(small.iter().map(|p| p.at.x));
    let ys = rows(small.iter().map(|p| p.at.y));
    // A tight row staggers: its alternate pads go a via and a gap further.
    let ring = up(s.via + s.gap, s.grid);
    let pitch = |along: &mut Vec<Nm>| -> Nm {
        along.sort_unstable();
        along
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|d| *d > SAME_NM)
            .min()
            .unwrap_or(Nm::MAX)
    };
    let out = pads
        .iter()
        .zip(&big)
        .map(|(p, b)| {
            if *b {
                return Site::Find;
            }
            let (cx, cy) = (row_of(&xs, p.at.x), row_of(&ys, p.at.y));
            match array {
                Array::Irregular => Site::Find,
                Array::TwoRows | Array::Quad => {
                    // The side: the row (two rows by x) or the box's edge
                    // it lies on; a corner pad of a quad goes diagonally.
                    let by_x = if array == Array::TwoRows {
                        xs.len() == 2
                    } else {
                        cx == 0 || cx + 1 == xs.len()
                    };
                    let by_y = if array == Array::TwoRows {
                        !by_x
                    } else {
                        cy == 0 || cy + 1 == ys.len()
                    };
                    // The pads beside it on its side, and its place among them.
                    let mates: Vec<&&Pad> = small
                        .iter()
                        .filter(|q| {
                            if by_x && !by_y {
                                row_of(&xs, q.at.x) == cx
                            } else {
                                row_of(&ys, q.at.y) == cy
                            }
                        })
                        .collect();
                    let along = |q: &Pad| if by_x && !by_y { q.at.y } else { q.at.x };
                    let mut a: Vec<Nm> = mates.iter().map(|q| along(q)).collect();
                    let tight = pitch(&mut a) < ring;
                    let nth = a
                        .iter()
                        .position(|&v| (v - along(p)).abs() <= SAME_NM)
                        .unwrap_or(0);
                    let extra = if tight && nth % 2 == 1 { ring } else { 0 };
                    let mut at = p.at;
                    if by_x {
                        at.x += sign(p.at.x - c.x) * (dogbone(p.half[0], s) + extra);
                    }
                    if by_y {
                        at.y += sign(p.at.y - c.y) * (dogbone(p.half[1], s) + extra);
                    }
                    Site::Via(at)
                }
                Array::Grid => {
                    let px = pitch(&mut xs.clone());
                    let py = pitch(&mut ys.clone());
                    let at = Point::new(
                        p.at.x + sign(p.at.x - c.x) * px.div_euclid(2),
                        p.at.y + sign(p.at.y - c.y) * py.div_euclid(2),
                    );
                    let edge = |i: usize, n: usize| i < 2 || i + 2 >= n;
                    if edge(cx, xs.len()) || edge(cy, ys.len()) {
                        Site::Surface(at)
                    } else {
                        Site::Via(at)
                    }
                }
            }
        })
        .collect();
    (array, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Sizes = Sizes {
        via: 600_000,
        gap: 200_000,
        grid: 50_000,
    };

    fn pad(x: Nm, y: Nm, hx: Nm, hy: Nm) -> Pad {
        Pad {
            at: Point::new(x, y),
            half: [hx, hy],
        }
    }

    /// An SOIC-8: two columns at x = ±2.7 mm, pitch 1.27 mm.
    fn soic8() -> Vec<Pad> {
        let mut v = Vec::new();
        for k in 0..4 {
            v.push(pad(-2_700_000, 1_905_000 - k * 1_270_000, 775_000, 300_000));
        }
        for k in 0..4 {
            v.push(pad(2_700_000, -1_905_000 + k * 1_270_000, 775_000, 300_000));
        }
        v
    }

    /// A QFN of `n` pads a side at `pitch`, with an exposed pad.
    fn qfn(n: i64, pitch: Nm) -> Vec<Pad> {
        let span = (n - 1) * pitch;
        let edge = 3_450_000;
        let mut v = Vec::new();
        for k in 0..n {
            let t = -span / 2 + k * pitch;
            v.push(pad(-edge, t, 437_500, 100_000));
            v.push(pad(t, -edge, 100_000, 437_500));
            v.push(pad(edge, t, 437_500, 100_000));
            v.push(pad(t, edge, 100_000, 437_500));
        }
        v.push(pad(0, 0, 1_600_000, 1_600_000));
        v
    }

    /// A BGA of `n` × `n` balls at 0.8 mm.
    fn bga(n: i64) -> Vec<Pad> {
        let mut v = Vec::new();
        for i in 0..n {
            for j in 0..n {
                v.push(pad(i * 800_000, j * 800_000, 200_000, 200_000));
            }
        }
        v
    }

    #[test]
    fn arrays_are_recognised_from_their_pads() {
        assert_eq!(classify(&soic8()), Array::TwoRows);
        // A SOT-23-5: three pads on one side, two on the other.
        let sot = vec![
            pad(-1_100_000, -950_000, 500_000, 300_000),
            pad(-1_100_000, 0, 500_000, 300_000),
            pad(-1_100_000, 950_000, 500_000, 300_000),
            pad(1_100_000, -950_000, 500_000, 300_000),
            pad(1_100_000, 950_000, 500_000, 300_000),
        ];
        assert_eq!(classify(&sot), Array::TwoRows);
        // A two-pad passive, side by side in y.
        assert_eq!(
            classify(&[
                pad(0, -800_000, 500_000, 400_000),
                pad(0, 800_000, 500_000, 400_000)
            ]),
            Array::TwoRows
        );
        assert_eq!(classify(&qfn(14, 400_000)), Array::Quad);
        assert_eq!(classify(&bga(6)), Array::Grid);
        // Three scattered pads: no pattern.
        assert_eq!(
            classify(&[
                pad(0, 0, 300_000, 300_000),
                pad(1_000_000, 2_000_000, 300_000, 300_000),
                pad(3_000_000, 700_000, 300_000, 300_000),
            ]),
            Array::Irregular
        );
        assert_eq!(classify(&[pad(0, 0, 1, 1)]), Array::Irregular);
    }

    #[test]
    fn a_large_pad_is_found_not_patterned() {
        let q = qfn(14, 400_000);
        let big = large(&q);
        assert_eq!(big.iter().filter(|b| **b).count(), 1);
        assert!(big[q.len() - 1]);
        let (_, s) = sites(&q, Direction::Pattern, &S);
        assert_eq!(s[q.len() - 1], Site::Find);
    }

    #[test]
    fn two_rows_dogbone_outward_without_stagger_when_the_pitch_allows() {
        let p = soic8();
        let (a, s) = sites(&p, Direction::Pattern, &S);
        assert_eq!(a, Array::TwoRows);
        // 0.775 + 0.2 + 0.3 = 1.275 mm, up to the grid: 1.3 mm out.
        assert_eq!(s[0], Site::Via(Point::new(-4_000_000, 1_905_000)));
        assert_eq!(s[4], Site::Via(Point::new(4_000_000, -1_905_000)));
        // 1.27 mm is room for a via and its gap: no stagger.
        assert!(
            s.iter()
                .all(|x| matches!(x, Site::Via(v) if v.x.abs() == 4_000_000))
        );
    }

    #[test]
    fn a_tight_quad_staggers_alternate_pads_a_ring_out() {
        let q = qfn(14, 400_000);
        let (a, s) = sites(&q, Direction::Pattern, &S);
        assert_eq!(a, Array::Quad);
        // The left side's first two pads (y ascending): 0.4375 + 0.2 + 0.3
        // = 0.9375, up: 0.95 mm; the next a ring (0.8 mm) further.
        let left: Vec<Nm> = q
            .iter()
            .zip(&s)
            .filter(|(p, _)| p.at.x == -3_450_000 && p.half[0] == 437_500)
            .map(|(_, x)| match x {
                Site::Via(v) => v.x,
                _ => panic!("{x:?}"),
            })
            .collect();
        assert_eq!(left[0], -3_450_000 - 950_000);
        assert_eq!(left[1], -3_450_000 - 950_000 - 800_000);
        assert_eq!(left[2], left[0]);
    }

    #[test]
    fn a_grids_inner_balls_take_quadrant_dogbones_and_its_outer_rings_the_surface() {
        let g = bga(6);
        let (a, s) = sites(&g, Direction::Pattern, &S);
        assert_eq!(a, Array::Grid);
        // Ball (2, 2) is inner (rows 0-1 and 4-5 are the outer two), left
        // of and below the centre (2.0 mm): its via goes half a pitch down
        // and left.
        let k = 2 * 6 + 2;
        assert_eq!(s[k], Site::Via(Point::new(1_200_000, 1_200_000)));
        assert!(matches!(s[0], Site::Surface(_)));
        assert_eq!(
            s.iter().filter(|x| matches!(x, Site::Via(_))).count(),
            4,
            "the 2 × 2 core"
        );
    }

    #[test]
    fn out_and_in_go_straight_from_the_centre() {
        let p = soic8();
        let (a, o) = sites(&p, Direction::Out, &S);
        assert_eq!(a, Array::Irregular);
        assert_eq!(o[0], Site::Via(Point::new(-4_000_000, 1_905_000)));
        let (_, i) = sites(&p, Direction::In, &S);
        assert_eq!(i[0], Site::Via(Point::new(-1_400_000, 1_905_000)));
    }

    #[test]
    fn sites_are_alike_whatever_the_origin() {
        let p = soic8();
        let moved: Vec<Pad> = p
            .iter()
            .map(|q| {
                pad(
                    q.at.x + 10_000_000,
                    q.at.y - 3_000_000,
                    q.half[0],
                    q.half[1],
                )
            })
            .collect();
        let (_, a) = sites(&p, Direction::Pattern, &S);
        let (_, b) = sites(&moved, Direction::Pattern, &S);
        for (x, y) in a.iter().zip(&b) {
            match (x, y) {
                (Site::Via(u), Site::Via(v)) => {
                    assert_eq!((v.x - u.x, v.y - u.y), (10_000_000, -3_000_000))
                }
                _ => panic!("{x:?} {y:?}"),
            }
        }
    }
}
