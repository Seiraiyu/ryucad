//! The hole rules at, just inside and just outside their limits.

use ryukei::interval::Interval;
use ryumfg::{
    Access, Bound, Corner, Corners, Entry, Facts, Gap, Gaps, Hole, Holes, Level, Limit, Outcome,
    Passed, Place, Plain, Severity, Spared, Thread, Unsure, Var, Verdict, Way, fold, rules,
};

fn at(x: f64) -> Interval {
    Interval::point(x)
}

/// A plain hole, millimetres.
fn hole(diameter: f64, depth: f64) -> Hole {
    Hole {
        features: vec!["h".into()],
        members: vec!["p/h/a".into()],
        at: [0.0; 3],
        diameter: at(diameter / 1e3),
        depth: at(depth / 1e3),
        doubt: None,
        thread: Thread::None,
    }
}

fn tapped(nominal: f64, length: f64, plain: Plain) -> Hole {
    Hole {
        thread: Thread::Known {
            nominal: at(nominal / 1e3),
            length: at(length / 1e3),
            plain,
        },
        ..hole(nominal * 0.85, length + 10.0)
    }
}

fn below(mm: f64) -> Plain {
    Plain::Below(at(mm / 1e3))
}

fn entry(limit: Limit, bound: Bound, what: Option<&str>) -> Entry {
    Entry {
        limit,
        level: Level::Advised,
        bound,
        what: what.map(str::to_owned),
    }
}

fn times(k: f64) -> Limit {
    Limit::Times(Var::Diameter, at(k))
}

/// The generic profile's.
fn limits(rule: &str) -> Vec<Entry> {
    match rule {
        "drill_diameter" => {
            vec![entry(Limit::Length(at(0.0629 * 0.0254)), Bound::Min, None)]
        }
        "hole_depth" => vec![entry(times(10.0), Bound::Max, None)],
        "inner_corner_radius" => {
            let fifth = Limit::Times(Var::Depth, at(0.2));
            let least = Limit::Length(at(1.5875e-3));
            vec![entry(Limit::Max(vec![fifth, least]), Bound::Min, None)]
        }
        "slot_width" => vec![entry(Limit::Length(at(3.175e-3)), Bound::Min, None)],
        _ => vec![
            entry(times(3.0), Bound::Max, Some("length")),
            entry(times(0.5), Bound::Min, Some("plain")),
        ],
    }
}

fn facts(holes: &Holes) -> Facts {
    Facts {
        holes: holes.clone(),
        ..Facts::default()
    }
}

fn run_with(rule: &str, holes: &[Hole], limits: &[Entry]) -> Outcome {
    let part = Facts {
        holes: Holes {
            holes: holes.to_vec(),
            unsure: Vec::new(),
            passed: Vec::new(),
            counted: Default::default(),
        },
        ..Facts::default()
    };
    let rule = rules("cnc").iter().find(|r| r.name == rule).unwrap();
    (rule.run)(&part, limits)
}

fn run(rule: &str, holes: &[Hole]) -> Outcome {
    run_with(rule, holes, &limits(rule))
}

#[test]
fn each_rule_at_inside_and_outside_its_limit() {
    use Verdict::{Clear, Fault};
    let drill = 0.0629 * 25.4;
    for (rule, h, want) in [
        ("drill_diameter", hole(drill, 5.0), Clear),
        ("drill_diameter", hole(drill + 0.001, 5.0), Clear),
        ("drill_diameter", hole(drill - 0.001, 5.0), Fault),
        ("hole_depth", hole(5.0, 50.0), Clear),
        ("hole_depth", hole(5.0, 49.999), Clear),
        ("hole_depth", hole(5.0, 50.001), Fault),
        // M6, then 1/4-20, whose nominal is 6.35 mm.
        ("thread_depth", tapped(6.0, 18.0, below(3.0)), Clear),
        ("thread_depth", tapped(6.0, 18.001, below(3.0)), Fault),
        ("thread_depth", tapped(6.0, 18.0, below(2.999)), Fault),
        ("thread_depth", tapped(6.35, 19.05, below(3.175)), Clear),
        ("thread_depth", tapped(6.35, 19.06, Plain::Through), Fault),
        ("thread_depth", tapped(6.0, 12.0, Plain::Through), Clear),
    ] {
        let o = run(rule, std::slice::from_ref(&h));
        assert_eq!((o.verdict(), o.judged), (want, 1), "{rule} {h:?}");
    }
}

