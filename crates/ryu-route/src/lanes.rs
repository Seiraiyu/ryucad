//! Lanes (design 1731, ryueda 24.B): several nets laid side by side at
//! one pitch along one centreline, the caller's waypoints joined as a
//! route's legs are. Each lane is the centreline offset, mitred, so the
//! pitch holds on every straight. A band never walks round anything (that
//! would break it): it is laid where it lies, or pushes other nets'
//! movable copper as one placed set, or is refused.

use std::collections::BTreeSet;

use ryu_board::geom::{Nm, Point, orient};
use ryu_copper::measure::{self, Body, Verdict};

use crate::leg::{Corners, Posture, leg};
use crate::route::{FixedOnly, Mode, Run};
use crate::shove::{Caps, Pusher};
use crate::walk::{Refusal, collisions};
use crate::world::{Clearances, Item, Movable, Obstacles, Placing, stroke_body};

/// The most lanes one band may have.
pub const LANES_MAX: usize = 32;

/// How far the pitch may grow, nanometres, for offsets rounded on a
/// diagonal to stay exactly clear of each other.
const GROW: Nm = 4;

/// The waypoints joined by legs, repeated points dropped.
pub fn centreline(points: &[Point], posture: Posture, corners: Corners) -> Vec<Point> {
    let mut out: Vec<Point> = points.first().copied().into_iter().collect();
    for &p in points.iter().skip(1) {
        let from = *out.last().expect("a first point");
        out.extend(leg(from, p, posture, corners).into_iter().skip(1));
    }
    out
}

/// A lane whose offset can't follow the centreline round a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooTight {
    /// The centreline's point where it fails.
    pub at: Point,
    /// The outermost lane that fails, counted from the left.
    pub lane: usize,
    /// How far that lane lies off the centreline.
    pub offset: Nm,
}

fn body(pts: &[Point], w: Nm) -> Body {
    stroke_body(&crate::corner::edges(pts[0], &crate::corner::lines(pts)), w)
}

/// `widths.len()` lanes at `pitch` along `centre` (two points or more, no
/// two alike in a row), left to right looking along it. `need` is the
/// clearance between two neighbours. Offsets are whole nanometres, so on
/// a diagonal the pitch grows by a nanometre at a time (at most four)
/// until every neighbouring pair is exactly clear; one that never is (the
/// band folds onto itself, or the pitch is under the need) is left to the
/// caller's DRC.
pub fn band(
    centre: &[Point],
    widths: &[Nm],
    pitch: Nm,
    need: &dyn Fn(usize, usize) -> Nm,
) -> Result<Vec<Vec<Point>>, TooTight> {
    let n = widths.len();
    let build = |pitch: Nm| -> Result<Vec<Vec<Point>>, TooTight> {
        let off = |k: usize| (n as f64 - 1.0 - 2.0 * k as f64) / 2.0 * pitch as f64;
        let mut worst: Option<TooTight> = None;
        let mut out = Vec::with_capacity(n);
        for k in 0..n {
            match crate::offset::polyline(centre, off(k)) {
                Ok(l) => out.push(l),
                Err(i) => {
                    let offset = off(k).abs() as Nm;
                    if worst.is_none_or(|w| offset > w.offset) {
                        worst = Some(TooTight {
                            at: centre[i],
                            lane: k,
                            offset,
                        });
                    }
                }
            }
        }
        worst.map_or(Ok(out), Err)
    };
    let clear = |lanes: &[Vec<Point>]| {
        let bodies: Vec<Body> = lanes.iter().zip(widths).map(|(l, w)| body(l, *w)).collect();
        (1..n).all(|k| measure::closer(&bodies[k - 1], &bodies[k], need(k - 1, k)) == Verdict::No)
    };
    let mut lanes = build(pitch)?;
    for extra in 1..=GROW {
        if clear(&lanes) {
            break;
        }
        // Growing must not turn a band that fits into one that doesn't.
        let Ok(wider) = build(pitch + extra) else {
            break;
        };
        lanes = wider;
    }
    Ok(lanes)
}

