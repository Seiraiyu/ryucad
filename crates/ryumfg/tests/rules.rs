//! The hole rules at, just inside and just outside their limits.

use ryukei::interval::Interval;
use ryumfg::{
    Bound, Entry, Hole, Holes, Level, Limit, Outcome, Passed, Plain, Thread, Unsure, Var, Verdict,
    fold, rules,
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
        _ => vec![
            entry(times(3.0), Bound::Max, Some("length")),
            entry(times(0.5), Bound::Min, Some("plain")),
        ],
    }
}

fn run_with(rule: &str, holes: &[Hole], limits: &[Entry]) -> Outcome {
    let part = Holes {
        holes: holes.to_vec(),
        unsure: Vec::new(),
        passed: Vec::new(),
        counted: Default::default(),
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
        assert!(r.applies(None) && r.applies(Some("turned")));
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
        .map(|r| (r.run)(&part, &limits(r.name)).raws.len())
        .collect();
    assert_eq!(said, [2, 2, 1]);
    // The thread rule counts the lone wall, and isn't clear for it.
    let lone = Holes {
        unsure: vec![u(false)],
        ..Holes::default()
    };
    let r = rules("cnc").iter().find(|r| r.name == "thread_depth");
    let o = (r.unwrap().run)(&lone, &limits("thread_depth"));
    assert!(
        o.idle() && o.skipped.len() == 1 && o.skipped[0].1 == 1,
        "{o:?}"
    );
    // Every rule counts what was let go without proof, and only that.
    let dots = Holes {
        counted: [(Passed::Curved, 5), (Passed::Recess, 3)].into(),
        ..Holes::default()
    };
    for r in rules("cnc") {
        let o = (r.run)(&dots, &limits(r.name));
        assert!(
            o.idle() && o.skipped.len() == 1 && o.skipped[0].1 == 3,
            "{o:?}"
        );
    }
    // Nor is a rule without a limit clear.
    let o = run_with("hole_depth", &[hole(5.0, 1.0)], &[]);
    assert_eq!(o.verdict(), Verdict::CannotSay);
}
