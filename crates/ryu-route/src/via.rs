//! The via legaliser (design 1036): the routing grid's points round a
//! target, nearest first, then by x, then by y; the first where a via's
//! disc clears every other net, and every floor its clearances give
//! (#1475), on every layer of its span is taken. Like
//! placement's legaliser, a stated rule, never a guess.

use ryu_board::geom::{Nm, Point};
use ryu_copper::measure::{self, Body, Verdict};

use crate::walk::Refusal;
use crate::world::{Clearances, Obstacles};

/// The most candidates one search tries.
pub const MAX_CANDIDATES: usize = 250_000;

/// A via of `diameter` for `net` on every layer of `span`, on the `grid`
/// within `search` of `target`: the first of [`via_sites`].
#[allow(clippy::too_many_arguments)]
pub fn place_via<K: Clone>(
    target: Point,
    grid: Nm,
    search: Nm,
    diameter: Nm,
    span: &[usize],
    net: u32,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Result<Point, Refusal<K>> {
    let (sites, nearest_blocked_by) = via_sites(
        target,
        grid,
        search,
        diameter,
        span,
        net,
        obstacles,
        clearances,
        1,
        &|_| true,
    );
    sites.first().copied().ok_or(Refusal::NoRoom {
        nearest_blocked_by,
        searched_nm: search,
    })
}

/// How many of the nearest legal sites the legaliser weighs a
/// preference over (ryueda 23.D).
pub const VIA_PREFER_SITES: usize = 16;

/// [`place_via`], taking the first of the nearest [`VIA_PREFER_SITES`]
/// legal sites that `prefer` passes, else the nearest (ryueda 23.D: silk
/// is a cost, never a refusal).
#[allow(clippy::too_many_arguments)]
pub fn place_via_preferring<K: Clone>(
    target: Point,
    grid: Nm,
    search: Nm,
    diameter: Nm,
    span: &[usize],
    net: u32,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    prefer: &dyn Fn(Point) -> bool,
) -> Result<Point, Refusal<K>> {
    let (sites, nearest_blocked_by) = via_sites(
        target,
        grid,
        search,
        diameter,
        span,
        net,
        obstacles,
        clearances,
        VIA_PREFER_SITES,
        &|_| true,
    );
    sites
        .iter()
        .copied()
        .find(|p| prefer(*p))
        .or_else(|| sites.first().copied())
        .ok_or(Refusal::NoRoom {
            nearest_blocked_by,
            searched_nm: search,
        })
}

/// Up to `count` places for a via of `diameter` for `net` on every layer
/// of `span` (ryueda 17.B's site finder), on the `grid` within `search` of
/// `target`: nearest first, then by x, then by y, each clear of every
/// other net there and passing `also` (the caller's own rules); and what
/// blocked the nearest point, when it was blocked.
#[allow(clippy::too_many_arguments)]
pub fn via_sites<K: Clone>(
    target: Point,
    grid: Nm,
    search: Nm,
    diameter: Nm,
    span: &[usize],
    net: u32,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    count: usize,
    also: &dyn Fn(Point) -> bool,
) -> (Vec<Point>, Option<K>) {
    via_sites_seen(
        target,
        grid,
        search,
        diameter,
        span,
        net,
        obstacles,
        clearances,
        count,
        also,
        &mut |_| {},
    )
}

/// [`via_sites`], telling `seen` what blocked each point it passed over
/// for another net's copper or drill or a keepout, in its order (ryueda
/// 27.D). A point `also` turned down is `also`'s to tell.
#[allow(clippy::too_many_arguments)]
pub fn via_sites_seen<K: Clone>(
    target: Point,
    grid: Nm,
    search: Nm,
    diameter: Nm,
    span: &[usize],
    net: u32,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    count: usize,
    also: &dyn Fn(Point) -> bool,
    seen: &mut dyn FnMut(&K),
) -> (Vec<Point>, Option<K>) {
    let grid = grid.max(1);
    let lo = |v: Nm| (v - search).div_euclid(grid);
    let hi = |v: Nm| (v + search).div_euclid(grid);
    let mut cands: Vec<(i128, Nm, Nm)> = Vec::new();
    for gx in lo(target.x)..=hi(target.x) {
        for gy in lo(target.y)..=hi(target.y) {
            let (x, y) = (gx * grid, gy * grid);
            if (x - target.x).abs() > search || (y - target.y).abs() > search {
                continue;
            }
            let dx = (x - target.x) as i128;
            let dy = (y - target.y) as i128;
            cands.push((dx * dx + dy * dy, x, y));
        }
    }
    cands.sort();
    cands.truncate(MAX_CANDIDATES);
    let mut nearest_blocked_by = None;
    let mut out = Vec::new();
    for (n, (_, x, y)) in cands.into_iter().enumerate() {
        let p = Point::new(x, y);
        match via_blocker(p, diameter, span, net, obstacles, clearances) {
            None if also(p) => {
                out.push(p);
                if out.len() >= count {
                    break;
                }
            }
            None => {}
            Some(k) => {
                seen(&k);
                if n == 0 {
                    nearest_blocked_by = Some(k);
                }
            }
        }
    }
    (out, nearest_blocked_by)
}

/// What keeps a via of `diameter` for `net` off `at` on some layer of
/// `span` (another net's copper or drill, or a keepout of vias, within
/// its clearance; uncertain counts as blocked), or `None` when it fits:
/// the legaliser's own test, for a site proposed elsewhere (ryueda
/// 17.C's escape patterns).
pub fn via_blocker<K: Clone>(
    at: Point,
    diameter: Nm,
    span: &[usize],
    net: u32,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Option<K> {
    via_blocker_except(at, diameter, span, net, obstacles, clearances, &|_| false)
}

/// [`via_blocker`] with the items `skip` names left out: the pad a via is
/// asked to sit in (fanout's `--via-in-pad`), whose own floor (#1475)
/// would otherwise refuse it.
pub fn via_blocker_except<K: Clone>(
    at: Point,
    diameter: Nm,
    span: &[usize],
    net: u32,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    skip: &dyn Fn(&K) -> bool,
) -> Option<K> {
    let disc = Body::stroke(at, at, diameter);
    span.iter().find_map(|&layer| {
        obstacles
            .near(layer, &disc, clearances.reach())
            .into_iter()
            .filter(|i| !skip(&i.key))
            .filter(|i| i.blocks.stops(crate::world::Placing::NEW_VIA))
            .find(|i| {
                // Its own net's copper blocks it only by a floor (#1475).
                let floor = clearances.via_floor(net, i, layer);
                let need = if i.net == Some(net) {
                    match floor {
                        Some(f) => f,
                        None => return false,
                    }
                } else {
                    clearances
                        .need_placing(net, crate::world::Placing::NEW_VIA, i, layer)
                        .max(floor.unwrap_or(0))
                };
                measure::closer(&disc, &i.body, need) != Verdict::No
            })
            .map(|i| i.key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Flat, Pads, pad};
    use ryu_board::geom::Point as P;

    #[test]
    fn a_preferred_site_wins_over_a_nearer_one() {
        let w = Pads(vec![]);
        let at = P::new(0, 0);
        let near = |pf: &dyn Fn(P) -> bool| {
            place_via_preferring(
                at,
                50_000,
                1_000_000,
                300_000,
                &[0],
                1,
                &w,
                &Flat(100_000),
                pf,
            )
            .unwrap()
        };
        // Prefer anything with x > 0: the nearest such grid point is taken.
        let p = near(&|q: P| q.x > 0);
        assert!(p.x > 0, "{p:?}");
        // Nothing preferred: the nearest, as place_via.
        let q = near(&|_| false);
        let plain = place_via(at, 50_000, 1_000_000, 300_000, &[0], 1, &w, &Flat(100_000)).unwrap();
        assert_eq!(q, plain);
        assert_ne!(p, plain);
    }

    #[test]
    fn a_via_takes_its_own_need_of_another_net() {
        use crate::world::{Clearances, Item, Placing};
        /// A track needs 150 µm of another net's pad, a via 400 µm.
        struct ByKind;
        impl Clearances<u32> for ByKind {
            fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
                150_000
            }
            fn need_placing(&self, _: u32, placing: Placing, _: &Item<u32>, _: usize) -> i64 {
                if placing == Placing::NEW_VIA {
                    400_000
                } else {
                    150_000
                }
            }
            fn reach(&self) -> i64 {
                400_000
            }
        }
        let w = Pads(vec![pad(1, 0, 0)]); // net 9; the via is net 1
        let p = place_via(
            P::new(0, 0),
            50_000,
            3_000_000,
            600_000,
            &[0],
            1,
            &w,
            &ByKind,
        )
        .unwrap();
        let disc = Body::stroke(p, p, 600_000);
        assert_eq!(
            measure::closer(&disc, &w.0[0].body, 400_000),
            Verdict::No,
            "{p:?}"
        );
    }

    #[test]
    fn a_keepout_of_tracks_alone_lets_a_via_in() {
        let mut k = pad(1, 0, 0);
        k.net = None;
        k.blocks = crate::world::Blocks::Tracks;
        let w = Pads(vec![k]);
        let p = place_via(
            P::new(0, 0),
            50_000,
            2_000_000,
            600_000,
            &[0],
            1,
            &w,
            &Flat(0),
        )
        .unwrap();
        assert_eq!(p, P::new(0, 0));
    }

    /// #1475: a floor the clearances give holds against the via's own net
    /// too (a surface pad, a hole); with none, its own net never stops it.
    #[test]
    fn a_via_keeps_its_floor_from_an_item_of_its_own_net() {
        struct Floor;
        impl Clearances<u32> for Floor {
            fn need(&self, _: u32, _: &crate::world::Item<u32>, _: usize) -> i64 {
                150_000
            }
            fn reach(&self) -> i64 {
                400_000
            }
            fn via_floor(&self, _: u32, _: &crate::world::Item<u32>, _: usize) -> Option<i64> {
                Some(400_000)
            }
        }
        let w = Pads(vec![pad(1, 0, 0)]); // net 9
        let p = place_via(
            P::new(0, 0),
            50_000,
            3_000_000,
            600_000,
            &[0],
            9,
            &w,
            &Floor,
        )
        .unwrap();
        let disc = Body::stroke(p, p, 600_000);
        assert_eq!(
            measure::closer(&disc, &w.0[0].body, 400_000),
            Verdict::No,
            "{p:?}"
        );
        let free = place_via(
            P::new(0, 0),
            50_000,
            3_000_000,
            600_000,
            &[0],
            9,
            &w,
            &Flat(150_000),
        );
        assert_eq!(free.unwrap(), P::new(0, 0));
        // On its own pad the floor blocks it, unless that pad is skipped
        // (fanout's --via-in-pad).
        assert_eq!(
            via_blocker(P::new(0, 0), 600_000, &[0], 9, &w, &Floor),
            Some(1)
        );
        assert_eq!(
            via_blocker_except(P::new(0, 0), 600_000, &[0], 9, &w, &Floor, &|k| *k == 1),
            None
        );
    }

    #[test]
    fn a_via_lands_on_the_nearest_clear_grid_point() {
        let w = Pads(vec![pad(1, 0, 0)]);
        let p = place_via(
            P::new(0, 0),
            50_000,
            2_000_000,
            600_000,
            &[0],
            1,
            &w,
            &Flat(150_000),
        )
        .unwrap();
        assert!(p.x % 50_000 == 0 && p.y % 50_000 == 0);
        let disc = Body::stroke(p, p, 600_000);
        assert_eq!(measure::closer(&disc, &w.0[0].body, 150_000), Verdict::No);
        let again = place_via(
            P::new(0, 0),
            50_000,
            2_000_000,
            600_000,
            &[0],
            1,
            &w,
            &Flat(150_000),
        )
        .unwrap();
        assert_eq!(p, again);
        let r = place_via(
            P::new(0, 0),
            50_000,
            100_000,
            600_000,
            &[0],
            1,
            &w,
            &Flat(150_000),
        );
        assert!(
            matches!(
                r,
                Err(Refusal::NoRoom {
                    nearest_blocked_by: Some(1),
                    ..
                })
            ),
            "{r:?}"
        );
    }

    #[test]
    fn via_sites_come_nearest_first_and_pass_the_callers_rule() {
        let w = Pads(vec![pad(1, 0, 0)]);
        let (sites, by) = via_sites(
            P::new(0, 0),
            50_000,
            2_000_000,
            600_000,
            &[0],
            1,
            &w,
            &Flat(150_000),
            3,
            &|_| true,
        );
        assert_eq!(sites.len(), 3);
        assert_eq!(by, Some(1));
        let d = |p: &P| (p.x as i128).pow(2) + (p.y as i128).pow(2);
        assert!(sites.windows(2).all(|s| d(&s[0]) <= d(&s[1])));
        // The caller's own rule (a via kept off x > 0) holds for each.
        let (left, _) = via_sites(
            P::new(0, 0),
            50_000,
            2_000_000,
            600_000,
            &[0],
            1,
            &w,
            &Flat(150_000),
            3,
            &|p| p.x <= 0,
        );
        assert!(left.iter().all(|p| p.x <= 0), "{left:?}");
        assert_eq!(
            place_via(
                P::new(0, 0),
                50_000,
                2_000_000,
                600_000,
                &[0],
                1,
                &w,
                &Flat(150_000)
            )
            .unwrap(),
            sites[0]
        );
    }

    #[test]
    fn via_blocker_is_the_legalisers_own_test() {
        let w = Pads(vec![pad(1, 0, 0)]);
        // On the pad: blocked by it; far off: clear.
        assert_eq!(
            via_blocker(P::new(0, 0), 600_000, &[0], 2, &w, &Flat(150_000)),
            Some(1)
        );
        assert_eq!(
            via_blocker(P::new(3_000_000, 0), 600_000, &[0], 2, &w, &Flat(150_000)),
            None
        );
        // Its own net's copper never blocks it.
        assert_eq!(
            via_blocker(P::new(0, 0), 600_000, &[0], 9, &w, &Flat(150_000)),
            None
        );
        // The finder's first site passes it.
        let (sites, _) = via_sites(
            P::new(0, 0),
            50_000,
            2_000_000,
            600_000,
            &[0],
            2,
            &w,
            &Flat(150_000),
            1,
            &|_| true,
        );
        assert_eq!(
            via_blocker(sites[0], 600_000, &[0], 2, &w, &Flat(150_000)),
            None
        );
    }
}