/// How far apart across a band two ends of one row may lie: the pads of a
/// part turned off the axes are rounded to the nanometre each.
pub const ROW: Nm = 1_000;

/// The nets' order in a band along `centre`, left to right as their
/// starts lie across its first segment, or alike there as their ends lie
/// across the last; or every pair whose starts and ends lie in opposite
/// orders, whose lanes would have to cross.
///
/// Pads in a row along the band lie alike across it: the start furthest
/// back takes the lane furthest from the row, so the others come up
/// inside it, and so the end furthest on. Still alike, as given. Ends
/// within [`ROW`] of the next across the band are one row.
pub fn order(
    centre: &[Point],
    from: &[Point],
    to: &[Point],
) -> Result<Vec<usize>, Vec<(usize, usize)>> {
    let m = centre.len();
    // Each end's row across its segment, 0 leftmost, and how far along the
    // row it lies, signed so that the least goes leftmost.
    let ranked = |a: Point, b: Point, pts: &[Point], sign: i128| -> Vec<(usize, i128)> {
        let d = b.minus(a);
        let len2 = d.0 * d.0 + d.1 * d.1;
        // Whether an offset (times the segment's length) is within `n` rows'
        // width.
        let near = |off: i128, n: i128| {
            let r = i128::from(ROW) * n;
            off.checked_mul(off).is_some_and(|o| o <= r * r * len2)
        };
        let off: Vec<i128> = pts.iter().map(|&p| orient(a, b, p)).collect();
        let mut by: Vec<usize> = (0..pts.len()).collect();
        by.sort_by_key(|&i| (-off[i], i));
        let mut out = vec![(0, 0); pts.len()];
        let rows = by.chunk_by(|&i, &j| near(off[i] - off[j], 1));
        for (rank, row) in rows.enumerate() {
            // The side of the segment the row is on; none when along it.
            let sum: i128 = row.iter().map(|&i| off[i]).sum();
            let side = if near(sum, row.len() as i128) {
                0
            } else {
                sum.signum()
            };
            for &i in row {
                let v = pts[i].minus(a);
                out[i] = (rank, -side * sign * (v.0 * d.0 + v.1 * d.1));
            }
        }
        out
    };
    let starts = ranked(centre[0], centre[1], from, 1);
    let ends = ranked(centre[m - 2], centre[m - 1], to, -1);
    let n = from.len();
    let crossed: Vec<(usize, usize)> = (0..n)
        .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
        .filter(|&(i, j)| starts[i].0.cmp(&starts[j].0) == ends[j].0.cmp(&ends[i].0))
        .filter(|&(i, j)| starts[i].0 != starts[j].0)
        .collect();
    if !crossed.is_empty() {
        return Err(crossed);
    }
    let mut out: Vec<usize> = (0..n).collect();
    out.sort_by_key(|&i| (starts[i].0, ends[i].0, starts[i].1, ends[i].1, i));
    Ok(out)
}

/// A band laid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Laid<K> {
    /// Each lane, left to right.
    pub runs: Vec<Run>,
    /// Each object the band pushed: as the world has it, and now.
    pub shoved: Vec<(Movable<K>, Movable<K>)>,
}

/// Where a lane's entry or exit will join its net: the band holds the
/// net's copper there where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hold {
    pub net: u32,
    pub at: Point,
    pub layers: Vec<usize>,
}

/// A world whose objects of `keys` don't move.
struct Held<'a, K, O> {
    base: &'a O,
    keys: BTreeSet<K>,
}

