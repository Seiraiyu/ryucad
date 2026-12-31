//! A board text's own outline (#2331): the polygons its file drew it by, in
//! the font its designer chose, kept in the text ([`Outline`]). The text
//! stays one text, found and edited by its words; it is drawn by its
//! outline while its words, sizes and alignment are the outline's.

use crate::footprint::{Outline, simple};
use crate::symbol::Point as P;
use ryu_board::geom::{Contour, Edge, Point, Region};
use ryu_board::model::Polarity;
use ryu_board::shape::Shape;

/// No outline's point lies further from its text's place.
const FAR: u64 = 1_000_000_000;

/// Why an outline can't be drawn, if it can't.
pub fn fault(o: &Outline) -> Option<&'static str> {
    if o.polygons.is_empty() || o.polygons.iter().any(Vec::is_empty) {
        return Some("it has no polygons, or one without a boundary");
    }
    let mut rings = o.polygons.iter().flatten();
    // Its size first: exact tests on huge coordinates could overflow.
    if (rings.clone().flatten().flatten()).any(|v| v.unsigned_abs() > FAR) {
        return Some("a point is more than a metre from the text's place");
    }
    rings
        .any(|r| !simple(r))
        .then_some("a ring has fewer than three points, or crosses itself")
}

/// The outline as filled regions in the text's own frame.
pub fn shape(o: &Outline) -> Option<Shape> {
    if fault(o).is_some() {
        return None;
    }
    let contour = |r: &Vec<P>| {
        let at = |i: usize| Point::new(r[i % r.len()][0], r[i % r.len()][1]);
        Contour::new((0..r.len()).map(|i| Edge::line(at(i), at(i + 1))).collect())
            .ok()
            .map(super::outline::ccw)
    };
    let mut regions = Vec::new();
    for p in &o.polygons {
        let mut rings = p.iter().map(contour);
        let outer = rings.next()??;
        let holes = rings
            .map(|c: Option<Contour>| Some(c?.reversed()))
            .collect::<Option<_>>()?;
        regions.push(Region { outer, holes });
    }
    Some(Shape::regions(Polarity::Positive, regions))
}

/// A polygon drawn as one ring, each hole joined to it by a bridge walked
/// there and back, as its boundary and its holes.
pub fn unbridged(points: &[P]) -> Vec<Vec<P>> {
    let mut ring = points.to_vec();
    ring.dedup();
    while ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    let mut holes = Vec::new();
    // The shortest walk between a bridge's two crossings holds no other
    // bridge, so it is a hole.
    loop {
        let mut last: std::collections::BTreeMap<P, Vec<usize>> = Default::default();
        let mut best: Option<(usize, usize)> = None;
        for (j, p) in ring.iter().enumerate() {
            // `a b … b a`: b's first place, and this b's.
            if let Some(next) = ring.get((j + 1) % ring.len())
                && let Some(firsts) = last.get(p)
            {
                for &i in firsts {
                    if i > 0 && ring[i - 1] == *next && best.is_none_or(|(a, b)| j - i < b - a) {
                        best = Some((i, j));
                    }
                }
            }
            last.entry(*p).or_default().push(j);
        }
        let Some((i, j)) = best else { break };
        // b … b loses its last b; the ring loses all of it and one a.
        let hole: Vec<P> = ring[i..j].to_vec();
        if j + 1 < ring.len() {
            ring.drain(i..=j + 1);
        } else {
            // The second `a` is the ring's first point.
            ring.truncate(i);
            ring.remove(0);
        }
        if hole.len() > 2 {
            holes.push(hole);
        }
    }
    let mut out = vec![ring];
    out.append(&mut holes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: i64, y: i64, s: i64) -> Vec<P> {
        vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]]
    }

    fn area(r: &[P]) -> i64 {
        let n = r.len();
        (0..n)
            .map(|i| r[i][0] * r[(i + 1) % n][1] - r[(i + 1) % n][0] * r[i][1])
            .sum::<i64>()
            .abs()
    }

    /// An `8`: a boundary with two holes, each by its own bridge or the
    /// second by one from the first, wherever the list starts.
    #[test]
    fn bridges_come_out_as_holes() {
        let plain = square(0, 0, 100);
        assert_eq!(unbridged(&plain), std::slice::from_ref(&plain));
        let own: Vec<P> = [
            &[[0, 0], [100, 0], [100, 100], [50, 100]][..],
            // To the upper hole and back.
            &[[50, 80], [30, 80], [30, 60], [50, 60], [50, 80], [50, 100]],
            &[[0, 100], [0, 20]],
            // To the lower hole and back.
            &[[30, 20], [50, 20], [50, 40], [30, 40], [30, 20], [0, 20]],
        ]
        .concat();
        let chained: Vec<P> = [
            &[[0, 0], [100, 0], [100, 100], [50, 100]][..],
            &[[50, 80], [30, 80], [30, 60]],
            // From the upper hole to the lower.
            &[[30, 40], [30, 20], [50, 20], [50, 40], [30, 40], [30, 60]],
            &[[50, 60], [50, 80], [50, 100], [0, 100]],
        ]
        .concat();
        for list in [own, chained] {
            for turn in 0..list.len() {
                let mut l = list.clone();
                l.rotate_left(turn);
                let got = unbridged(&l);
                let mut areas: Vec<i64> = got.iter().map(|r| area(r)).collect();
                areas.sort_unstable();
                assert_eq!(areas, [800, 800, 20_000], "{turn} {got:?}");
                assert!(got.iter().all(|r| simple(r)), "{turn} {got:?}");
            }
        }
    }

    #[test]
    fn an_outline_that_cant_be_drawn_says_why() {
        let of = |polygons| Outline {
            text: "O".into(),
            size_nm: [1_000_000; 2],
            thickness_nm: 0,
            justify: None,
            polygons,
        };
        let good = of(vec![vec![square(0, 0, 100), square(20, 20, 40)]]);
        assert_eq!(fault(&good), None);
        assert_eq!(shape(&good).unwrap().parts.len(), 1);
        for bad in [
            vec![],
            vec![vec![]],
            vec![vec![vec![[0, 0], [1, 1]]]],
            vec![vec![vec![[0, 0], [10, 10], [10, 0], [0, 10]]]],
            vec![vec![square(0, 0, i64::MAX / 4)]],
        ] {
            let o = of(bad);
            assert!(fault(&o).is_some() && shape(&o).is_none(), "{o:?}");
        }
    }
}
