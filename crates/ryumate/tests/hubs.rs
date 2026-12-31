//! Groups of bodies that hang on a few hubs, diagnosed by those hubs and
//! as every group was before (`solve_hubs_past`): the same states, the
//! same counts of freedoms and steps, the same mates named and the same
//! poses to the bit, whatever the mates repeat, contradict or nearly do.

mod common;

use common::*;
use proptest::prelude::*;
use ryukei_testkit::Lcg;
use ryumate::{Assembly, Kind, Limits, Mate, Pose, Solved, solve, solve_hubs_past};
use ryusketch::core::diagnose::WHOLE_LIMIT;

fn mate(kind: Kind, a: (u32, Pose), b: (u32, Pose)) -> Mate {
    Mate {
        kind,
        a: on(a.0, a.1),
        b: on(b.0, b.1),
        limits: Limits::NONE,
    }
}

/// `stacks` stacks of one to three bodies on `hubs` hubs, the first hub
/// free, hinged or fastened to a fixed base, the others mated to the one
/// before or hanging free; each stack's bodies on one another and its
/// first on a hub, by kinds drawn at random. Everything holds.
fn hung(g: &mut Lcg, hubs: u32, stacks: u32, size: f64, fastened: bool) -> Assembly {
    let mut asm = Assembly::default();
    asm.bodies.insert(0, fixed(pose(g, size)));
    let mut next = 1000;
    let mut join = |asm: &mut Assembly, g: &mut Lcg, a: u32, b: u32, near: f64| {
        let (k, motion) = if fastened {
            (Kind::Fastened, Pose::IDENTITY)
        } else {
            kind(g, near)
        };
        let fa = pose(g, near);
        let fb = pose(g, near);
        let at = asm.bodies[&a]
            .pose
            .then_after(&fa)
            .then_after(&motion)
            .then_after(&fb.inverse());
        asm.bodies.insert(b, free(at));
        asm.mates.insert(next, mate(k, (a, fa), (b, fb)));
        next += 1;
    };
    for h in 1..=hubs {
        match (h, g.next_u64() % 3) {
            (1, 0) => join(&mut asm, g, 0, 1, size),
            (1, _) => {
                let at = pose(g, size);
                asm.bodies.insert(1, free(at));
            }
            _ => join(&mut asm, g, h - 1, h, size),
        }
    }
    let mut id = 100;
    for s in 0..stacks {
        let mut on = 1 + s % hubs;
        for k in 0..1 + g.next_u64() % 3 {
            join(&mut asm, g, on, id, if k == 0 { size } else { size * 0.1 });
            on = id;
            id += 1;
        }
    }
    asm
}

/// Everything a solve says but its free motions' coordinates.
fn said(s: &Solved) -> impl PartialEq + std::fmt::Debug + use<> {
    let r = &s.report;
    let bodies: Vec<_> = r
        .bodies
        .iter()
        .map(|(id, b)| {
            let f = &b.freedom;
            (*id, b.state, f.dof, f.translations.len(), f.rotations.len())
        })
        .collect();
    (
        (s.poses.clone(), bodies, r.mates.clone()),
        (r.converged, r.iterations, r.changed, r.state, r.dof),
        (r.redundant.clone(), r.conflicting.clone(), r.values.clone()),
    )
}

/// The furthest apart a free motion is told by the two, meters and
/// radians.
fn apart(a: &Solved, b: &Solved) -> f64 {
    let coords = |s: &Solved| -> Vec<f64> {
        let mut out = Vec::new();
        for b in s.report.bodies.values() {
            out.extend(b.freedom.translations.iter().flatten());
            for r in &b.freedom.rotations {
                out.extend(r.direction.iter().chain(&r.through));
            }
        }
        out
    };
    let pairs = coords(a).into_iter().zip(coords(b));
    pairs.map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
}