impl<'a, K: Clone + Ord, O: Obstacles<K>> Held<'a, K, O> {
    /// `base` with what lies at each of `holds` held: its net's movable
    /// tracks and vias there, unless something of the net that never moves
    /// is there on that layer too; and the vias a held track ends on, which would take
    /// its end with them.
    fn new(base: &'a O, holds: &[Hold]) -> Self {
        let at = |net: u32, p: Point, layer: usize| -> Vec<Item<K>> {
            let mut on = base.near(layer, &Body::point(p), 0);
            on.retain(|it| it.net == Some(net));
            on
        };
        let mut keys = BTreeSet::new();
        for (h, layer) in holds
            .iter()
            .flat_map(|h| h.layers.iter().map(move |&l| (h, l)))
        {
            let movable: Option<Vec<Movable<K>>> = at(h.net, h.at, layer)
                .iter()
                .map(|it| base.movable(&it.key))
                .collect();
            // `None`: a pad, or a locked track or via.
            for m in movable.into_iter().flatten() {
                if let Movable::Track { net, layer, .. } = &m {
                    for end in m.ends() {
                        keys.extend(
                            at(*net, end, *layer)
                                .iter()
                                .filter_map(|it| base.movable(&it.key))
                                .filter(|v| matches!(v, Movable::Via { at, .. } if *at == end))
                                .map(|v| v.key().clone()),
                        );
                    }
                }
                keys.insert(m.key().clone());
            }
        }
        Held { base, keys }
    }
}

impl<K: Clone + Ord, O: Obstacles<K>> Obstacles<K> for Held<'_, K, O> {
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>> {
        let mut out = self.base.near(layer, body, d);
        if !self.keys.is_empty() {
            for it in out.iter_mut().filter(|it| !it.fixed) {
                it.fixed = self.movable(&it.key).is_none();
            }
        }
        out
    }

    fn movable(&self, key: &K) -> Option<Movable<K>> {
        self.base
            .movable(key)
            .filter(|m| !self.keys.contains(m.key()))
    }

    fn attached(&self, net: u32, at: Point, span: (usize, usize)) -> Vec<Movable<K>> {
        self.base.attached(net, at, span)
    }

    fn items_of(&self, m: &Movable<K>) -> Vec<Item<K>> {
        self.base.items_of(m)
    }
}

