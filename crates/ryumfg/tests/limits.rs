//! Limits against arithmetic, and verdicts that never outrun their
//! bounds.

use proptest::prelude::*;
use ryukei::interval::Interval;
use ryumfg::{Between, Bound, Limit, NoLimit, Table, Var, Vars, Verdict, judge};

const MM: f64 = 1e-3;

fn mm(x: f64) -> Interval {
    Interval::point(x * MM)
}
fn range(lo: f64, hi: f64) -> Interval {
    Interval::new(lo * MM, hi * MM).unwrap()
}
fn len(x: f64) -> Limit {
    Limit::Length(mm(x))
}
fn vars(v: Var, x: Interval) -> Vars {
    Vars::default().with(v, x)
}
fn near(got: Interval, want: f64) {
    assert!(
        got.contains(want * MM) && got.hi() - got.lo() < 1e-15,
        "{got:?} {want}"
    );
}

#[test]
fn a_range_is_judged_whole() {
    use Verdict::*;
    let l = mm(2.0);
    for (m, min, max) in [
        (range(2.1, 2.2), Clear, Fault),
        (range(1.8, 1.9), Fault, Clear),
        (range(1.9, 2.1), CannotSay, CannotSay),
        // Exactly at the limit, either way.
        (mm(2.0), Clear, Clear),
    ] {
        assert_eq!(judge(m, l, Bound::Min), min, "{m:?}");
        assert_eq!(judge(m, l, Bound::Max), max, "{m:?}");
    }
}

#[test]
fn at_the_limit_is_within_the_resolution() {
    let l = mm(2.0);
    let off = |n: f64| Interval::point(2.0 * MM + n * 1e-8);
    assert_eq!(judge(off(-0.9), l, Bound::Min), Verdict::Clear);
    assert_eq!(judge(off(-2.0), l, Bound::Min), Verdict::Fault);
    assert_eq!(judge(off(0.9), l, Bound::Max), Verdict::Clear);
    assert_eq!(judge(off(2.0), l, Bound::Max), Verdict::Fault);
    // An uncertain limit is as good as an uncertain measurement.
    assert_eq!(
        judge(mm(2.0), range(1.9, 2.1), Bound::Min),
        Verdict::CannotSay
    );
}

#[test]
fn formulas_hold_their_value() {
    let tenth = Limit::Times(Var::Depth, Interval::point(0.1));
    let l = Limit::Sum(vec![tenth, len(0.5)]);
    near(l.at(&vars(Var::Depth, mm(25.0))).unwrap(), 3.0);
    assert_eq!(l.at(&Vars::default()), Err(NoLimit::Unmeasured(Var::Depth)));
    let half = Limit::Times(Var::Thickness, Interval::point(0.5));
    let (max, min) = (
        Limit::Max(vec![half.clone(), len(1.0)]),
        Limit::Min(vec![half, len(1.0)]),
    );
    for (t, hi, lo) in [(1.0, 1.0, 0.5), (4.0, 2.0, 1.0)] {
        near(max.at(&vars(Var::Thickness, mm(t))).unwrap(), hi);
        near(min.at(&vars(Var::Thickness, mm(t))).unwrap(), lo);
    }
}

#[test]
fn a_table_says_only_what_it_holds() {
    let table = |between, above: Option<f64>| {
        Limit::Table(Table {
            by: Var::Thickness,
            rows: vec![
                (1.0 * MM, Some(len(3.0))),
                (1.5 * MM, None),
                (2.0 * MM, Some(len(8.0))),
            ],
            between,
            above: above.map(|x| Box::new(len(x))),
        })
    };
    let at = |l: &Limit, m| l.at(&vars(Var::Thickness, m));
    let none = Err(NoLimit::NotInTable(Var::Thickness));
    let rows = table(Between::CannotSay, None);
    near(at(&rows, mm(1.0)).unwrap(), 3.0);
    near(at(&rows, Interval::point(2.0 * MM + 5e-9)).unwrap(), 8.0);
    for t in [0.5, 1.2, 1.5, 2.5] {
        assert_eq!(at(&rows, mm(t)), none, "{t}");
    }
    let up = table(Between::NextUp, None);
    near(at(&up, mm(0.5)).unwrap(), 3.0);
    near(at(&up, mm(1.7)).unwrap(), 8.0);
    assert_eq!(at(&up, mm(1.2)), none);
    assert_eq!(at(&up, mm(2.5)), none);
    let on = table(Between::NextUp, Some(9.0));
    near(at(&on, mm(2.5)).unwrap(), 9.0);
    // A key that may be on either row takes both; one that may be in the
    // gap has none.
    let both = at(&on, range(1.9, 2.1)).unwrap();
    assert!(both.contains(8.0 * MM) && both.contains(9.0 * MM));
    assert_eq!(at(&on, range(0.9, 1.1)), none);
    assert_eq!(at(&rows, range(0.9, 1.1)), none);
}