/// What is wrong with a group, if anything.
#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    /// A stack's mate twice: redundant.
    Twice,
    /// A stack's mate twice, once moved off: in conflict.
    Against,
    /// The mate twice, once off by this much: near both.
    Nearly(f64),
    /// A second mate, of another kind, between bodies already mated.
    Another,
    /// A crank hinged to a hub and a rod from it back to the hub, this many
    /// radians from in line: at dead centre the rod says nothing of the
    /// crank's turn.
    DeadCentre(f64),
    /// Two stacks' ends mated to each other: a loop through the hubs.
    Loop,
}

fn spoil(asm: &mut Assembly, g: &mut Lcg, fault: Fault, size: f64) {
    let ids: Vec<u32> = asm.mates.keys().copied().collect();
    let m = ids[(g.next_u64() % ids.len() as u64) as usize];
    let mut again = asm.mates[&m];
    match fault {
        Fault::None => return,
        Fault::Twice => {}
        Fault::Against => again.a.frame.origin[0] += size * 0.1,
        Fault::Nearly(by) => {
            again.a.frame = nudged(g, &again.a.frame, by, by * size);
        }
        Fault::Another => again.kind = Kind::Ball,
        Fault::DeadCentre(by) => {
            let at = pose(g, size);
            let hub = asm.bodies[&1].pose.then_after(&at);
            let (crank, rod) = (moved([size * 0.1, 0.0, 0.0]), moved([size * 0.2, 0.0, 0.0]));
            let along = turned([0.0, 0.0, 1.0], by, crank.origin);
            asm.bodies.insert(90, free(hub));
            asm.bodies.insert(91, free(hub.then_after(&along)));
            let hinge = Kind::Revolute { angle: None };
            asm.mates
                .insert(4998, mate(hinge, (1, at), (90, Pose::IDENTITY)));
            asm.mates
                .insert(4999, mate(Kind::Ball, (90, crank), (91, Pose::IDENTITY)));
            let end = at.then_after(&along).then_after(&rod);
            again = mate(Kind::Ball, (1, end), (91, rod));
        }
        Fault::Loop => {
            let bodies: Vec<u32> = asm.bodies.keys().copied().filter(|b| *b >= 100).collect();
            let (a, b) = (bodies[0], bodies[bodies.len() - 1]);
            let f = asm.bodies[&a]
                .pose
                .inverse()
                .then_after(&asm.bodies[&b].pose);
            again = mate(Kind::Fastened, (a, f), (b, Pose::IDENTITY));
        }
    }
    asm.mates.insert(5000, again);
}

/// A tenth multiplied by itself `e` times.
fn tenth(e: i32) -> f64 {
    (0..e).fold(1.0, |x, _| x * 0.1)
}

/// `asm` read densely and with pieces past `past` variables read by their
/// hubs, which must say the same; how many were, and how far apart the
/// two tell the free motions.
fn alike(asm: &Assembly, past: usize) -> (usize, f64) {
    let (dense, none) = solve_hubs_past(asm, usize::MAX).unwrap();
    assert_eq!(none, 0);
    let (hubs, by) = solve_hubs_past(asm, past).unwrap();
    assert_eq!(said(&dense), said(&hubs));
    let apart = apart(&dense, &hubs);
    (by, apart)
}