/// `lanes` laid on `layer` as they lie, or the first lane that can't be
/// and why. In shove mode other nets' movable copper is pushed out of the
/// way by the whole band at once, but for what lies at `holds` (the lanes'
/// own ends, which their entries and exits are laid to afterwards);
/// otherwise the first obstacle refuses.
#[allow(clippy::too_many_arguments)]
pub fn lay<K: Clone + Ord>(
    lanes: &[Vec<Point>],
    nets: &[u32],
    widths: &[Nm],
    layer: usize,
    mode: Mode,
    caps: Caps,
    holds: &[Hold],
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Result<Laid<K>, (usize, Refusal<K>)> {
    let shoving = mode == Mode::Shove;
    let obstacles = &Held::new(obstacles, if shoving { holds } else { &[] });
    for (k, l) in lanes.iter().enumerate() {
        for s in l.windows(2) {
            let hit = if shoving {
                let fixed = FixedOnly(obstacles);
                collisions(s[0], s[1], layer, nets[k], widths[k], &fixed, clearances)
            } else {
                collisions(s[0], s[1], layer, nets[k], widths[k], obstacles, clearances)
            };
            if let Some((it, _)) = hit.into_iter().next() {
                return Err((
                    k,
                    Refusal::Blocked {
                        by: it.key,
                        narrowest: None,
                    },
                ));
            }
        }
    }
    let runs: Vec<Run> = lanes
        .iter()
        .zip(widths)
        .map(|(pts, &width)| {
            let ops = crate::corner::lines(pts);
            Run {
                layer,
                width,
                start: pts[0],
                edges: crate::corner::edges(pts[0], &ops),
                ops,
                pts: pts.clone(),
            }
        })
        .collect();
    let mut shoved = Vec::new();
    if shoving {
        let placed: Vec<Pusher> = runs
            .iter()
            .zip(nets)
            .map(|(r, &net)| Pusher {
                net,
                layer,
                segs: r.pts.windows(2).map(|s| (s[0], s[1])).collect(),
                half: (r.width + 1) / 2,
                body: stroke_body(&r.edges, r.width),
                what: Placing::Track,
            })
            .collect();
        let mut trial = crate::trial::Trial::new(obstacles);
        if let Err(e) = crate::shove::shove(placed, &mut trial, clearances, caps) {
            // The lane that met the first item pushed.
            let first = match &e {
                Refusal::Pushed { by, chain } => Some(chain.first().unwrap_or(by)),
                Refusal::Blocked { by, .. } | Refusal::Crosses { by } => Some(by),
                _ => None,
            };
            let lane = first.and_then(|f| {
                (0..lanes.len()).find(|&k| {
                    lanes[k].windows(2).any(|s| {
                        collisions(s[0], s[1], layer, nets[k], widths[k], obstacles, clearances)
                            .iter()
                            .any(|(i, _)| i.key == *f)
                    })
                })
            });
            return Err((lane.unwrap_or(0), e));
        }
        shoved = trial.moved();
    }
    Ok(Laid { runs, shoved })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Flat, Joined, Pads, Tracks, flat_track, pad};
    use ryu_board::geom::Point as P;

    const W: Nm = 200_000;

    fn mm(x: f64, y: f64) -> P {
        P::new((x * 1e6) as i64, (y * 1e6) as i64)
    }

    #[test]
    fn lanes_run_left_to_right_at_the_pitch() {
        let c = centreline(
            &[mm(0.0, 0.0), mm(5.0, 0.0)],
            Posture::Straight,
            Corners::Deg45,
        );
        let l = band(&c, &[W; 3], 300_000, &|_, _| 100_000).unwrap();
        let y: Vec<i64> = l.iter().map(|l| l[0].y).collect();
        assert_eq!(y, [300_000, 0, -300_000]);
        // An even count straddles the centreline.
        let l = band(&c, &[W; 2], 300_000, &|_, _| 100_000).unwrap();
        assert_eq!([l[0][1].y, l[1][1].y], [150_000, -150_000]);
    }

    #[test]
    fn lanes_turning_at_45_stay_clear() {
        let c = centreline(
            &[mm(0.0, 0.0), mm(6.0, 0.0), mm(10.0, 4.0), mm(16.0, 4.0)],
            Posture::Straight,
            Corners::Deg45,
        );
        let l = band(&c, &[W; 7], 300_000, &|_, _| 100_000).unwrap();
        assert_eq!(l.len(), 7);
        for k in 1..7 {
            assert_eq!(
                measure::closer(&body(&l[k - 1], W), &body(&l[k], W), 100_000),
                Verdict::No,
                "{k}"
            );
        }
    }

    #[test]
    fn a_turn_too_tight_names_its_corner() {
        let c = [mm(0.0, 0.0), mm(5.0, 0.0), mm(5.0, 1.0), mm(0.0, 1.0)];
        let e = band(&c, &[W; 7], 300_000, &|_, _| 100_000).unwrap_err();
        // Left of the U is its inside: lane 0, 0.9 mm off the centreline.
        assert_eq!((e.at, e.lane, e.offset), (mm(5.0, 0.0), 0, 900_000));
    }

    #[test]
    fn ends_give_the_order_left_to_right() {
        let c = [mm(0.0, 0.0), mm(5.0, 0.0)];
        let from = [mm(-1.0, -1.0), mm(-2.0, 3.0), mm(-1.0, 0.5)];
        let to = [mm(6.0, -2.0), mm(9.0, 1.0), mm(6.0, 0.0)];
        assert_eq!(order(&c, &from, &to), Ok(vec![1, 2, 0]));
    }

    #[test]
    fn crossed_ends_name_their_pairs() {
        let c = [mm(0.0, 0.0), mm(5.0, 0.0)];
        let from = [mm(0.0, 3.0), mm(0.0, 2.0), mm(0.0, 1.0)];
        let to = [mm(5.0, 3.0), mm(5.0, 1.0), mm(5.0, 2.0)];
        assert_eq!(order(&c, &from, &to), Err(vec![(1, 2)]));
    }

    #[test]
    fn ties_never_cross() {
        let c = [mm(0.0, 0.0), mm(5.0, 0.0)];
        // Alike at the start: the ends say, then the order given.
        let from = [mm(0.0, 1.0); 3];
        let to = [mm(5.0, 1.0), mm(5.0, 2.0), mm(5.0, 1.0)];
        assert_eq!(order(&c, &from, &to), Ok(vec![1, 0, 2]));
        // Alike at the end: the starts say.
        assert_eq!(order(&c, &to, &from), Ok(vec![1, 0, 2]));
    }

    #[test]
    fn rows_along_the_band_nest() {
        let c = [mm(0.0, 0.0), mm(5.0, 0.0)];
        let row = |xs: [f64; 2], y: f64| xs.map(|x| mm(x, y));
        // Up from a row below: the one furthest back runs outermost, and a
        // row above takes the nearest one first.
        let below = row([-1.0, -2.0], -3.0);
        assert_eq!(order(&c, &below, &row([9.0, 7.0], 3.0)), Ok(vec![1, 0]));
        assert_eq!(order(&c, &below, &row([9.0, 9.0], 3.0)), Ok(vec![1, 0]));
        // Down from a row above, mirrored.
        let above = row([-2.0, -1.0], 3.0);
        assert_eq!(order(&c, &above, &row([7.0, 9.0], -3.0)), Ok(vec![1, 0]));
        // Starts alike: a row of ends alone decides.
        let one = row([0.0, 0.0], 0.0);
        assert_eq!(order(&c, &one, &row([7.0, 9.0], -3.0)), Ok(vec![1, 0]));
        assert_eq!(order(&c, &one, &row([9.0, 7.0], 3.0)), Ok(vec![1, 0]));
    }

    #[test]
    fn a_row_rounded_off_axis_is_one_row() {
        // 1 nm across the band, against the ends' order: no crossing, and
        // the row still nests; 2 µm is two rows.
        let c = [mm(0.0, 0.0), mm(5.0, 0.0)];
        let to = [mm(9.0, 3.0), mm(7.0, 3.0)];
        let from = |dy: i64| [P::new(-1_000_000, -3_000_000 + dy), mm(-2.0, -3.0)];
        for dy in [-1, 0, 1] {
            assert_eq!(order(&c, &from(dy), &to), Ok(vec![1, 0]), "{dy}");
            assert_eq!(order(&c, &to, &from(dy)), Ok(vec![0, 1]), "{dy}");
        }
        let apart = [mm(9.0, 3.0), P::new(7_000_000, 3_002_000)];
        assert_eq!(order(&c, &from(2_000), &apart), Err(vec![(0, 1)]));
        // A row along the band's own line has no side: as given.
        let on = [P::new(-1_000_000, 1), P::new(-2_000_000, -1)];
        assert_eq!(order(&c, &on, &on), Ok(vec![0, 1]));
    }

    /// Net 2's via at (5, 0.45) mm (key 100) with a track ending on it, and
    /// a lane of net 1 at y = 0 pushing them down out of its way.
    fn lane_past_a_via(holds: &[Hold]) -> Result<Laid<u32>, (usize, Refusal<u32>)> {
        let at = mm(5.0, 0.45);
        let w = Joined(vec![
            Movable::Track {
                key: 1,
                net: 2,
                layer: 0,
                pts: vec![at, mm(5.0, 3.0)],
                width: W,
                radius: 0,
            },
            Movable::Via {
                key: 100,
                net: 2,
                at,
                diameter: 600_000,
                drill: 300_000,
                span: (0, 1),
                diameters: Vec::new(),
            },
        ]);
        let lanes = vec![
            vec![mm(0.0, 0.0), mm(10.0, 0.0)],
            vec![mm(0.0, -1.0), mm(10.0, -1.0)],
        ];
        lay(
            &lanes,
            &[1, 2],
            &[W; 2],
            0,
            Mode::Shove,
            Caps::DEFAULT,
            holds,
            &w,
            &Flat(150_000),
        )
    }

    #[test]
    fn a_band_never_pushes_what_a_lane_ends_on() {
        let at = mm(5.0, 0.45);
        assert_eq!(lane_past_a_via(&[]).unwrap().shoved.len(), 2);
        let hold = |at: P, layer: usize| {
            [Hold {
                net: 2,
                at,
                layers: vec![layer],
            }]
        };
        // On the via; on the track, whose via would take its end along; and
        // on the via's other layer.
        for h in [hold(at, 0), hold(mm(5.0, 2.0), 0), hold(at, 1)] {
            let (lane, e) = lane_past_a_via(&h).unwrap_err();
            assert_eq!(lane, 0);
            assert!(matches!(e, Refusal::Blocked { by: 100, .. }), "{e:?}");
        }
        // Another net's end, or one off the copper, holds nothing.
        let mut other = hold(at, 0);
        other[0].net = 1;
        for h in [other, hold(mm(8.0, 3.0), 0)] {
            assert_eq!(lane_past_a_via(&h).unwrap().shoved.len(), 2);
        }
    }

    #[test]
    fn a_band_that_turns_back_ranks_by_each_ends_own_segment() {
        // Out along +x and back along -x: left is up, then down.
        let c = [mm(0.0, 0.0), mm(5.0, 0.0), mm(5.0, 5.0), mm(0.0, 5.0)];
        let from = [mm(0.0, 1.0), mm(0.0, -1.0)];
        let to = [mm(0.0, 4.0), mm(0.0, 6.0)];
        assert_eq!(order(&c, &from, &to), Ok(vec![0, 1]));
    }

    fn two_lanes() -> Vec<Vec<P>> {
        let c = [mm(0.0, 0.0), mm(10.0, 0.0)];
        band(&c, &[W; 2], 400_000, &|_, _| 150_000).unwrap()
    }

    #[test]
    fn a_pad_in_the_band_is_refused_naming_its_lane() {
        // Beside the right lane (y −0.2 mm) only.
        let w = Pads(vec![pad(7, 5_000_000, -550_000)]);
        for mode in [Mode::Strict, Mode::Walkaround, Mode::Shove] {
            let l = two_lanes();
            let (lane, e) = lay(
                &l,
                &[1, 2],
                &[W; 2],
                0,
                mode,
                Caps::DEFAULT,
                &[],
                &w,
                &Flat(150_000),
            )
            .unwrap_err();
            assert_eq!(lane, 1);
            assert!(matches!(e, Refusal::Blocked { by: 7, .. }), "{e:?}");
        }
    }

    /// A movable track of net 9 ends outside the band and dips to it.
    fn beside() -> Tracks {
        let mut t = flat_track(5, 9, 0);
        if let Movable::Track { pts, .. } = &mut t {
            *pts = vec![mm(1.0, 3.0), mm(3.0, 0.5), mm(7.0, 0.5), mm(9.0, 3.0)];
        }
        Tracks(vec![t], vec![])
    }

    #[test]
    fn a_band_pushes_a_track_aside_as_one() {
        let (w, l) = (beside(), two_lanes());
        let got = lay(
            &l,
            &[1, 2],
            &[W; 2],
            0,
            Mode::Shove,
            Caps::DEFAULT,
            &[],
            &w,
            &Flat(150_000),
        )
        .unwrap();
        assert_eq!(got.shoved.len(), 1);
        let now = got.shoved[0].1.body(0).unwrap();
        for r in &got.runs {
            let b = stroke_body(&r.edges, r.width);
            assert_eq!(measure::closer(&b, &now, 150_000), Verdict::No);
        }
    }

    #[test]
    fn walkaround_never_pushes() {
        let (w, l) = (beside(), two_lanes());
        let (lane, e) = lay(
            &l,
            &[1, 2],
            &[W; 2],
            0,
            Mode::Walkaround,
            Caps::DEFAULT,
            &[],
            &w,
            &Flat(150_000),
        )
        .unwrap_err();
        assert_eq!(lane, 0);
        assert!(matches!(e, Refusal::Blocked { by: 5, .. }), "{e:?}");
    }
}