#[test]
fn a_tapped_hole_that_may_go_through_cant_be_said() {
    let o = run("thread_depth", &[tapped(6.0, 12.0, Plain::Unsure)]);
    assert_eq!(o.verdict(), Verdict::CannotSay);
    // Its thread is too long whether it does or not.
    let o = run("thread_depth", &[tapped(6.0, 20.0, Plain::Unsure)]);
    assert_eq!(o.verdict(), Verdict::Fault);
}

#[test]
fn bounds_that_hold_the_limit_cant_be_said() {
    let mut h = hole(5.0, 0.0);
    h.depth = Interval::new(0.03, 0.08).unwrap();
    h.doubt = Some("its wall has a gap");
    let f = fold(run("hole_depth", &[h.clone()]).raws);
    assert_eq!(
        (f[0].verdict, f[0].reason.as_str()),
        (Verdict::CannotSay, "its wall has a gap")
    );
    // A doubt that doesn't matter isn't told.
    h.depth = Interval::new(0.03, 0.04).unwrap();
    assert_eq!(run("hole_depth", &[h.clone()]).verdict(), Verdict::Clear);
    h.depth = Interval::new(0.06, 0.08).unwrap();
    assert_eq!(run("hole_depth", &[h]).verdict(), Verdict::Fault);
}

#[test]
fn threads_nobody_knows_and_pipe_threads_are_counted_not_judged() {
    let of = |thread: Thread| Hole {
        thread,
        ..hole(5.0, 10.0)
    };
    let o = run(
        "thread_depth",
        &[
            of(Thread::Unknown),
            of(Thread::Unknown),
            of(Thread::NotCovered),
        ],
    );
    assert!(o.idle());
    assert_eq!(
        o.skipped.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
        [2, 1]
    );
    let o = run(
        "thread_depth",
        &[of(Thread::Unknown), tapped(6.0, 12.0, below(4.0))],
    );
    assert!(!o.idle());
    assert_eq!((o.judged, o.verdict()), (1, Verdict::Clear));
    // Their drills are.
    assert_eq!(run("hole_depth", &[of(Thread::Unknown)]).judged, 1);
}

#[test]
fn a_part_without_holes_is_clear() {
    for r in rules("cnc") {
        let o = run(r.name, &[]);
        assert_eq!(
            (o.verdict(), o.idle(), o.judged),
            (Verdict::Clear, false, 0)
        );
        let mills = ["inner_corner_radius", "slot_width"].contains(&r.name);
        assert!(r.applies(None) && r.applies(Some("milled")));
        assert_eq!(r.applies(Some("turned")), !mills, "{}", r.name);
    }
    assert!(rules("print").is_empty() && rules("sheet_metal").is_empty());
}

#[test]
fn only_the_more_serious_level_is_told() {
    let advised = entry(times(4.0), Bound::Max, None);
    let least = Entry {
        level: Level::Least,
        ..entry(times(10.0), Bound::Max, None)
    };
    let both = [advised.clone(), least.clone()];
    let levels = |depth: f64| -> Vec<Level> {
        run_with("hole_depth", &[hole(5.0, depth)], &both)
            .raws
            .iter()
            .filter(|r| r.verdict == Verdict::Fault)
            .map(|r| r.limit.unwrap().level)
            .collect()
    };
    assert_eq!(levels(10.0), []);
    assert_eq!(levels(30.0), [Level::Advised]);
    assert_eq!(levels(60.0), [Level::Least]);
}

#[test]
fn what_couldnt_be_measured_is_said_by_the_rules_it_matters_to() {
    let u = |whole: bool| Unsure {
        reason: format!("whole {whole}"),
        features: vec!["f".into()],
        members: Vec::new(),
        at: None,
        whole,
    };
    let part = Holes {
        holes: Vec::new(),
        unsure: vec![u(true), u(false)],
        passed: Vec::new(),
        counted: Default::default(),
    };
    let said: Vec<usize> = rules("cnc")
        .iter()
        .map(|r| (r.run)(&facts(&part), &limits(r.name)).raws.len())
        .collect();
    assert_eq!(said, [2, 2, 1, 1, 1]);
    // The thread rule counts the lone wall, and isn't clear for it.
    let lone = Holes {
        unsure: vec![u(false)],
        ..Holes::default()
    };
    let r = rules("cnc").iter().find(|r| r.name == "thread_depth");
    let o = (r.unwrap().run)(&facts(&lone), &limits("thread_depth"));
    assert!(
        o.idle() && o.skipped.len() == 1 && o.skipped[0].1 == 1,
        "{o:?}"
    );
    // Every rule counts what was let go without proof, and only that.
    let dots = Holes {
        counted: [(Passed::Curved, 5), (Passed::Recess, 3)].into(),
        ..Holes::default()
    };
    for r in rules("cnc").iter().filter(|r| !r.by_method) {
        let o = (r.run)(&facts(&dots), &limits(r.name));
        assert!(
            o.idle() && o.skipped.len() == 1 && o.skipped[0].1 == 3,
            "{o:?}"
        );
    }
    // Nor is a rule without a limit clear.
    let o = run_with("hole_depth", &[hole(5.0, 1.0)], &[]);
    assert_eq!(o.verdict(), Verdict::CannotSay);
}