/// A free plate with `n` screws fastened to it, in rows of 20.
fn plate(n: u32) -> Assembly {
    let mut asm = Assembly::default();
    asm.bodies.insert(0, free(moved([0.0, 0.0, 0.01])));
    for k in 0..n {
        let (x, y) = (0.02 * f64::from(k % 20), 0.03 * f64::from(k / 20));
        asm.bodies.insert(1 + k, free(moved([x, y, 0.015])));
        let (a, b) = ((0, moved([x, y, 0.005])), (1 + k, Pose::IDENTITY));
        asm.mates.insert(1000 + k, mate(Kind::Fastened, a, b));
    }
    asm
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(60))]

    #[test]
    fn hubs_say_what_the_whole_piece_does(
        seed in any::<u64>(),
        hubs in 1u32..4,
        stacks in 17u32..26,
        size in 0.001f64..20.0,
        fastened in any::<bool>(),
        off in any::<bool>(),
        fault in prop_oneof![
            2 => Just(Fault::None),
            1 => Just(Fault::Twice),
            1 => Just(Fault::Against),
            1 => (4i32..13).prop_map(|e| Fault::Nearly(tenth(e))),
            1 => Just(Fault::Another),
            3 => (0i32..13).prop_map(|e| Fault::DeadCentre(tenth(e))),
            1 => Just(Fault::Loop),
        ],
    ) {
        let mut g = Lcg::new(seed);
        let mut asm = hung(&mut g, hubs, stacks, size, fastened);
        spoil(&mut asm, &mut g, fault, size);
        if off {
            jostle(&mut asm, &mut g, 0.02, size * 0.005);
        }
        alike(&asm, 0);
    }
}

/// How many pieces were read by their hubs, the free motions told alike.
fn by_hubs(asm: &Assembly, past: usize) -> usize {
    let (by, apart) = alike(asm, past);
    assert!(apart < 1e-9, "{apart:e}");
    by
}

/// `asm` with nothing on its fixed base, so its hubs are free.
fn afloat(mut asm: Assembly) -> Assembly {
    asm.mates.retain(|_, m| m.a.on != ryumate::On::Body(0));
    asm
}

/// The random comparison above does read by hubs: screws on one plate, on
/// two with a third between them, and a crank well clear of dead centre.
#[test]
fn small_groups_can_be_read_by_their_hubs() {
    assert_eq!(by_hubs(&plate(20), 0), 1);
    let mut g = Lcg::new(2729);
    for hubs in 1..4 {
        let mut asm = afloat(hung(&mut g, hubs, 24, 0.1, true));
        assert_eq!(by_hubs(&asm, 0), 1, "{hubs} hubs");
        spoil(&mut asm, &mut g, Fault::DeadCentre(1.0), 0.1);
        assert_eq!(by_hubs(&asm, 0), 1, "{hubs} hubs and a crank");
    }
}

/// A group of at most `WHOLE_LIMIT` unknowns keeps the reading it had, to
/// the bit; one of more is read by its hubs.
#[test]
fn the_limit_decides() {
    let (under, past) = (plate(165), plate(166));
    assert_eq!(by_hubs(&under, WHOLE_LIMIT), 0);
    let (s, by) = solve_hubs_past(&past, WHOLE_LIMIT).unwrap();
    assert_eq!(by, 1);
    assert_eq!(solve(&past).unwrap(), s);
    assert_eq!((s.report.dof, s.report.iterations), (6, 0));
}

/// Groups past the limit, with and without mates that repeat, contradict
/// or nearly do, against the dense reading: seconds each, so in release
/// builds only.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn large_groups_say_what_the_whole_piece_does() {
    // Finding which mates are at fault reads the piece again and again, so
    // those are drawn with fastened mates alone.
    let cases = [
        (Fault::None, true, Some(1)),
        (Fault::None, false, None),
        (Fault::DeadCentre(1.0), true, Some(1)),
        (Fault::DeadCentre(1e-9), true, Some(0)),
        (Fault::Twice, true, Some(0)),
        (Fault::Against, true, Some(0)),
        (Fault::Nearly(1e-9), true, Some(0)),
    ];
    std::thread::scope(|s| {
        for (k, (fault, fastened, want)) in cases.into_iter().enumerate() {
            s.spawn(move || {
                let mut g = Lcg::new(0x2729 + k as u64);
                let mut asm = afloat(hung(&mut g, 2, 95, 0.2, fastened));
                spoil(&mut asm, &mut g, fault, 0.2);
                assert!(6 * (asm.bodies.len() - 1) > WHOLE_LIMIT);
                let got = by_hubs(&asm, WHOLE_LIMIT);
                assert!(want.is_none_or(|w| got == w), "{fault:?}: {got}");
            });
        }
    });
}
