//! On seeded worlds of pads and movable tracks, every band of lanes is
//! refused or laid at its pitch, in order, each lane exactly clear of its
//! neighbour and of every fixed pad; the order by ends agrees with its
//! definition; and all of it the same on one thread and eight (design
//! 1731, ryueda 24.B).

use ryu_board::geom::{Point as P, orient};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::lanes::{Hold, ROW, band, centreline, lay, order};
use ryu_route::leg::{Corners, Posture};
use ryu_route::route::Mode;
use ryu_route::shove::Caps;
use ryu_route::world::*;

fn rng(seed: u64) -> impl FnMut() -> u64 {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    }
}

struct W {
    pads: Vec<Item<u32>>,
    tracks: Vec<Movable<u32>>,
}

impl Obstacles<u32> for W {
    fn near(&self, l: usize, b: &Body, d: i64) -> Vec<Item<u32>> {
        let mut out: Vec<Item<u32>> = self.tracks.iter().flat_map(|m| self.items_of(m)).collect();
        out.extend(self.pads.iter().cloned());
        out.retain(|i| i.layer == l && measure::within(b, &i.body, d) != Verdict::No);
        out.sort_by_key(|i| i.key);
        out
    }
    fn movable(&self, key: &u32) -> Option<Movable<u32>> {
        self.tracks.iter().find(|m| m.key() == key).cloned()
    }
    fn attached(&self, net: u32, at: P, span: (usize, usize)) -> Vec<Movable<u32>> {
        self.tracks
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

const NEED: i64 = 100_000;

struct F;

impl Clearances<u32> for F {
    fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
        NEED
    }
    fn reach(&self) -> i64 {
        NEED
    }
}

fn world(seed: u64) -> W {
    let mut r = rng(seed);
    let mut at = || {
        P::new(
            (r() % 30_000_000) as i64 - 5_000_000,
            (r() % 30_000_000) as i64 - 5_000_000,
        )
    };
    let pads = (0..4)
        .map(|k| {
            let p = at();
            Item {
                key: 100 + k,
                net: Some(90),
                layer: 0,
                fixed: true,
                blocks: Blocks::All,
                body: Body::stroke(p, P::new(p.x + 500_000, p.y), 500_000),
            }
        })
        .collect();
    // Each dips towards whatever passes below it, its ends held away.
    let tracks = (0..6)
        .map(|k| {
            let p = at();
            let to = |dx: i64, dy: i64| P::new(p.x + dx, p.y + dy);
            Movable::Track {
                key: k,
                net: 80 + k,
                layer: 0,
                pts: vec![
                    p,
                    to(1_500_000, -1_500_000),
                    to(3_500_000, -1_500_000),
                    to(5_000_000, 0),
                ],
                width: 200_000,
                radius: 0,
            }
        })
        .collect();
    W { pads, tracks }
}

fn run(seed: u64) -> String {
    let w = world(seed);
    let mut r = rng(seed ^ 0x5A5A);
    let mut pick = |n: u64| r() % n;
    let n = 2 + pick(7) as usize;
    let widths: Vec<i64> = (0..n).map(|_| 100_000 + 50_000 * pick(3) as i64).collect();
    let pitch = 300_000 + 50_000 * pick(3) as i64;
    let corners = [Corners::Deg45, Corners::Deg90][pick(2) as usize];
    let posture = [Posture::Straight, Posture::Diagonal][pick(2) as usize];
    let mode = [Mode::Shove, Mode::Walkaround, Mode::Strict][pick(3) as usize];
    let mut at = || {
        P::new(
            (pick(200) * 100_000) as i64,
            // Off the axes too, for roundings on a diagonal.
            (pick(20_000_000)) as i64,
        )
    };
    let points: Vec<P> = (0..2 + seed as usize % 4).map(|_| at()).collect();
    let centre = centreline(&points, posture, corners);
    if centre.len() < 2 {
        return "Point".into();
    }
    // The order, against its definition.
    let from: Vec<P> = (0..n).map(|_| at()).collect();
    let to: Vec<P> = (0..n).map(|_| at()).collect();
    let side = |a: P, b: P, p: P| orient(a, b, p);
    let m = centre.len();
    let (s, e): (Vec<i128>, Vec<i128>) = (0..n)
        .map(|k| {
            (
                side(centre[0], centre[1], from[k]),
                side(centre[m - 2], centre[m - 1], to[k]),
            )
        })
        .unzip();
    match order(&centre, &from, &to) {
        Ok(o) => {
            for (i, &a) in o.iter().enumerate() {
                for &b in &o[i + 1..] {
                    // Within the rows' tolerance, chained over the lanes.
                    let row = |v: &[i128], x: P, y: P| {
                        let d = y.minus(x);
                        let r = i128::from(ROW) * n as i128;
                        let off = v[b] - v[a];
                        off <= 0 || off * off <= r * r * (d.0 * d.0 + d.1 * d.1)
                    };
                    assert!(
                        row(&s, centre[0], centre[1]) && row(&e, centre[m - 2], centre[m - 1]),
                        "seed {seed}: {o:?}"
                    );
                }
            }
        }
        Err(pairs) => {
            assert!(!pairs.is_empty());
            for (a, b) in pairs {
                assert!(a < b && s[a] != s[b] && (s[a] > s[b]) == (e[a] < e[b]));
            }
        }
    }
    let lanes = match band(&centre, &widths, pitch, &|_, _| NEED) {
        Ok(l) => l,
        Err(t) => {
            assert!(centre.contains(&t.at) && t.lane < n, "seed {seed}: {t:?}");
            return format!("TooTight {t:?}");
        }
    };
    let nets: Vec<u32> = (1..=n as u32).collect();
    let got = match lay(&lanes, &nets, &widths, 0, mode, Caps::DEFAULT, &[], &w, &F) {
        Ok(g) => g,
        Err((k, why)) => {
            assert!(k < n);
            return format!("Refused {k} {why:?}");
        }
    };
    if mode != Mode::Shove {
        assert!(got.shoved.is_empty(), "seed {seed}: only a shove pushes");
    }
    // Each segment at the pitch from the next lane's, on its left.
    for k in 1..n {
        for i in 1..m {
            let (a, b) = (lanes[k][i - 1], lanes[k][i]);
            let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let len = ryu_math::sqrt(dx * dx + dy * dy);
            for p in [lanes[k - 1][i - 1], lanes[k - 1][i]] {
                let d = orient(a, b, p) as f64 / len;
                // Within the growth and the roundings of a short segment's
                // direction, nanometres.
                let slack = 6.0
                    + 4.0 * (d.abs() + (p.x - a.x).abs() as f64 + (p.y - a.y).abs() as f64) / len;
                assert!(
                    (d - pitch as f64).abs() <= slack,
                    "seed {seed} lane {k} segment {i}: {d} against {pitch}"
                );
            }
        }
    }
    let bodies: Vec<Body> = got
        .runs
        .iter()
        .map(|r| stroke_body(&r.edges, r.width))
        .collect();
    let folded = (1..n).any(|k| measure::closer(&bodies[k - 1], &bodies[k], NEED) != Verdict::No);
    for b in &bodies {
        for p in &w.pads {
            assert_eq!(
                measure::closer(b, &p.body, NEED),
                Verdict::No,
                "seed {seed}"
            );
        }
        for (_, now) in &got.shoved {
            let now = now.body(0).unwrap();
            assert_eq!(measure::closer(b, &now, NEED), Verdict::No, "seed {seed}");
        }
    }
    let how = if folded {
        "Folded"
    } else if got.shoved.is_empty() {
        "Laid"
    } else {
        "Shoved"
    };
    format!("{how} {lanes:?} {:?}", got.shoved)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryu-route --release"
)]
fn lanes_hold_their_pitch_and_clear_and_are_alike_on_any_thread_count() {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one: Vec<String> = pool(1).install(|| (0..1024).map(run).collect());
    let eight: Vec<String> = pool(8).install(|| (0..1024).map(run).collect());
    assert_eq!(one, eight);
    let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
    for s in &one {
        *kinds.entry(s.split(' ').next().unwrap()).or_default() += 1;
    }
    println!("bands: {kinds:?}");
    let laid = |k: &str| kinds.get(k).copied().unwrap_or(0);
    assert!(laid("Laid") + laid("Shoved") >= 32, "{kinds:?}");
    // Self-crossing centrelines fold; most don't cross.
    assert!(laid("Folded") * 2 < laid("Laid"), "{kinds:?}");
    assert!(laid("Shoved") >= 4, "{kinds:?}");
}

