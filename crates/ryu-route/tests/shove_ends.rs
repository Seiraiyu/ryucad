//! A shoved route holds the via it ends on (ryueda 27.D, #2172): on the
//! issue's random vias, its 67 listed seeds, whose end via a chain of
//! pushes used to move.

use ryu_board::geom::Point as P;
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::leg::{Corners, Posture};
use ryu_route::route::{Ask, Mode, route};
use ryu_route::shove::Caps;
use ryu_route::world::*;

struct W(Vec<Movable<u32>>);

impl Obstacles<u32> for W {
    fn near(&self, l: usize, b: &Body, d: i64) -> Vec<Item<u32>> {
        let mut o: Vec<_> = self.0.iter().flat_map(|m| self.items_of(m)).collect();
        o.retain(|i| i.layer == l && measure::within(b, &i.body, d) != Verdict::No);
        o.sort_by_key(|i| i.key);
        o
    }
    fn movable(&self, k: &u32) -> Option<Movable<u32>> {
        self.0.iter().find(|m| m.key() == k).cloned()
    }
}

struct F(i64);

impl Clearances<u32> for F {
    fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
        self.0
    }
    fn reach(&self) -> i64 {
        self.0
    }
}

fn via(key: u32, at: P, d: i64) -> Movable<u32> {
    Movable::Via {
        key,
        net: key,
        at,
        diameter: d,
        drill: d / 2,
        span: (0, 1),
        diameters: vec![],
    }
}

/// A row of the issue's table: its clearances, the end via, how many
/// other vias.
type Row = ([i64; 3], i64, u32);

const ROWS: [Row; 2] = [
    ([100_000, 200_000, 300_000], 500_000, 2),
    ([200_000, 500_000, 900_000], 400_000, 3),
];

/// What became of one seed's route: `None` where its vias start too
/// close, else whether it was laid, and whether its end via moved.
fn go(seed: u64, (needs, end_d, others): Row) -> Option<(bool, bool)> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut r = |n: i64| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s % n as u64) as i64
    };
    let need = needs[r(3) as usize];
    let to = P::new(4_000_000, r(2_000_000) - 1_000_000);
    let mut m = vec![via(1, to, end_d)];
    for k in 0..others {
        let d = 400_000 + 100_000 * r(5);
        let at = P::new(2_500_000 + r(2_500_000), r(3_000_000) - 1_500_000);
        m.push(via(2 + k, at, d));
    }
    let b: Vec<_> = m.iter().map(|m| m.body(0).unwrap()).collect();
    let apart = |i: usize, j: usize| measure::closer(&b[i], &b[j], need) == Verdict::No;
    if !(0..b.len()).all(|i| (0..i).all(|j| apart(i, j))) {
        return None;
    }
    let ask = Ask {
        net: 1,
        from: P::new(0, 0),
        to,
        layer: 0,
        steps: vec![],
        corners: Corners::Deg45,
        posture: [Posture::Straight, Posture::Diagonal][r(2) as usize],
        radius: 0,
        width: vec![150_000; 2],
        via_diameter: 500_000,
        grid: 50_000,
        via_search: 2_000_000,
        detour_factor: 3,
        mode: Mode::Shove,
        caps: Caps::DEFAULT,
        via_prefer: None,
        sides: vec![],
    };
    Some(match route(&ask, &W(m), &F(need)) {
        Err(_) => (false, false),
        Ok(got) => {
            assert_eq!(*got.runs[0].pts.last().unwrap(), to, "seed {seed}");
            (true, got.shoved.iter().any(|(a, _)| *a.key() == 1))
        }
    })
}

#[test]
fn a_shove_never_moves_the_via_the_route_ends_on() {
    let first = [
        1451, 16286, 23728, 30949, 33316, 42386, 48030, 49733, 54825, 73321, 75262, 94248, 105861,
        116983, 120010, 122002, 122696, 136837, 143155, 162030, 169492, 171395, 173576, 173750,
        188661, 190505, 195742,
    ];
    let second = [
        67421, 71553, 94084, 94955, 104279, 154013, 179527, 179543, 185253, 195224, 234307, 242897,
        266836, 283957, 285974, 293350, 330652, 342455, 344299, 347083, 354622, 357294, 370454,
        403786, 436015, 436094, 448050, 465831, 471782, 496376, 496651, 502042, 505992, 510013,
        516508, 519085, 521470, 551816, 578136, 590296,
    ];
    for (row, seeds) in [(ROWS[0], &first[..]), (ROWS[1], &second[..])] {
        for &seed in seeds {
            let (_, moved) = go(seed, row).expect("a listed seed's vias are apart");
            assert!(!moved, "seed {seed}: its end via moved");
        }
    }
}

/// The issue's whole table, counted: how many routes are laid, and how
/// many move their end via. Prints both, and each seed refused.
#[test]
#[ignore = "a count, not a check: cargo test -p ryu-route --release --test shove_ends -- --ignored --nocapture"]
fn how_many_routes_are_laid() {
    use rayon::prelude::*;
    for (row, seeds) in [(ROWS[0], 200_000u64), (ROWS[1], 600_000)] {
        let got: Vec<(u64, bool, bool)> = (1..seeds)
            .into_par_iter()
            .filter_map(|s| go(s, row).map(|(laid, moved)| (s, laid, moved)))
            .collect();
        let laid = got.iter().filter(|x| x.1).count();
        let moved = got.iter().filter(|x| x.2).count();
        println!(
            "{row:?}: laid {laid} of {}, end via moved {moved}",
            got.len()
        );
        for (s, ..) in got.iter().filter(|x| !x.1) {
            println!("refused {} {s}", row.2);
        }
    }
}
