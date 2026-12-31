//! Necking down (ryueda 16.F): where a route at its full width is
//! refused, the same route at the neck width, widened back to the full
//! width wherever that clears, so the narrow stretches are only where the
//! full width can't pass; refused when they come to more than the neck's
//! length. Without a neck nothing here runs, and a route is what
//! [`route`] makes, bit for bit.

use ryu_board::geom::{Edge, Nm, Point};

use crate::corner::Op;
use crate::pair::{PairAsk, PairRouted, route_pair};
use crate::route::{Ask, Routed, Run, route};
use crate::walk::{Refusal, collisions, seg_len};
use crate::world::{Clearances, Obstacles};

/// How narrow a track may neck, and for how long in all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Neck {
    pub width: Nm,
    pub length_max: Nm,
}

/// The shortest stretch judged on its own: a narrow stretch is found to
/// within this of where the full width stops clearing.
pub const PIECE: Nm = 25_000;

/// [`route`] of `ask`; when it is refused and `neck` is narrower than a
/// layer's width, the route at the neck width with its runs widened back
/// where they clear ([`widen`]), if its narrow stretches come to at most
/// `neck.length_max`. The full-width refusal otherwise. A neck route that
/// shoves anything, or has an arc, isn't taken.
pub fn route_necked<K: Clone + Ord>(
    ask: &Ask,
    neck: Option<Neck>,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Result<Routed<K>, Refusal<K>> {
    let refused = match route(ask, obstacles, clearances) {
        Ok(r) => return Ok(r),
        Err(e) => e,
    };
    let Some(neck) = neck.filter(|n| n.width > 0 && ask.width.iter().any(|&w| w > n.width)) else {
        return Err(refused);
    };
    let mut thin = ask.clone();
    thin.width = ask.width.iter().map(|&w| w.min(neck.width)).collect();
    let Ok(narrow) = route(&thin, obstacles, clearances) else {
        return Err(refused);
    };
    if !narrow.shoved.is_empty() {
        return Err(refused);
    }
    let mut runs = Vec::new();
    let mut necked = 0.0;
    for run in &narrow.runs {
        let full = ask.width.get(run.layer).copied().unwrap_or(run.width);
        match widen(run, full, ask.net, obstacles, clearances) {
            Some((pieces, len)) => {
                necked += len;
                runs.extend(pieces);
            }
            None => return Err(refused),
        }
    }
    if necked > neck.length_max as f64 {
        return Err(refused);
    }
    Ok(Routed {
        runs,
        vias: narrow.vias,
        shoved: narrow.shoved,
    })
}

/// How narrow a pair's gap may neck, and for how long in all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairNeck {
    pub gap: Nm,
    pub length_max: Nm,
}

