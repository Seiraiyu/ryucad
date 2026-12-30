//! A world from bytes (movable tracks and vias, fixed pads) and a route
//! in a mode from bytes, or a drag of one track, or a move of one via, or
//! (ryueda 8.C) a differential pair or meanders on a segment, or (24.B) a
//! band of parallel lanes: a typed
//! refusal or a result whose new copper is clear of every fixed item by
//! its clearance (a pair's halves of each other by their gap), meanders
//! landing on their target, exactly, and never a panic (design 1036).

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_board::geom::Edge;
use ryu_board::geom::{Nm, Point as P};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::lanes;
use ryu_route::leg::{Corners, Posture};
use ryu_route::length;
use ryu_route::meander::{Side, Tune, fit};
use ryu_route::pair::{Exit, PairAsk, route_pair};
use ryu_route::route::{Ask, Mode, Step, route};
use ryu_route::shove::{Caps, move_with, pushers_of, shove};
use ryu_route::trial::Trial;
use ryu_route::world::*;

struct Bytes<'a>(&'a [u8], usize);

impl Bytes<'_> {
    fn next(&mut self) -> i64 {
        let b = self.0.get(self.1).copied().unwrap_or(0);
        self.1 += 1;
        i64::from(b)
    }

    /// A coordinate within 20 mm on a 0.1 mm grid.
    fn coord(&mut self) -> i64 {
        (self.next() % 200) * 100_000
    }
}

struct W {
    movable: Vec<Movable<u32>>,
    pads: Vec<Item<u32>>,
}

impl Obstacles<u32> for W {
    fn near(&self, l: usize, b: &Body, d: Nm) -> Vec<Item<u32>> {
        let mut out: Vec<Item<u32>> = self.movable.iter().flat_map(|m| self.items_of(m)).collect();
        out.extend(self.pads.iter().cloned());
        out.retain(|i| i.layer == l && measure::within(b, &i.body, d) != Verdict::No);
        out.sort_by_key(|i| i.key);
        out
    }

    fn movable(&self, key: &u32) -> Option<Movable<u32>> {
        self.movable.iter().find(|m| m.key() == key).cloned()
    }

    fn attached(&self, net: u32, at: P, span: (usize, usize)) -> Vec<Movable<u32>> {
        self.movable
            .iter()
            .filter(|m| {
                matches!(m, Movable::Track { net: n, layer, .. }
                    if *n == net && (span.0..=span.1).contains(layer))
            })
            .filter(|m| m.ends().contains(&at))
            .cloned()
            .collect()
    }
}

struct F;

impl Clearances<u32> for F {
    fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
        150_000
    }
    fn reach(&self) -> i64 {
        150_000
    }
}