/// An inner edge, millimetres.
fn way(n: usize, radius: f64, depth: f64, access: Access) -> Way {
    Way {
        features: vec!["pocket".into()],
        members: vec![format!("p/b/{n:02}")],
        at: [n as f64, 0.0, 0.0],
        radius: at(radius / 1e3),
        depth: at(depth / 1e3),
        each_side: false,
        access,
    }
}

/// A reach from each side is told apart from a depth of the same size.
#[test]
fn a_reach_from_each_side_is_a_finding_of_its_own() {
    let each = Way {
        each_side: true,
        ..way(1, 1.0, 9.0, Access::Open)
    };
    let all = vec![vec![way(0, 1.0, 9.0, Access::Open)], vec![each]];
    let found = fold(corners(all, &limits("inner_corner_radius")).raws);
    let told: Vec<_> = found.iter().map(|f| (f.count, f.each_side)).collect();
    assert_eq!(told, [(1, false), (1, true)]);
}

fn corners(all: Vec<Vec<Way>>, limits: &[Entry]) -> Outcome {
    let part = Facts {
        corners: Corners {
            corners: all.into_iter().map(|ways| Corner { ways }).collect(),
            ..Corners::default()
        },
        ..Facts::default()
    };
    let r = rules("cnc")
        .iter()
        .find(|r| r.name == "inner_corner_radius");
    (r.unwrap().run)(&part, limits)
}

#[test]
fn an_inner_corner_is_judged_by_its_best_edge() {
    use Access::{Closed, Open, Unsure as Unknown};
    use Verdict::{CannotSay, Clear, Fault};
    let generic = limits("inner_corner_radius");
    for (ways, want) in [
        (vec![way(0, 4.0, 20.0, Open)], Clear),
        (vec![way(0, 4.001, 20.0, Open)], Clear),
        (vec![way(0, 3.999, 20.0, Open)], Fault),
        // A shallow one's least is a sixteenth of an inch.
        (vec![way(0, 1.5875, 5.0, Open)], Clear),
        (vec![way(0, 1.5865, 5.0, Open)], Fault),
        (vec![way(0, 1.0, 20.0, Open), way(1, 3.0, 9.0, Open)], Clear),
        // One a tool can't come along, or may not, settles nothing.
        (
            vec![way(0, 1.0, 20.0, Open), way(1, 9.0, 9.0, Closed)],
            Fault,
        ),
        (
            vec![way(0, 1.0, 20.0, Open), way(1, 9.0, 9.0, Unknown)],
            CannotSay,
        ),
        (
            vec![way(0, 4.0, 20.0, Open), way(1, 0.0, 9.0, Unknown)],
            Clear,
        ),
        // A cutter with a shank narrower than its head may make this one.
        (
            vec![
                way(0, 2.0, 5.0, Closed),
                way(1, 0.0, 9.0, Closed),
                way(2, 0.0, 9.0, Closed),
            ],
            CannotSay,
        ),
        (vec![way(0, 0.0, 5.0, Closed)], CannotSay),
    ] {
        let o = corners(vec![ways.clone()], &generic);
        assert_eq!((o.verdict(), o.judged), (want, 1), "{ways:?}: {o:?}");
    }
    // The edge it is told by is the one that comes closest.
    let two = vec![way(0, 0.0, 20.0, Open), way(1, 3.0, 20.0, Open)];
    let f = fold(corners(vec![two], &generic).raws);
    assert_eq!((f.len(), f[0].members[0].as_str()), (1, "p/b/01"));
}

#[test]
fn four_equal_corners_are_one_finding() {
    let four = (0..4).map(|n| vec![way(n, 1.0, 20.0, Access::Open)]);
    let f = fold(corners(four.collect(), &limits("inner_corner_radius")).raws);
    assert_eq!((f.len(), f[0].count), (1, 4), "{f:?}");
    assert_eq!(f[0].severity, Severity::Warning);
}

