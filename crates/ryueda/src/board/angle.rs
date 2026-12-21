//! Angles between directions, judged exactly (ryueda 16.D).

use ryu_board::geom::V;

/// Whether `u` and `v` (directions away from their joint) meet at less
/// than `least` millidegrees (`0 < least < 180°`).
///
/// Exact at 90° (`dot > 0`). Elsewhere it compares `dot²` with
/// `cos²(least)·|u|²·|v|²`, `cos²` as parts per million rounded the safe
/// way, so an angle within about 1 ppm of `least` isn't below it.
/// Directions are first reduced by their greatest common divisor, and a
/// component still past 2²⁴ is shifted down until none is, which keeps
/// every product below 2¹²⁰; the direction moves by under 2⁻²³ of a
/// radian, inside the ppm already allowed.
pub fn below(u: V, v: V, least: i64) -> bool {
    let (u, v) = (small(u), small(v));
    let d = u.dot(v);
    if least == 90_000 {
        return d > 0;
    }
    let (uu, vv) = (u.len2(), v.len2());
    let c = ryu_math::cos(least as f64 / 1000.0 * core::f64::consts::PI / 180.0);
    let floor = (c * c * 1e6).floor() as i128;
    if least < 90_000 {
        d > 0 && d * d * 1_000_000 > (floor + 1) * uu * vv
    } else {
        d > 0 || d * d * 1_000_000 < floor * uu * vv
    }
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `v` reduced by its components' divisor, then shifted until neither
/// component passes 2²⁴.
fn small(v: V) -> V {
    let g = gcd(v.0, v.1);
    let mut v = if g > 1 { V(v.0 / g, v.1 / g) } else { v };
    let big = v.0.abs().max(v.1.abs());
    if big > 1 << 24 {
        let shift = 128 - big.leading_zeros() - 24;
        v = V(v.0 >> shift, v.1 >> shift);
    }
    v
}

/// The angle between `u` and `v`, millidegrees, through `ryu-math`.
pub fn mdeg(u: V, v: V) -> i64 {
    let (u, v) = (small(u), small(v));
    let a = ryu_math::atan2(u.cross(v).abs() as f64, u.dot(v) as f64);
    (a * 180.0 / core::f64::consts::PI * 1000.0).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn below_is_exact_at_its_edge() {
        // 90°: perpendicular isn't below, a hair inside is.
        assert!(!below(V(1, 0), V(0, 1), 90_000));
        assert!(below(V(1_000_000, 0), V(1, 1_000_000), 90_000));
        // 45° exactly: (1,0) and (1,1) meet at 45°, not below 45°, below 46°.
        assert!(!below(V(1, 0), V(1, 1), 45_000));
        assert!(below(V(1, 0), V(1, 1), 46_000));
        // Opposite directions: 180°, never below.
        assert!(!below(V(1, 0), V(-1, 0), 179_000));
        // 135° exactly against a 135° least, and below 136°.
        assert!(!below(V(1, 0), V(-1, 1), 135_000));
        assert!(below(V(1, 0), V(-1, 1), 136_000));
        // Board-sized directions don't overflow: 45° at 400 m.
        let m = 400_000_000_000;
        assert!(!below(V(m, 0), V(m, m), 45_000));
        assert!(below(V(m, 0), V(m, m + 1), 90_000));
        // The angle in millidegrees, through ryu-math, for messages.
        assert_eq!(mdeg(V(1, 0), V(0, 1)), 90_000);
        assert_eq!(mdeg(V(1, 0), V(1, 1)), 45_000);
    }
}
