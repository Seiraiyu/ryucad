//! ryueda 17.B: on seeded two-layer worlds of pads and walls, every
//! guide's steps either route with every run clear of the fixed items by
//! their clearance, or the router refuses them with a typed refusal; and
//! the guides are the same on one thread and eight.

use ryu_board::geom::{Point as P, Rect};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::leg::{Corners, Posture};
use ryu_route::route::{Ask, Mode, edges_clear, route};
use ryu_route::search::{Search, guides};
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

struct W(Vec<Item<u32>>);

impl Obstacles<u32> for W {
    fn near(&self, l: usize, b: &Body, d: i64) -> Vec<Item<u32>> {
        self.0
            .iter()
            .filter(|i| i.layer == l && measure::within(b, &i.body, d) != Verdict::No)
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

/// Twelve pads on each layer, and on the top a wall across the route on
/// every third seed (so the guide must change layer or go round it).
fn world(seed: u64) -> W {
    let mut r = rng(seed);
    let mut items: Vec<Item<u32>> = (0..24)
        .map(|k| {
            let x = (r() % 18_000_000) as i64 + 1_000_000;
            let y = (r() % 8_000_000) as i64 - 4_000_000;
            Item {
                key: k,
                net: Some(9),
                layer: (k % 2) as usize,
                fixed: true,
                blocks: Blocks::All,
                body: Body::stroke(P::new(x - 300_000, y), P::new(x + 300_000, y), 600_000),
            }
        })
        .collect();
    if seed.is_multiple_of(3) {
        items.push(Item {
            key: 99,
            net: Some(9),
            layer: 0,
            fixed: true,
            blocks: Blocks::All,
            body: Body::stroke(
                P::new(10_000_000, -9_000_000),
                P::new(10_000_000, 9_000_000),
                500_000,
            ),
        });
    }
    W(items)
}

fn ask() -> Ask {
    Ask {
        net: 1,
        from: P::new(0, 0),
        to: P::new(20_000_000, 0),
        layer: 0,
        steps: vec![],
        corners: Corners::Deg45,
        posture: Posture::Straight,
        radius: 0,
        width: vec![200_000; 2],
        via_diameter: 600_000,
        grid: 50_000,
        via_search: 2_000_000,
        sides: Vec::new(),
        via_prefer: None,
        detour_factor: 4,
        mode: Mode::Walkaround,
        caps: Caps::DEFAULT,
    }
}

fn search(a: &Ask) -> Search {
    Search {
        net: a.net,
        from: a.from,
        to: a.to,
        layer: 0,
        ends: vec![0],
        allowed: vec![true; 2],
        width: a.width.clone(),
        via_diameter: a.via_diameter,
        via_span: Some((0, 1)),
        pitch: 400_000,
        shove: false,
        bounds: Rect::new(
            P::new(-2_000_000, -10_000_000),
            P::new(22_000_000, 10_000_000),
        ),
        candidates: 3,
        corners: a.corners,
        posture: a.posture,
    }
}

/// One world: whether the route as asked is refused, and if so each
/// guide's outcome (every routed run checked clear).
fn run(seed: u64) -> String {
    let w = world(seed);
    let a = ask();
    if route(&a, &w, &F).is_ok() {
        return format!("{seed} direct\n");
    }
    let (gs, done) = guides(&search(&a), &w, &F);
    let mut out = format!("{seed} refused {} {}\n", gs.len(), done.expanded);
    for g in &gs {
        let mut t = a.clone();
        t.steps = g.steps.clone();
        match route(&t, &w, &F) {
            Ok(r) => {
                for run in &r.runs {
                    assert!(
                        edges_clear(&run.edges, run.layer, t.net, run.width, &w, &F),
                        "seed {seed}: {g:?}"
                    );
                }
                out += "routed\n";
            }
            Err(e) => out += &format!("{e:?}\n"),
        }
    }
    out
}

/// On 256 seeded two-layer worlds: where the route as asked is refused,
/// one of the three guides routes it, clear, in at least three worlds of
/// four (79 of 94 when written); the same on one thread and eight.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryu-route --release --test search_props"
)]
fn guides_rescue_refused_routes_and_are_alike_on_any_thread_count() {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one = pool(1).install(|| (0..256).map(run).collect::<String>());
    let eight = pool(8).install(|| (0..256).map(run).collect::<String>());
    assert_eq!(one, eight, "one thread and eight");
    let (mut refused, mut rescued) = (0, 0);
    let lines: Vec<&str> = one.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let head: Vec<&str> = lines[i].split(' ').collect();
        i += 1;
        if head[1] != "refused" {
            continue;
        }
        refused += 1;
        let n: usize = head[2].parse().unwrap();
        if lines[i..i + n].contains(&"routed") {
            rescued += 1;
        }
        i += n;
    }
    println!("search props: 256 worlds, {refused} refused as asked, {rescued} rescued by a guide");
    assert!(refused > 0);
    assert!(rescued * 4 >= refused * 3, "{rescued} of {refused}");
}

/// ryueda 24.A (design 1731): every guide the search returns is laid by
/// the walk. A guide the router's walk refuses (`Blocked`, `Ambiguous`,
/// `NoRoom`) means the search and the walk saw the board differently: on
/// round 3's RP2040 board 42 of 42 guides on its long connections were.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryu-route --release --test search_props"
)]
fn every_guide_the_search_returns_is_walked() {
    use ryu_route::walk::Refusal;
    let mut refused: Vec<String> = Vec::new();
    let mut guides_seen = 0;
    for seed in 0..256 {
        let w = world(seed);
        let a = ask();
        if route(&a, &w, &F).is_ok() {
            continue;
        }
        let (gs, _) = guides(&search(&a), &w, &F);
        for (k, g) in gs.iter().enumerate() {
            guides_seen += 1;
            let mut t = a.clone();
            t.steps = g.steps.clone();
            if let Err(e) = route(&t, &w, &F)
                && matches!(
                    e,
                    Refusal::Blocked { .. } | Refusal::Ambiguous { .. } | Refusal::NoRoom { .. }
                )
            {
                refused.push(format!("seed {seed} guide {k}: {e:?}"));
            }
        }
    }
    println!(
        "search props: {guides_seen} guides, {} refused by the walk",
        refused.len()
    );
    assert!(
        refused.is_empty(),
        "{} guides refused by the walk; first: {:?}",
        refused.len(),
        &refused[..refused.len().min(5)]
    );
}
