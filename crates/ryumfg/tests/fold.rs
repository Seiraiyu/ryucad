//! Results folded: one finding per cause, whatever order they come in.

use ryukei::interval::Interval;
use ryumfg::{Bound, Finding, Judged, Level, Raw, Severity, Verdict, fold};

fn at(x: f64) -> Interval {
    Interval::point(x)
}

/// A hole too deep for its diameter.
fn deep(feature: &str, n: usize, depth: f64) -> Raw {
    Raw {
        rule: "hole_depth",
        verdict: Verdict::Fault,
        reason: String::new(),
        features: vec![feature.into()],
        members: vec![format!("{feature}/{n:03}")],
        measured: vec![("depth", at(depth)), ("diameter", at(0.002))],
        limit: Some(Judged {
            index: 0,
            level: Level::Advised,
            bound: Bound::Max,
            value: at(0.02),
        }),
        impossible: false,
        each_side: false,
        at: Some([n as f64, 0.0, 0.0]),
    }
}

fn unsure(rule: &'static str, reason: &str, n: usize) -> Raw {
    Raw {
        rule,
        verdict: Verdict::CannotSay,
        reason: reason.into(),
        features: vec![format!("f{n}")],
        members: vec![format!("m{n}")],
        measured: vec![("depth", at(n as f64))],
        limit: None,
        impossible: false,
        each_side: false,
        at: None,
    }
}

fn counts(f: &[Finding]) -> Vec<usize> {
    f.iter().map(|f| f.count).collect()
}

#[test]
fn a_pattern_is_one_finding_with_every_member() {
    let f = fold((0..100).rev().map(|n| deep("bolts", n, 0.03)).collect());
    assert_eq!(counts(&f), [100]);
    let want: Vec<String> = (0..100).map(|n| format!("bolts/{n:03}")).collect();
    assert_eq!(f[0].members, want);
    assert_eq!(
        (f[0].at, f[0].severity),
        (Some([0.0; 3]), Severity::Warning)
    );
}

#[test]
fn sizes_features_and_limits_are_causes_of_their_own() {
    let mut other = deep("a", 3, 0.03);
    other.limit.as_mut().unwrap().index = 1;
    for (raws, want) in [
        (vec![deep("a", 0, 0.03), deep("a", 1, 0.03 + 5e-9)], 1),
        (vec![deep("a", 0, 0.03), deep("a", 1, 0.031)], 2),
        (vec![deep("a", 0, 0.03), deep("b", 1, 0.03)], 2),
        (vec![deep("a", 0, 0.03), other], 2),
    ] {
        assert_eq!(fold(raws).len(), want);
    }
}

#[test]
fn tiny_steps_dont_chain_two_sizes_into_one() {
    let f = fold(
        (0..100)
            .map(|n| deep("a", n, 0.03 + n as f64 * 6e-9))
            .collect(),
    );
    assert_eq!(counts(&f).iter().sum::<usize>(), 100);
    // Each group spans one resolution: two steps' worth at most.
    assert!(f.len() >= 50, "{}", f.len());
}

#[test]
fn the_worst_place_is_the_one_shown() {
    let f = fold(vec![
        deep("a", 0, 0.03),
        deep("a", 1, 0.03 + 9e-9),
        deep("a", 2, 0.03),
    ]);
    assert_eq!(counts(&f), [3]);
    assert_eq!(f[0].measured[0].1.lo(), 0.03 + 9e-9);
    assert_eq!(f[0].at, Some([0.0; 3]));
}

#[test]
fn what_cant_be_said_folds_by_its_reason() {
    let mut clear = deep("a", 9, 0.01);
    clear.verdict = Verdict::Clear;
    let mut error = deep("z", 9, 0.03);
    error.limit.as_mut().unwrap().level = Level::Least;
    let f = fold(vec![
        unsure("hole_depth", "crossed", 1),
        unsure("hole_depth", "crossed", 2),
        unsure("hole_depth", "failed", 3),
        unsure("thread_depth", "crossed", 4),
        clear,
        deep("a", 1, 0.03),
        error,
    ]);
    assert_eq!(counts(&f), [1, 1, 2, 1, 1]);
    assert_eq!(
        (f[0].severity, f[1].severity),
        (Severity::Error, Severity::Warning)
    );
    assert_eq!(f[2].features, ["f1", "f2"]);
    assert!(f[2..].iter().all(|f| f.severity == Severity::Warning));
}

#[test]
fn order_and_threads_change_nothing() {
    let raws: Vec<Raw> = (0..200)
        .map(|n| match n % 4 {
            0 => unsure("hole_depth", ["crossed", "failed"][n / 4 % 2], n),
            // Names repeat, as a hole's two walls might.
            k => deep(["a", "b", "c"][k - 1], n / 8, 0.03 + (n % 7) as f64 * 4e-9),
        })
        .collect();
    let want = format!("{:?}", fold(raws.clone()));
    let shuffled = |seed: u64| {
        let (mut raws, mut s) = (raws.clone(), seed);
        for i in (1..raws.len()).rev() {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            raws.swap(i, (s >> 33) as usize % (i + 1));
        }
        format!("{:?}", fold(raws))
    };
    for seed in 0..50 {
        assert_eq!(shuffled(seed), want, "seed {seed}");
    }
    std::thread::scope(|s| {
        let all: Vec<_> = (0..4).map(|i| s.spawn(move || shuffled(100 + i))).collect();
        all.into_iter()
            .for_each(|h| assert_eq!(h.join().unwrap(), want));
    });
}
