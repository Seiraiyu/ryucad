//! Exact decimals against an independent oracle: seeded decimals of up to
//! thirty digits multiplied, added and divided by `Dec` and by
//! `num-bigint`'s integers with explicit scales, digit for digit.

use num_bigint::BigUint;
use ryuplm::decimal::{Dec, PLACES};

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    /// A decimal as files write it: 1 to 30 digits, a point somewhere or
    /// none, zeros allowed anywhere.
    fn decimal(&mut self) -> String {
        let n = 1 + (self.next() % 30) as usize;
        let mut s: String = (0..n)
            .map(|_| char::from(b'0' + (self.next() % 10) as u8))
            .collect();
        let point = self.next() as usize % (n + 1);
        if point > 0 && point < n {
            s.insert(point, '.');
        }
        s
    }
}

/// The integer and scale of a decimal as written.
fn oracle(s: &str) -> (BigUint, u32) {
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    (
        format!("{i}{f}").parse::<BigUint>().unwrap(),
        f.len() as u32,
    )
}

fn ten(k: u32) -> BigUint {
    BigUint::from(10u32).pow(k)
}

/// `n / 10^scale` printed as `Dec` prints: trailing zeros removed.
fn shown(n: &BigUint, scale: u32) -> String {
    let d = n.to_string();
    let s = scale as usize;
    let d = if d.len() <= s {
        format!("{}{d}", "0".repeat(s + 1 - d.len()))
    } else {
        d
    };
    let (i, f) = d.split_at(d.len() - s);
    let f = f.trim_end_matches('0');
    if f.is_empty() {
        i.to_owned()
    } else {
        format!("{i}.{f}")
    }
}

#[test]
fn products_sums_and_quotients_match_the_oracle() {
    let mut r = Lcg(1028);
    for case in 0..5_000 {
        let (a, b) = (r.decimal(), r.decimal());
        let (da, db) = (Dec::parse(&a).unwrap(), Dec::parse(&b).unwrap());
        let ((ia, sa), (ib, sb)) = (oracle(&a), oracle(&b));
        assert_eq!(
            da.mul(&db).to_string(),
            shown(&(&ia * &ib), sa + sb),
            "case {case}: {a} × {b}"
        );
        let s = sa.max(sb);
        let sum = &ia * ten(s - sa) + &ib * ten(s - sb);
        assert_eq!(
            da.add(&db).to_string(),
            shown(&sum, s),
            "case {case}: {a} + {b}"
        );
        if ib == BigUint::from(0u32) {
            assert!(da.div_round(&db, PLACES).is_none());
            continue;
        }
        // a / b at PLACES places, half-even, against the oracle; `Dec`
        // may give more places only when the quotient ends there.
        let num = &ia * ten(sb + PLACES);
        let den = &ib * ten(sa);
        let (q, rem) = (&num / &den, &num % &den);
        let (got, rounded) = da.div_round(&db, PLACES).unwrap();
        if rem == BigUint::from(0u32) {
            assert_eq!(
                (got.to_string(), rounded),
                (shown(&q, PLACES), false),
                "case {case}: {a} ÷ {b}"
            );
        } else if rounded {
            let twice = &rem * 2u32;
            let up = twice > den || (twice == den && &q % 2u32 == BigUint::from(1u32));
            let q = if up { q + 1u32 } else { q };
            assert_eq!(
                got.to_string(),
                shown(&q, PLACES),
                "case {case}: {a} ÷ {b}, rounded"
            );
        } else {
            // Exact past PLACES: got × b == a, exactly.
            assert_eq!(got.mul(&db), da, "case {case}: {a} ÷ {b} ends at {got}");
        }
    }
}