fuzz_target!(|data: &[u8]| {
    let mut b = Bytes(data, 0);
    let mut movable = Vec::new();
    for k in 0..(b.next() % 8) as u32 {
        let (x0, y0, x1, y1) = (b.coord(), b.coord(), b.coord(), b.coord());
        if (x0, y0) == (x1, y1) {
            continue;
        }
        movable.push(Movable::Track {
            key: k + 1,
            net: 2 + k,
            layer: (b.next() % 2) as usize,
            pts: vec![P::new(x0, y0), P::new(x1, y1)],
            width: 200_000,
            radius: 0,
        });
        if b.next() % 4 == 0 {
            movable.push(Movable::Via {
                key: 100 + k,
                net: 2 + k,
                at: P::new(x1, y1),
                diameter: 600_000,
                drill: 300_000,
                span: (0, 1),
                diameters: Vec::new(),
            });
        }
    }
    let pads: Vec<Item<u32>> = (0..(b.next() % 4) as u32)
        .map(|k| {
            let (x, y) = (b.coord(), b.coord());
            Item {
                key: 200 + k,
                net: Some(30),
                layer: 0,
                fixed: true,
                blocks: Blocks::All,
                body: Body::stroke(P::new(x, y), P::new(x + 500_000, y), 600_000),
            }
        })
        .collect();
    let w = W { movable, pads };
    // 250 and up are 8.C's pair and tune (so 8.B's seeds keep their
    // branches), 249 is 24.B's lanes; below, 8.B's three by the byte's
    // remainder.
    let pick = b.next();
    let branch = match pick {
        253.. => 4,
        250.. => 3,
        249 => 5,
        _ => pick % 3,
    };
    match branch {
        0 => {
            let ask = Ask {
                net: 1,
                from: P::new(b.coord(), b.coord()),
                to: P::new(b.coord(), b.coord()),
                layer: 0,
                steps: vec![],
                corners: [Corners::Deg45, Corners::Arc, Corners::Deg90][(b.next() % 3) as usize],
                posture: [Posture::Straight, Posture::Diagonal][(b.next() % 2) as usize],
                radius: 500_000,
                width: vec![200_000; 2],
                via_diameter: 600_000,
                grid: 50_000,
                via_search: 1_000_000,
                via_prefer: None,
                detour_factor: 4,
                mode: [Mode::Shove, Mode::Walkaround, Mode::Strict][(b.next() % 3) as usize],
                caps: Caps::DEFAULT,
                // ryueda 16.I: the sides asked for of even obstacles, from
                // the last byte, so older inputs draw as they did.
                sides: (0..data.last().map_or(0, |n| n % 4))
                    .map(|k| data[data.len() - 1] >> (4 + k) & 1 == 1)
                    .collect(),
            };
            let clear = |got: &ryu_route::route::Routed<u32>| {
                // The new copper is clear of every fixed item.
                for run in &got.runs {
                    let body = stroke_body(&run.edges, run.width);
                    for p in &w.pads {
                        if p.layer == run.layer {
                            assert_eq!(measure::closer(&body, &p.body, 150_000), Verdict::No);
                        }
                    }
                }
            };
            match route(&ask, &w, &F) {
                Ok(got) => clear(&got),
                // ryueda 17.B: refused, the guide's steps route clear or
                // are refused in turn.
                Err(_) if ask.mode != Mode::Strict => {
                    // The layers the search may use (ryueda 24.A's
                    // --search-layers): the start's always.
                    let both = b.next() % 2 == 0;
                    let s = ryu_route::search::Search {
                        net: 1,
                        from: ask.from,
                        to: ask.to,
                        layer: 0,
                        ends: if both { vec![0, 1] } else { vec![0] },
                        allowed: vec![true, both],
                        width: ask.width.clone(),
                        via_diameter: ask.via_diameter,
                        via_span: Some((0, 1)),
                        pitch: 400_000,
                        shove: ask.mode == Mode::Shove,
                        bounds: ryu_board::geom::Rect::new(
                            P::new(-1_000_000, -1_000_000),
                            P::new(21_000_000, 21_000_000),
                        ),
                        candidates: 2,
                        corners: ask.corners,
                        posture: ask.posture,
                    };
                    let (gs, _) = ryu_route::search::guides(&s, &w, &F);
                    for g in gs {
                        assert!(both || g.layers.iter().all(|&l| l == 0), "{g:?}");
                        let mut t = ask.clone();
                        t.steps = g.steps;
                        match route(&t, &w, &F) {
                            Ok(got) => clear(&got),
                            // ryueda 24.A: the search sees the board as the
                            // walk does, so the walk lays every guide. Not
                            // in shove mode: a shove chain reaching a pad
                            // refuses there, and ryueda repairs it by a
                            // walkaround search.
                            Err(e) => assert!(
                                ask.mode == Mode::Shove
                                    || !matches!(
                                        e,
                                        ryu_route::walk::Refusal::Blocked { .. }
                                            | ryu_route::walk::Refusal::Ambiguous { .. }
                                            | ryu_route::walk::Refusal::NoRoom { .. }
                                    ),
                                "a guide the walk refuses: {e:?}"
                            ),
                        }
                    }
                }
                Err(_) => {}
            }
        }
        1 => {
            let Some(m @ Movable::Track { .. }) = w.movable.first().cloned() else {
                return;
            };
            let Movable::Track { pts, .. } = &m else {
                return;
            };
            let d = (b.coord() - 10_000_000, b.coord() - 10_000_000);
            if let Some(moved) = ryu_route::drag::drag(pts, 0, d) {
                let mut now = m.clone();
                if let Movable::Track { pts, .. } = &mut now {
                    *pts = moved;
                }
                let mut t = Trial::new(&w);
                t.moveto(&m, now.clone());
                let _ = shove(pushers_of(&now), &mut t, &F, Caps::DEFAULT);
            }
        }
        3 => {
            let (wd, g) = (100_000 + b.next() * 1_000, 100_000 + b.next() * 1_000);
            let half = (wd + g) / 2;
            let (x0, y0, x1, y1) = (b.coord(), b.coord(), b.coord(), b.coord());
            let mut steps = Vec::new();
            for _ in 0..(b.next() % 3) {
                steps.push(Step::Through {
                    at: P::new(b.coord(), b.coord()),
                    posture: None,
                });
            }
            let ask = PairAsk {
                nets: [1, 40],
                from: [P::new(x0, y0 + half), P::new(x0, y0 - half)],
                to: [P::new(x1, y1 + half), P::new(x1, y1 - half)],
                leave: None,
                arrive: None,
                layer: 0,
                steps,
                corners: [Corners::Deg45, Corners::Arc][(b.next() % 2) as usize],
                posture: Posture::Straight,
                radius: 3 * (wd + g),
                width: vec![wd; 2],
                gap: vec![g; 2],
                via_diameter: 600_000,
                via_pitch: 600_000 + g,
                detour_factor: 3,
                mode: [Mode::Shove, Mode::Walkaround, Mode::Strict][(b.next() % 3) as usize],
                caps: Caps::DEFAULT,
            };
            // Its pads left straight, or not (ryueda 27.D).
            let exit = |b: &mut Bytes| {
                const DIRS: [(i64, i64); 8] = [
                    (1, 0),
                    (1, 1),
                    (0, 1),
                    (-1, 1),
                    (-1, 0),
                    (-1, -1),
                    (0, -1),
                    (1, -1),
                ];
                (b.next() % 2 == 1).then(|| Exit {
                    dir: DIRS[(b.next() % 8) as usize],
                    reach: [b.next() * 10_000, b.next() * 10_000],
                })
            };
            let ask = PairAsk {
                leave: exit(&mut b),
                arrive: exit(&mut b),
                ..ask
            };
            if let Ok(r) = route_pair(&ask, &w, &F) {
                // Each half clear of every fixed item by its clearance.
                for run in r.halves.iter().flatten() {
                    let body = stroke_body(&run.edges, run.width);
                    for p in &w.pads {
                        if p.layer == run.layer {
                            assert_eq!(measure::closer(&body, &p.body, 150_000), Verdict::No);
                        }
                    }
                }
            }
        }
        5 => {
            let n = 2 + (b.next() % 8) as usize;
            let widths: Vec<Nm> = (0..n).map(|_| 100_000 + 50_000 * (b.next() % 3)).collect();
            // Wide enough for the widest two at 0.15 mm, and roundings.
            let pitch = 350_010 + 10_000 * b.next();
            let corners = [Corners::Deg45, Corners::Deg90][(b.next() % 2) as usize];
            let posture = [Posture::Straight, Posture::Diagonal][(b.next() % 2) as usize];
            let mode = [Mode::Shove, Mode::Walkaround, Mode::Strict][(b.next() % 3) as usize];
            let points: Vec<P> = (0..2 + b.next() % 4)
                .map(|_| P::new(b.coord(), b.coord()))
                .collect();
            let centre = lanes::centreline(&points, posture, corners);
            if centre.len() < 2 {
                return;
            }
            let at = |b: &mut Bytes| -> Vec<P> {
                (0..n).map(|_| P::new(b.coord(), b.coord())).collect()
            };
            let (from, to) = (at(&mut b), at(&mut b));
            match lanes::order(&centre, &from, &to) {
                Ok(o) => {
                    let mut all = o.clone();
                    all.sort_unstable();
                    assert!(all.into_iter().eq(0..n), "each lane once: {o:?}");
                }
                Err(pairs) => assert!(pairs.iter().all(|&(i, j)| i < j && j < n)),
            }
            let paths = match lanes::band(&centre, &widths, pitch, &|_, _| 150_000) {
                Ok(p) => p,
                Err(t) => {
                    assert!(t.lane < n && centre.contains(&t.at));
                    return;
                }
            };
            // Side by side, neighbours keep their clearance; a band whose
            // waypoints fold back may still meet itself, which DRC judges.
            for k in 1..n {
                for i in 1..centre.len() {
                    let s = |l: usize| Body::stroke(paths[l][i - 1], paths[l][i], widths[l]);
                    assert_eq!(measure::closer(&s(k - 1), &s(k), 150_000), Verdict::No);
                }
            }
            // From 3, so the world's tracks from its second are the lanes'
            // own: those an end lies on are held, and must stay.
            let nets: Vec<u32> = (3..3 + n as u32).collect();
            let holds: Vec<u32> = w
                .movable
                .iter()
                .filter(|m| {
                    from.iter()
                        .chain(&to)
                        .zip(nets.iter().chain(&nets))
                        .any(|(&at, &net)| {
                            m.net() == net
                                && (0..2).any(|l| {
                                    m.body(l).is_some_and(|b| {
                                        measure::within(&Body::point(at), &b, 0) != Verdict::No
                                    })
                                })
                        })
                })
                .map(|m| *m.key())
                .collect();
            if let Ok(got) = lanes::lay(
                &paths,
                &nets,
                &widths,
                0,
                mode,
                Caps::DEFAULT,
                &holds,
                &w,
                &F,
            ) {
                assert!(mode == Mode::Shove || got.shoved.is_empty());
                for (was, _) in &got.shoved {
                    assert!(!holds.contains(was.key()), "{was:?}");
                }
                for (k, l) in paths.iter().enumerate() {
                    for s in l.windows(2) {
                        let body = Body::stroke(s[0], s[1], widths[k]);
                        for p in &w.pads {
                            assert_eq!(measure::closer(&body, &p.body, 150_000), Verdict::No);
                        }
                    }
                }
            }
        }
        4 => {
            let t = Tune {
                a: P::new(b.coord(), b.coord()),
                b: P::new(b.coord(), b.coord()),
                width: 100_000 + b.next() * 1_000,
                amplitude: 100_000 + b.next() * 10_000,
                spacing: 300_000 + b.next() * 5_000,
                side: [Side::Left, Side::Right, Side::Both][(b.next() % 3) as usize],
                extra: b.next() * 50_000,
                corners: [Corners::Deg90, Corners::Deg45, Corners::Arc][(b.next() % 3) as usize],
                radius: 100_000,
            };
            if t.a != t.b
                && t.extra > 0
                && let Ok(f) = fit(&t, |_| true)
            {
                let added = length::edges(&f.edges) - length::edges(&[Edge::line(t.a, t.b)]);
                assert!(
                    (added - t.extra).abs() <= ryu_route::meander::LANDING_NM,
                    "{added} against {}",
                    t.extra
                );
            }
        }
        _ => {
            let Some(m) = w
                .movable
                .iter()
                .find(|m| matches!(m, Movable::Via { .. }))
                .cloned()
            else {
                return;
            };
            let mut now = m.clone();
            if let Movable::Via { at, .. } = &mut now {
                *at = P::new(b.coord(), b.coord());
            }
            let mut t = Trial::new(&w);
            let group = move_with(&mut t, &m, now);
            let placed: Vec<_> = group.iter().flat_map(pushers_of).collect();
            let _ = shove(placed, &mut t, &F, Caps::DEFAULT);
        }
    }
});
