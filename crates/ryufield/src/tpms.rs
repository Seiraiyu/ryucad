//! The TPMS level functions, their gradients and the normalised field
//! `φ / |∇φ|` clamped to `±limit`, as points and as intervals.
//!
//! The field's definition, which both evaluators follow: where `|∇φ|²`
//! is zero the value is `limit` times `φ`'s sign (zero where `φ` is), and
//! elsewhere `φ / |∇φ|` clamped to `[-limit, limit]`.

use crate::node::Tpms;
use ryukei::interval::Interval;
use ryukei::math;

/// `φ` and its gradient with respect to the scaled coordinates
/// `(u, v, w)`, from their sines and cosines, generic over `f64` and
/// [`Interval`].
fn level<T>(kind: Tpms, s: [T; 3], c: [T; 3]) -> (T, [T; 3])
where
    T: Copy
        + core::ops::Neg<Output = T>
        + core::ops::Add<Output = T>
        + core::ops::Sub<Output = T>
        + core::ops::Mul<Output = T>,
{
    let [su, sv, sw] = s;
    let [cu, cv, cw] = c;
    match kind {
        Tpms::Gyroid => (
            su * cv + sv * cw + sw * cu,
            [cu * cv - sw * su, cv * cw - su * sv, cw * cu - sv * sw],
        ),
        Tpms::SchwarzP => (cu + cv + cw, [-su, -sv, -sw]),
        Tpms::Diamond => (
            su * sv * sw + su * cv * cw + cu * sv * cw + cu * cv * sw,
            [
                cu * sv * sw + cu * cv * cw - su * sv * cw - su * cv * sw,
                su * cv * sw - su * sv * cw + cu * cv * cw - cu * sv * sw,
                su * sv * cw - su * cv * sw - cu * sv * sw + cu * cv * cw,
            ],
        ),
    }
}

/// The normalised field at a point already shifted by the phase.
pub(crate) fn point(kind: Tpms, p: [f64; 3], k: [f64; 3], limit: f64) -> f64 {
    let u = [p[0] * k[0], p[1] * k[1], p[2] * k[2]];
    let sc = u.map(math::sin_cos);
    let (g, d) = level(kind, sc.map(|x| x.0), sc.map(|x| x.1));
    let gx = [d[0] * k[0], d[1] * k[1], d[2] * k[2]];
    let n2 = gx[0] * gx[0] + gx[1] * gx[1] + gx[2] * gx[2];
    if n2 == 0.0 {
        if g > 0.0 {
            limit
        } else if g < 0.0 {
            -limit
        } else {
            0.0
        }
    } else {
        (g / math::sqrt(n2)).clamp(-limit, limit)
    }
}

/// The normalised field over a box already shifted by the phase: holds
/// [`point`]'s exact value at every point inside.
pub(crate) fn interval(kind: Tpms, p: [Interval; 3], k: [f64; 3], limit: f64) -> Interval {
    let u = [0, 1, 2].map(|a| p[a] * Interval::point(k[a]));
    let (g, d) = level(kind, u.map(Interval::sin), u.map(Interval::cos));
    let gx = [0, 1, 2].map(|a| d[a] * Interval::point(k[a]));
    let n2 = gx[0].square() + gx[1].square() + gx[2].square();
    let whole = Interval::new(-limit, limit).expect("a positive limit");
    if n2.lo() > 0.0 {
        let len = n2.sqrt().expect("positive");
        let q = g.checked_div(len).expect("a length away from zero");
        return q.max(Interval::point(-limit)).min(Interval::point(limit));
    }
    // The box may hold a point where the gradient vanishes: there the
    // value is ±limit (or 0), elsewhere at least |φ| / max|∇φ|.
    let top = n2.hi().max(0.0);
    if g.lo() > 0.0 {
        let lo = if top > 0.0 {
            let len = Interval::point(top).sqrt().expect("non-negative");
            Interval::point(g.lo())
                .checked_div(len)
                .map_or(0.0, Interval::lo)
        } else {
            limit
        };
        Interval::new(lo.clamp(0.0, limit), limit).unwrap_or(whole)
    } else if g.hi() < 0.0 {
        let hi = if top > 0.0 {
            let len = Interval::point(top).sqrt().expect("non-negative");
            Interval::point(g.hi())
                .checked_div(len)
                .map_or(0.0, Interval::hi)
        } else {
            -limit
        };
        Interval::new(-limit, hi.clamp(-limit, 0.0)).unwrap_or(whole)
    } else {
        whole
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sampled point's value lies in its box's interval, for every
    /// kind, over boxes of many sizes, including ones holding the
    /// gyroid's critical points.
    #[test]
    fn the_interval_holds_every_sample() {
        let mut seed = 0x7470_6d73u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let k = [core::f64::consts::TAU / 0.008; 3];
        for kind in [Tpms::Gyroid, Tpms::SchwarzP, Tpms::Diamond] {
            for _ in 0..3000 {
                let w = 0.008 * next() * next();
                let lo = [next() * 0.02, next() * 0.02, next() * 0.02];
                let b = lo.map(|l| Interval::new(l, l + w).unwrap());
                let i = interval(kind, b, k, 0.008);
                for _ in 0..8 {
                    let q = [0, 1, 2].map(|a| (lo[a] + w * next()).min(b[a].hi()));
                    let v = point(kind, q, k, 0.008);
                    assert!(i.contains(v), "{kind:?} {q:?}: {v} not in {i:?}");
                }
            }
        }
    }

    /// Near the surface the field is the distance to first order: one
    /// step along the gradient moves it by the step.
    #[test]
    fn near_the_surface_the_value_is_a_distance() {
        let k = [core::f64::consts::TAU / 0.01; 3];
        // A point on the gyroid: the origin (sin 0 terms vanish).
        let at = |t: f64| point(Tpms::Gyroid, [t, 0.0, 0.0], k, 0.01);
        assert_eq!(at(0.0), 0.0);
        let h = 1e-5;
        // ∇φ at the origin is (1, 1, 1)·k, so moving h along x moves the
        // distance by h / √3.
        assert!((at(h) - h / 3f64.sqrt()).abs() < 1e-8, "{}", at(h));
    }
}