/// [`route_pair`] of `ask`; when it is refused and `neck` is narrower
/// than a layer's gap, the pair at the neck's gap throughout, if neither
/// half is longer than `neck.length_max` and it shoves nothing. Unlike a
/// single net's neck it isn't widened back: a pair is one centreline, so
/// only a pair short enough to run necked in all takes one. The
/// full-gap refusal otherwise.
pub fn route_pair_necked<K: Clone + Ord>(
    ask: &PairAsk,
    neck: Option<PairNeck>,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Result<PairRouted<K>, Refusal<K>> {
    let refused = match route_pair(ask, obstacles, clearances) {
        Ok(r) => return Ok(r),
        Err(e) => e,
    };
    let Some(neck) = neck.filter(|n| n.gap > 0 && ask.gap.iter().any(|&g| g > n.gap)) else {
        return Err(refused);
    };
    let mut thin = ask.clone();
    thin.gap = ask.gap.iter().map(|&g| g.min(neck.gap)).collect();
    let Ok(r) = route_pair(&thin, obstacles, clearances) else {
        return Err(refused);
    };
    let longer = r
        .halves
        .iter()
        .map(|h| {
            h.iter()
                .map(|x| crate::length::edges_f(&x.edges))
                .sum::<f64>()
        })
        .fold(0.0, f64::max);
    if !r.shoved.is_empty() || longer > neck.length_max as f64 {
        return Err(refused);
    }
    Ok(r)
}

/// `run` (at the neck width) as runs at `full` width wherever a full
/// stroke clears, and at its own width elsewhere, in order; and the
/// narrow runs' length. `None` for a run with an arc.
pub fn widen<K: Clone>(
    run: &Run,
    full: Nm,
    net: u32,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Option<(Vec<Run>, f64)> {
    if full <= run.width {
        return Some((vec![run.clone()], 0.0));
    }
    let mut pieces: Vec<(Point, Point, bool, usize)> = Vec::new();
    let mut last: Option<usize> = None;
    for (k, e) in run.edges.iter().enumerate() {
        let Edge::Segment(g) = e else {
            return None;
        };
        let mut one = Vec::new();
        split(
            g.a, g.b, run.layer, net, full, obstacles, clearances, &mut one,
        );
        pieces.extend(one.into_iter().map(|(a, b, wide)| (a, b, wide, k)));
    }
    // One piece a width along each edge: halves of one edge are on it
    // (a midpoint's rounding is under a nanometre off), so each stretch
    // keeps one edge, not a chain of halves.
    let mut merged: Vec<(Point, Point, bool)> = Vec::new();
    for (a, b, wide, k) in pieces {
        match merged.last_mut() {
            Some(m) if m.2 == wide && last == Some(k) && m.1 == a => m.1 = b,
            _ => merged.push((a, b, wide)),
        }
        last = Some(k);
    }
    // Runs of one width, in order.
    let mut out: Vec<Run> = Vec::new();
    let mut narrow = 0.0;
    for (a, b, wide) in merged {
        let width = if wide { full } else { run.width };
        if !wide {
            narrow += seg_len(a, b);
        }
        match out.last_mut() {
            Some(r) if r.width == width && r.pts.last() == Some(&a) => {
                r.ops.push(Op::Line(b));
                r.edges.push(Edge::line(a, b));
                r.pts.push(b);
            }
            _ => out.push(Run {
                layer: run.layer,
                width,
                start: a,
                ops: vec![Op::Line(b)],
                edges: vec![Edge::line(a, b)],
                pts: vec![a, b],
            }),
        }
    }
    Some((out, narrow))
}

/// `a`–`b` as pieces marked wide where a `full` stroke clears: whole when
/// it does, else halved down to [`PIECE`].
#[allow(clippy::too_many_arguments)]
fn split<K: Clone>(
    a: Point,
    b: Point,
    layer: usize,
    net: u32,
    full: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    out: &mut Vec<(Point, Point, bool)>,
) {
    if a == b {
        return;
    }
    if collisions(a, b, layer, net, full, obstacles, clearances).is_empty() {
        out.push((a, b, true));
        return;
    }
    if seg_len(a, b) <= PIECE as f64 {
        out.push((a, b, false));
        return;
    }
    let m = Point::new(a.x + (b.x - a.x) / 2, a.y + (b.y - a.y) / 2);
    split(a, m, layer, net, full, obstacles, clearances, out);
    split(m, b, layer, net, full, obstacles, clearances, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::leg::{Corners, Posture};
    use crate::route::Mode;
    use crate::testing::{Flat, Pads};
    use crate::world::{Blocks, Item};
    use ryu_copper::measure::Body;

    const MM: Nm = 1_000_000;

    /// A fixed pin of another net: a 0.4 mm disc at `x, y`.
    fn pin(key: u32, x: Nm, y: Nm) -> Item<u32> {
        Item {
            key,
            net: Some(9),
            layer: 0,
            fixed: true,
            blocks: Blocks::All,
            body: Body::stroke(Point::new(x, y), Point::new(x, y), 400_000),
        }
    }

    /// Two pins 0.95 mm apart (centres) across y = 0, at x = 5 mm: a
    /// 0.55 mm gap, which 0.1 mm clearance each side leaves 0.35 mm of.
    fn gate() -> Pads {
        Pads(vec![pin(1, 5 * MM, 475_000), pin(2, 5 * MM, -475_000)])
    }

    fn ask(width: Nm) -> Ask {
        Ask {
            net: 1,
            from: Point::new(0, 0),
            to: Point::new(10 * MM, 0),
            layer: 0,
            steps: vec![],
            corners: Corners::Deg45,
            posture: Posture::Straight,
            radius: 0,
            width: vec![width; 2],
            via_diameter: 600_000,
            grid: 50_000,
            via_search: 2 * MM,
            sides: Vec::new(),
            detour_factor: 3,
            mode: Mode::Strict,
            caps: crate::shove::Caps::DEFAULT,
            via_prefer: None,
        }
    }

    #[test]
    fn a_neck_passes_a_gap_the_full_width_cant() {
        let w = gate();
        let c = Flat(100_000);
        assert!(route(&ask(400_000), &w, &c).is_err(), "0.4 mm doesn't pass");
        let neck = Neck {
            width: 200_000,
            length_max: 2 * MM,
        };
        let r = route_necked(&ask(400_000), Some(neck), &w, &c).unwrap();
        let widths: Vec<Nm> = r.runs.iter().map(|r| r.width).collect();
        assert_eq!(widths, [400_000, 200_000, 400_000], "{r:?}");
        // The narrow run is where a full stroke comes within 0.1 mm of a
        // pin (0.5 mm from either centre, 0.475 mm off the line: about
        // ±0.156 mm round x = 5 mm), to within [`PIECE`].
        let thin = &r.runs[1];
        let len = seg_len(thin.start, *thin.pts.last().unwrap());
        assert!(
            len >= 312_000.0 && len <= 312_000.0 + 2.0 * PIECE as f64,
            "{len}"
        );
        assert!(thin.start.x < 5 * MM && thin.pts.last().unwrap().x > 5 * MM);
        // Without a neck the refusal stands.
        assert!(route_necked(&ask(400_000), None, &w, &c).is_err());
    }

    /// ryueda 16.F: a pair whose full gap can't pass between two pins
    /// passes at its neck's gap, when it is short enough to run necked.
    #[test]
    fn a_pair_necks_its_gap_through_a_gate() {
        // Pins 1.2 mm apart: 0.8 mm between them, 0.6 mm clear of 0.1 mm
        // clearance each side; the pair is 0.2 + 0.3 + 0.2 mm across, 0.2
        // + 0.15 + 0.2 at its neck.
        let w = Pads(vec![pin(1, 5 * MM, 600_000), pin(2, 5 * MM, -600_000)]);
        let c = Flat(100_000);
        let ask = crate::pair::PairAsk {
            nets: [1, 2],
            from: [Point::new(0, 175_000), Point::new(0, -175_000)],
            to: [Point::new(10 * MM, 175_000), Point::new(10 * MM, -175_000)],
            leave: None,
            arrive: None,
            layer: 0,
            steps: vec![],
            corners: Corners::Deg45,
            posture: Posture::Straight,
            radius: 0,
            width: vec![200_000; 2],
            gap: vec![300_000; 2],
            via_diameter: 600_000,
            via_pitch: 900_000,
            detour_factor: 3,
            mode: Mode::Strict,
            caps: crate::shove::Caps::DEFAULT,
        };
        assert!(
            route_pair(&ask, &w, &c).is_err(),
            "the full gap doesn't pass"
        );
        let neck = |length_max| PairNeck {
            gap: 150_000,
            length_max,
        };
        assert!(route_pair_necked(&ask, None, &w, &c).is_err());
        assert!(
            route_pair_necked(&ask, Some(neck(5 * MM)), &w, &c).is_err(),
            "too long to neck"
        );
        let r = route_pair_necked(&ask, Some(neck(11 * MM)), &w, &c).unwrap();
        // Straight through, the halves on their pads' lines.
        for (h, y) in r.halves.iter().zip([175_000, -175_000]) {
            let pts: Vec<Point> = h.iter().flat_map(|x| x.pts.clone()).collect();
            assert!(pts.iter().all(|p| p.y == y), "{pts:?}");
        }
    }

    #[test]
    fn a_neck_longer_than_its_limit_is_not_taken() {
        let w = gate();
        let c = Flat(100_000);
        let neck = Neck {
            width: 200_000,
            length_max: 250_000,
        };
        assert!(route_necked(&ask(400_000), Some(neck), &w, &c).is_err());
        // A route that clears at full width is untouched by a neck.
        let open = Pads(vec![]);
        let plain = route(&ask(400_000), &open, &c).unwrap();
        let necked = route_necked(&ask(400_000), Some(neck), &open, &c).unwrap();
        assert_eq!(plain, necked);
    }
}
