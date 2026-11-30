//! A world from bytes (movable tracks and vias, fixed pads) and a route
//! in a mode from bytes, or a drag of one track, or a move of one via:
//! a typed refusal or a result whose new copper is clear of every fixed
//! item by its clearance, exactly, and never a panic (design 1036,
//! ryueda 8.B).

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_board::geom::{Nm, Point as P};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::leg::{Corners, Posture};
use ryu_route::route::{Ask, Mode, route};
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
        let mut out: Vec<Item<u32>> = self
            .movable
            .iter()
            .flat_map(|m| self.items_of(m))
            .collect();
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
    match b.next() % 3 {
        0 => {
            let ask = Ask {
                net: 1,
                from: P::new(b.coord(), b.coord()),
                to: P::new(b.coord(), b.coord()),
                layer: 0,
                steps: vec![],
                corners: [Corners::Deg45, Corners::Arc, Corners::Deg90][(b.next() % 3) as usize],
                posture: Posture::Straight,
                radius: 500_000,
                width: vec![200_000; 2],
                via_diameter: 600_000,
                grid: 50_000,
                via_search: 1_000_000,
                detour_factor: 4,
                mode: [Mode::Shove, Mode::Walkaround, Mode::Strict][(b.next() % 3) as usize],
                caps: Caps::DEFAULT,
            };
            if let Ok(got) = route(&ask, &w, &F) {
                // The new copper is clear of every fixed item.
                for run in &got.runs {
                    let body = stroke_body(&run.edges, run.width);
                    for p in &w.pads {
                        if p.layer == run.layer {
                            assert_eq!(measure::closer(&body, &p.body, 150_000), Verdict::No);
                        }
                    }
                }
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
