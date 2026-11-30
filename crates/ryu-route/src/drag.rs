//! A track's segment dragged (design 1036, ryueda 8.B): moved across
//! itself, its neighbours rejoined by legs; the track's ends never move.

use ryu_board::geom::{Point, orient};

use crate::leg::{Corners, Posture, leg};

/// `n / d` rounded half away from zero (`d` > 0).
fn div_round(n: i128, d: i128) -> i128 {
    if n >= 0 {
        (2 * n + d) / (2 * d)
    } else {
        -((-2 * n + d) / (2 * d))
    }
}

/// `pts` with segment `k` moved by `d` across itself (`d`'s part along
/// the segment dropped), its neighbours rejoined by legs; `None` when
/// there is no segment `k` or it has no length.
pub fn drag(pts: &[Point], k: usize, d: (i64, i64)) -> Option<Vec<Point>> {
    if k + 1 >= pts.len() {
        return None;
    }
    let (a, b) = (pts[k], pts[k + 1]);
    let (sx, sy) = ((b.x - a.x) as i128, (b.y - a.y) as i128);
    let l2 = sx * sx + sy * sy;
    if l2 == 0 {
        return None;
    }
    let dot = d.0 as i128 * sx + d.1 as i128 * sy;
    let (px, py) = (
        (d.0 as i128 - div_round(dot * sx, l2)) as i64,
        (d.1 as i128 - div_round(dot * sy, l2)) as i64,
    );
    let (pa, pb) = (
        Point::new(a.x + px, a.y + py),
        Point::new(b.x + px, b.y + py),
    );
    let last = pts.len() - 1;
    let head_end = if k == 0 { pts[0] } else { pts[k - 1] };
    let tail_start = if k + 1 == last { pts[last] } else { pts[k + 2] };
    let mut out: Vec<Point> = pts[..k.max(1)].to_vec();
    out.extend(
        leg(head_end, pa, Posture::Diagonal, Corners::Deg45)
            .into_iter()
            .skip(1),
    );
    out.push(pb);
    out.extend(
        leg(pb, tail_start, Posture::Straight, Corners::Deg45)
            .into_iter()
            .skip(1),
    );
    out.extend(pts[(k + 3).min(pts.len())..].iter().copied());
    out.dedup();
    // Points on a line with their neighbours go.
    let mut i = 1;
    while i + 1 < out.len() {
        if orient(out[i - 1], out[i], out[i + 1]) == 0 {
            out.remove(i);
        } else {
            i += 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;

    #[test]
    fn a_middle_segment_moves_across_itself_and_its_neighbours_rejoin() {
        let pts = [
            P::new(0, 0),
            P::new(2_000_000, 0),
            P::new(8_000_000, 0),
            P::new(10_000_000, 0),
        ];
        // Along the segment is dropped: only the 0.5 mm across it counts,
        // and the neighbours rejoin at 45°.
        let got = drag(&pts, 1, (700_000, 500_000)).unwrap();
        assert_eq!(
            got,
            [
                P::new(0, 0),
                P::new(500_000, 500_000),
                P::new(9_500_000, 500_000),
                P::new(10_000_000, 0)
            ]
        );
        assert_eq!(
            (got[0], *got.last().unwrap()),
            (pts[0], pts[3]),
            "the ends stay"
        );
        assert!(got.iter().any(|p| p.y == 500_000), "{got:?}");
        assert!(
            got.windows(2).all(|s| crate::leg::octilinear(s[0], s[1])),
            "{got:?}"
        );
    }

    #[test]
    fn the_first_segment_keeps_the_tracks_start() {
        let pts = [P::new(0, 0), P::new(10_000_000, 0)];
        let got = drag(&pts, 0, (0, 1_000_000)).unwrap();
        assert_eq!((got[0], *got.last().unwrap()), (pts[0], pts[1]));
        assert!(got.iter().any(|p| p.y == 1_000_000), "{got:?}");
        assert!(
            got.windows(2).all(|s| crate::leg::octilinear(s[0], s[1])),
            "{got:?}"
        );
        assert!(drag(&pts, 1, (0, 1)).is_none(), "no segment 1");
    }
}