/// A drawn size known to its edges' tolerances is the row it was drawn at.
/// One past the row, or known no better than that, may be on either.
#[test]
fn a_key_drawn_at_a_row_is_on_it() {
    for between in [Between::NextUp, Between::CannotSay] {
        let l = Limit::Table(Table {
            by: Var::Depth,
            rows: vec![(3.0 * MM, Some(len(0.5)))],
            between,
            above: Some(Box::new(len(0.8))),
        });
        let at = |mid: f64, half: f64| l.at(&vars(Var::Depth, range(mid - half, mid + half)));
        for half in [0.0, 4e-5, 9.9e-5] {
            let x = at(3.0, half).unwrap();
            assert!(x.contains(0.5 * MM) && !x.contains(0.8 * MM), "{half}");
        }
        for (mid, half) in [(3.000_02, 4e-5), (3.0, 1.1e-4)] {
            let only = at(mid, half).is_ok_and(|x| !x.contains(0.8 * MM));
            assert!(!only, "{mid} {half}");
        }
        assert!(!at(3.000_06, 4e-5).unwrap().contains(0.5 * MM));
    }
}

#[test]
fn the_crate_stands_on_ryukei_alone() {
    let toml = include_str!("../Cargo.toml");
    let deps = toml
        .split("[dependencies]\n")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap();
    let deps: Vec<&str> = deps
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .collect();
    assert_eq!(deps, ["ryukei = { path = \"../ryukei\" }"]);
}

fn limit() -> impl Strategy<Value = Limit> {
    let leaf = prop_oneof![
        (0.0..20.0f64).prop_map(len),
        (0.0..5.0f64).prop_map(|k| Limit::Times(Var::Depth, Interval::point(k))),
    ];
    leaf.prop_recursive(3, 12, 3, |inner| {
        let many = || prop::collection::vec(inner.clone(), 1..4);
        prop_oneof![
            many().prop_map(Limit::Sum),
            many().prop_map(Limit::Min),
            many().prop_map(Limit::Max),
            (many(), any::<bool>()).prop_map(|(ls, up)| Limit::Table(Table {
                by: Var::Depth,
                above: ls.last().cloned().map(Box::new),
                rows: ls
                    .into_iter()
                    .enumerate()
                    .map(|(i, l)| (i as f64 * 5.0 * MM, Some(l)))
                    .collect(),
                between: if up {
                    Between::NextUp
                } else {
                    Between::CannotSay
                },
            })),
        ]
    })
}

proptest! {
    /// Widening what was measured can only lose a verdict, never find or
    /// turn one: every value inside the wider bounds is still possible.
    #[test]
    fn wider_bounds_never_say_more(
        l in limit(), d in 0.0..30.0f64, m in 0.0..60.0f64,
        dw in 0.0..4.0f64, mw in 0.0..4.0f64, max in any::<bool>(),
    ) {
        let bound = if max { Bound::Max } else { Bound::Min };
        let say = |d: Interval, m: Interval| l.at(&vars(Var::Depth, d))
            .map_or(Verdict::CannotSay, |x| judge(m, x, bound));
        let tight = say(mm(d), mm(m));
        let wide = say(range(d - dw, d + dw), range(m - mw, m + mw));
        prop_assert!(wide == Verdict::CannotSay || wide == tight, "{tight:?} {wide:?}");
    }
}