/// A band whose lanes end on copper of their own nets just beside it: a
/// via, a track's end on a via, or a point along a track.
fn ended(seed: u64) -> (&'static str, String) {
    let mut r = rng(seed ^ 0xE17D);
    let mut pick = |n: u64| (r() % n) as i64;
    let n = 2 + pick(5) as usize;
    let widths = vec![150_000; n];
    let x = 3_000_000 + pick(6_000_000);
    let points = [
        P::new(0, 0),
        P::new(x, pick(3) * 1_000_000 - 1_000_000),
        P::new(x + 6_000_000, 0),
    ];
    let mode = [Mode::Shove, Mode::Walkaround, Mode::Strict][seed as usize % 3];
    let centre = centreline(&points, Posture::Straight, Corners::Deg45);
    let Ok(lanes) = band(&centre, &widths, 300_000, &|_, _| NEED) else {
        return ("TooTight", String::new());
    };
    let nets: Vec<u32> = (1..=n as u32).collect();
    // One to three pieces beside an outer lane, each of another lane's net,
    // some of them where that net's entry or exit will join it.
    let (mut copper, mut holds) = (Vec::new(), Vec::new());
    for i in 0..1 + pick(3) as u32 {
        let up = pick(2) == 0;
        let l = if up { &lanes[0] } else { &lanes[n - 1] };
        let out = if up { 1 } else { -1 };
        let s = &l[pick(l.len() as u64 - 1) as usize..][..2];
        let t = pick(1_000);
        let on = |a: i64, b: i64| a + (b - a) / 1_000 * t;
        let off = 250_000 + pick(500_000);
        let at = P::new(on(s[0].x, s[1].x), on(s[0].y, s[1].y) + out * off);
        let far = P::new(at.x + pick(2_000_000) - 1_000_000, at.y + out * 2_000_000);
        // Never the outer lane's own net, which it wouldn't push.
        let k = if up {
            1 + pick(n as u64 - 1)
        } else {
            pick(n as u64 - 1)
        };
        let net = nets[k as usize];
        let key = 10 * i;
        copper.push(Movable::Track {
            key,
            net,
            layer: 0,
            pts: vec![at, far],
            width: 150_000,
            radius: 0,
        });
        copper.push(Movable::Via {
            key: key + 1,
            net,
            at,
            diameter: 500_000,
            drill: 250_000,
            span: (0, 1),
            diameters: Vec::new(),
        });
        let mid = P::new((at.x + far.x) / 2, (at.y + far.y) / 2);
        match pick(4) {
            0 => {}
            1 => holds.push(Hold {
                net,
                at: mid,
                layers: vec![0],
            }),
            _ => holds.push(Hold {
                net,
                at,
                layers: vec![0, 1],
            }),
        }
    }
    let w = W {
        pads: Vec::new(),
        tracks: copper,
    };
    let got = match lay(
        &lanes,
        &nets,
        &widths,
        0,
        mode,
        Caps::DEFAULT,
        &holds,
        &w,
        &F,
    ) {
        Ok(g) => g,
        Err((k, why)) => return ("Refused", format!("{k} {why:?}")),
    };
    // Every lane is joined end to end: its copper runs where it was asked,
    // what its entry and exit go to is still there, and every track that
    // ended on a via still does.
    let mut now = w.tracks.clone();
    for (was, m) in &got.shoved {
        *now.iter_mut().find(|x| x.key() == was.key()).unwrap() = m.clone();
    }
    for (run, l) in got.runs.iter().zip(&lanes) {
        assert_eq!(&run.pts, l, "seed {seed}");
    }
    for h in &holds {
        for &l in &h.layers {
            let under = |all: &[Movable<u32>]| {
                all.iter().filter(|m| m.net() == h.net).any(|m| {
                    m.body(l)
                        .is_some_and(|b| measure::within(&Body::point(h.at), &b, 0) != Verdict::No)
                })
            };
            assert!(under(&w.tracks), "seed {seed}: the seed's own ends");
            assert!(under(&now), "seed {seed}: net {} left {:?}", h.net, h.at);
        }
    }
    for pair in now.chunks(2) {
        assert!(
            pair[0].ends().contains(&pair[1].ends()[0]),
            "seed {seed}: {pair:?}"
        );
    }
    let how = match (holds.is_empty(), got.shoved.is_empty()) {
        (true, _) => "Free",
        (false, true) => "Ended",
        (false, false) => "EndedShoved",
    };
    (how, format!("{:?}", got.shoved))
}

/// Whatever the mode, a band laid leaves every lane's ends where its entry
/// and exit will be laid to (#2169's review: a lane once pushed another's
/// own via or track from under its entry).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryu-route --release"
)]
fn a_band_laid_leaves_every_lane_joined_end_to_end() {
    let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
    for seed in 0..3_072 {
        *kinds.entry(ended(seed).0).or_default() += 1;
    }
    println!("ended bands: {kinds:?}");
    let laid = |k: &str| kinds.get(k).copied().unwrap_or(0);
    assert!(laid("Ended") >= 64, "{kinds:?}");
    // Other copper is still pushed while the ends are held.
    assert!(laid("EndedShoved") >= 32, "{kinds:?}");
}
