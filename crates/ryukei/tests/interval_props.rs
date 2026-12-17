//! Interval results must contain the exact rational result.

use proptest::prelude::*;
use ryukei::interval::Interval;
use ryukei_testkit::exact::{Rational, rational, within};

fn bound() -> impl Strategy<Value = f64> {
    prop_oneof![-1.0e6f64..1.0e6, -1.0e-6f64..1.0e-6]
}

/// An interval and an exact point inside it.
fn interval_and_point() -> impl Strategy<Value = (Interval, f64)> {
    (bound(), bound(), 0.0f64..=1.0).prop_map(|(a, b, t)| {
        let (lo, hi) = (a.min(b), a.max(b));
        let x = (lo + (hi - lo) * t).clamp(lo, hi);
        (Interval::new(lo, hi).unwrap(), x)
    })
}

fn holds(i: Interval, r: &Rational) -> bool {
    within(i.lo(), i.hi(), r)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn add_contains((a, x) in interval_and_point(), (b, y) in interval_and_point()) {
        prop_assert!(holds(a + b, &(rational(x) + rational(y))));
    }

    #[test]
    fn sub_contains((a, x) in interval_and_point(), (b, y) in interval_and_point()) {
        prop_assert!(holds(a - b, &(rational(x) - rational(y))));
    }

    #[test]
    fn mul_contains((a, x) in interval_and_point(), (b, y) in interval_and_point()) {
        prop_assert!(holds(a * b, &(rational(x) * rational(y))));
    }

    #[test]
    fn div_contains((a, x) in interval_and_point(), (b, y) in interval_and_point()) {
        if let Some(q) = a.checked_div(b) {
            prop_assert!(holds(q, &(rational(x) / rational(y))));
        } else {
            prop_assert!(b.contains(0.0));
        }
    }

    #[test]
    fn sqrt_contains(a in 0.0f64..1.0e6, b in 0.0f64..1.0e6) {
        let (lo, hi) = (a.min(b), a.max(b));
        let r = Interval::new(lo, hi).unwrap().sqrt().unwrap();
        // sqrt(lo) >= r.lo  <=>  lo >= r.lo^2 (both sides non-negative).
        prop_assert!(rational(r.lo()) * rational(r.lo()) <= rational(lo));
        prop_assert!(rational(r.hi()) * rational(r.hi()) >= rational(hi));
    }

    #[test]
    fn certified_sign_is_true_sign((a, x) in interval_and_point(), (b, y) in interval_and_point()) {
        use ryukei::predicates::Sign;
        let exact = rational(x) * rational(y) - rational(y) * rational(y);
        let i = a * b - b * b;
        match i.sign() {
            Some(Sign::Positive) => prop_assert!(exact > rational(0.0)),
            Some(Sign::Negative) => prop_assert!(exact < rational(0.0)),
            Some(Sign::Zero) => prop_assert!(exact == rational(0.0)),
            None => {}
        }
    }
}

/// `sin x` for `|x| <= 8` as two exact partial sums of its Taylor series
/// that bracket it (the series alternates and its terms shrink once
/// `n > |x|`): the true value lies between them.
fn exact_sin_bracket(x: f64) -> (Rational, Rational) {
    let q = rational(x);
    let mut term = q.clone();
    let mut sum = q.clone();
    let mut n = 1u32;
    loop {
        let next = -(&term * &q * &q) / Rational::from_integer(((n + 1) * (n + 2)).into());
        n += 2;
        let before = sum.clone();
        sum = &sum + &next;
        term = next;
        if n > 71 {
            return if before < sum {
                (before, sum)
            } else {
                (sum, before)
            };
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    /// The interval sine of a point holds the exact sine: ryu-math's
    /// value is within the widening `Interval::sin` gives it.
    #[test]
    fn sine_of_a_point_holds_the_exact_sine(x in -8.0f64..8.0) {
        let (lo, hi) = exact_sin_bracket(x);
        let s = Interval::point(x).sin();
        prop_assert!(holds(s, &lo) && holds(s, &hi), "{x}: {s:?}");
    }

    /// Likewise cosine, through `cos x = sin(π/2 - x)` taken exactly:
    /// cosine's Taylor series directly, even powers.
    #[test]
    fn cosine_of_a_point_holds_the_exact_cosine(x in -8.0f64..8.0) {
        let q = rational(x);
        let mut term = Rational::from_integer(1.into());
        let mut sum = term.clone();
        let mut before = sum.clone();
        for n in (0u32..72).step_by(2) {
            term = -(&term * &q * &q) / Rational::from_integer(((n + 1) * (n + 2)).into());
            before = sum.clone();
            sum = &sum + &term;
        }
        let (lo, hi) = if before < sum { (before, sum) } else { (sum, before) };
        let c = Interval::point(x).cos();
        prop_assert!(holds(c, &lo) && holds(c, &hi), "{x}: {c:?}");
    }
}