#[test]
fn a_sharp_corner_closed_all_round_is_an_error_whatever_the_limits() {
    let shut = |n: usize| {
        (0..3)
            .map(|k| way(3 * n + k, 0.0, 5.0, Access::Closed))
            .collect()
    };
    for limits in [limits("inner_corner_radius"), Vec::new()] {
        let f = fold(corners(vec![shut(0), shut(1)], &limits).raws);
        assert_eq!(
            (f.len(), f[0].count, f[0].members.len()),
            (1, 2, 6),
            "{f:?}"
        );
        assert!(f[0].impossible && f[0].severity == Severity::Error);
    }
}

#[test]
fn slots_at_inside_and_outside_the_limit_are_only_advised() {
    let slot = |mm: f64| Gap {
        features: vec!["slot".into()],
        members: vec!["p/b/x".into(), "p/b/y".into()],
        at: [0.0; 3],
        width: at(mm / 1e3),
        straight: None,
        lean: None,
    };
    let rule = rules("cnc")
        .iter()
        .find(|r| r.name == "slot_width")
        .unwrap();
    let generic = limits("slot_width");
    assert_eq!(ryumfg::widest_slot(&generic), Some(3.175e-3));
    for (mm, want) in [
        (3.175, Verdict::Clear),
        (3.176, Verdict::Clear),
        (3.174, Verdict::Fault),
        (0.01, Verdict::Fault),
    ] {
        let part = Facts {
            gaps: Gaps {
                gaps: vec![slot(mm)],
                ..Gaps::default()
            },
            ..Facts::default()
        };
        let o = (rule.run)(&part, &generic);
        assert_eq!((o.verdict(), o.judged), (want, 1), "{mm}");
        let f = fold(o.raws);
        assert!(f.iter().all(|f| f.severity == Severity::Warning));
    }
    // What is let go but worth a look is told with its places.
    let place = Place {
        members: vec!["a".into(), "b".into()],
        at: [1e-3, 0.0, 0.0],
    };
    let part = Facts {
        gaps: Gaps {
            passed: [("why", 1)].into(),
            places: [("why", vec![place.clone()])].into(),
            ..Gaps::default()
        },
        ..Facts::default()
    };
    let o = (rule.run)(&part, &generic);
    assert!(o.idle() && o.places["why"] == [place.clone()], "{o:?}");
    // Two solids' are the part's.
    let mut both = part.clone();
    both.join(part);
    let o = (rule.run)(&both, &generic);
    assert_eq!(o.skipped, [("why", 2)]);
    assert_eq!(o.places["why"], [place.clone(), place]);
    // With no limit, nothing was looked for, and it says so.
    let o = (rule.run)(&Facts::default(), &[]);
    assert_eq!(o.verdict(), Verdict::CannotSay);
}

#[test]
fn edges_in_no_corner_are_counted_and_a_holes_arent() {
    let part = Facts {
        corners: Corners {
            spared: vec![
                ("a".into(), Spared::Aside),
                ("b".into(), Spared::Aside),
                ("c".into(), Spared::Hole),
            ],
            ..Corners::default()
        },
        ..Facts::default()
    };
    let r = rules("cnc")
        .iter()
        .find(|r| r.name == "inner_corner_radius");
    let o = (r.unwrap().run)(&part, &limits("inner_corner_radius"));
    assert!(
        o.idle() && o.skipped.len() == 1 && o.skipped[0].1 == 2,
        "{o:?}"
    );
}

/// Edges as near to sound as each other: the same one is told of whatever
/// order their names put them in, and a hair of rounding between their
/// sizes changes nothing.
#[test]
fn a_tie_goes_by_place_not_by_order() {
    let limits = limits("inner_corner_radius");
    for access in [Access::Open, Access::Closed] {
        let ways = |ns: [usize; 3]| ns.map(|n| way(n, 0.0, 8.0, access)).to_vec();
        for order in [[1, 2, 3], [3, 1, 2], [2, 3, 1]] {
            let mut ways = ways(order);
            if access == Access::Open {
                ways[0].radius = at(1e-15);
            }
            let o = corners(vec![ways], &limits);
            assert_eq!(o.raws.len(), 1);
            assert_eq!(o.raws[0].verdict, Verdict::Fault, "{o:?}");
            assert_eq!(o.raws[0].at, Some([1.0, 0.0, 0.0]), "{order:?}: {o:?}");
        }
    }
}
