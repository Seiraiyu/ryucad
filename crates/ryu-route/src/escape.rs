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
}
