//! Exact decimals (design 1028's Cost): an unsigned integer in base-10⁹
//! limbs, least significant first, and a scale, the digits after the
//! point. `12.50` is 1250 at scale 2. Products and sums are exact and
//! never overflow; the one rounding is [`Dec::div_round`]'s, half-even,
//! and only when the quotient doesn't end. Integers only, so every
//! platform gives the same digits.

use std::cmp::Ordering;

const BASE: u64 = 1_000_000_000;

/// The most digits an amount, `per` or quantity may have as written.
pub const MAX_DIGITS: usize = 30;

/// The places a quotient that doesn't end is rounded to.
pub const PLACES: u32 = 12;

#[derive(Clone, Debug, Default)]
pub struct Dec {
    /// Least significant first; no zero limb at the top, so zero is empty.
    limbs: Vec<u32>,
    scale: u32,
}

fn trim(v: &mut Vec<u32>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

/// `v = v × m + add`, in place.
fn mul_small(v: &mut Vec<u32>, m: u32, add: u32) {
    let mut carry = u64::from(add);
    for x in v.iter_mut() {
        let t = u64::from(*x) * u64::from(m) + carry;
        *x = (t % BASE) as u32;
        carry = t / BASE;
    }
    if carry > 0 {
        v.push(carry as u32);
    }
    trim(v);
}

fn cmp_limbs(a: &[u32], b: &[u32]) -> Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// `a -= b`, where `a >= b`.
fn sub_limbs(a: &mut Vec<u32>, b: &[u32]) {
    let mut borrow = 0i64;
    for (i, x) in a.iter_mut().enumerate() {
        let mut t = i64::from(*x) - borrow - i64::from(b.get(i).copied().unwrap_or(0));
        borrow = 0;
        if t < 0 {
            t += BASE as i64;
            borrow = 1;
        }
        *x = t as u32;
    }
    debug_assert_eq!(borrow, 0, "a >= b");
    trim(a);
}

fn add_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    let n = a.len().max(b.len());
    let mut out = Vec::with_capacity(n + 1);
    let mut carry = 0u64;
    for i in 0..n {
        let t = u64::from(a.get(i).copied().unwrap_or(0))
            + u64::from(b.get(i).copied().unwrap_or(0))
            + carry;
        out.push((t % BASE) as u32);
        carry = t / BASE;
    }
    if carry > 0 {
        out.push(carry as u32);
    }
    trim(&mut out);
    out
}

fn mul_limbs(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    // Each cell stays below BASE between rows; a row's sums stay below
    // 10⁹ + 10¹⁸ + 10⁹, well inside u64.
    let mut out = vec![0u64; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        let mut carry = 0u64;
        for (j, y) in b.iter().enumerate() {
            let t = out[i + j] + u64::from(*x) * u64::from(*y) + carry;
            out[i + j] = t % BASE;
            carry = t / BASE;
        }
        out[i + b.len()] = carry;
    }
    let mut v: Vec<u32> = out.into_iter().map(|x| x as u32).collect();
    trim(&mut v);
    v
}

/// The limbs of a run of ASCII digits.
fn from_digits(d: &str) -> Vec<u32> {
    let b = d.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 9 + 1);
    let mut end = b.len();
    while end > 0 {
        let start = end.saturating_sub(9);
        let chunk = std::str::from_utf8(&b[start..end]).expect("ASCII digits");
        out.push(chunk.parse::<u32>().expect("at most nine digits"));
        end = start;
    }
    trim(&mut out);
    out
}

/// The limbs' digits, `0` for zero.
fn digits(v: &[u32]) -> String {
    match v.split_last() {
        None => "0".to_owned(),
        Some((top, rest)) => {
            let mut s = top.to_string();
            for x in rest.iter().rev() {
                s.push_str(&format!("{x:09}"));
            }
            s
        }
    }
}

/// `v × 10^k`.
fn shift(v: &[u32], k: u32) -> Vec<u32> {
    if v.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0u32; (k / 9) as usize];
    out.extend_from_slice(v);
    mul_small(&mut out, 10u32.pow(k % 9), 0);
    out
}

/// One digit of a long division: `rem = rem × 10 + digit`, then the
/// quotient digit pushed and `rem` reduced below `den`.
fn step(rem: &mut Vec<u32>, den: &[u32], digit: u32, q: &mut String) {
    mul_small(rem, 10, digit);
    let mut k = 0u8;
    while cmp_limbs(rem, den) != Ordering::Less {
        sub_limbs(rem, den);
        k += 1;
    }
    q.push(char::from(b'0' + k));
}

impl Dec {
    pub fn zero() -> Dec {
        Dec::default()
    }

    /// A non-negative decimal as files write it: digits, at most one
    /// point with digits on both sides, at most [`MAX_DIGITS`] digits, no
    /// sign, exponent, grouping or space.
    pub fn parse(s: &str) -> Option<Dec> {
        let (int, frac) = match s.split_once('.') {
            Some((i, f)) => (i, Some(f)),
            None => (s, None),
        };
        let all_digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
        if int.is_empty()
            || frac.is_some_and(str::is_empty)
            || !all_digits(int)
            || !frac.is_none_or(all_digits)
            || int.len() + frac.map_or(0, str::len) > MAX_DIGITS
        {
            return None;
        }
        let f = frac.unwrap_or("");
        Some(Dec {
            limbs: from_digits(&format!("{int}{f}")),
            scale: f.len() as u32,
        })
    }

    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    /// The limbs at scale `s`, which is at least this one's.
    fn at_scale(&self, s: u32) -> Vec<u32> {
        shift(&self.limbs, s - self.scale)
    }

    pub fn add(&self, o: &Dec) -> Dec {
        let s = self.scale.max(o.scale);
        Dec {
            limbs: add_limbs(&self.at_scale(s), &o.at_scale(s)),
            scale: s,
        }
    }

    pub fn mul(&self, o: &Dec) -> Dec {
        Dec {
            limbs: mul_limbs(&self.limbs, &o.limbs),
            scale: self.scale + o.scale,
        }
    }

    pub fn sum<'a>(xs: impl IntoIterator<Item = &'a Dec>) -> Dec {
        xs.into_iter().fold(Dec::zero(), |a, x| a.add(x))
    }

    /// `self ÷ d`: exact when the quotient ends, else rounded half-even
    /// to `places` places and `true`. `None` when `d` is zero.
    ///
    /// With `self = a / 10^sa` and `d = b / 10^sb`, the quotient at `p`
    /// places is `a · 10^(sb + p) / (b · 10^sa)`: one long division,
    /// a decimal digit at a time. A quotient that ends does so within
    /// log₂ of the divisor's places past `places`, so the division runs
    /// on until the remainder is zero or `4 ×` the divisor's digits more.
    pub fn div_round(&self, d: &Dec, places: u32) -> Option<(Dec, bool)> {
        if d.is_zero() {
            return None;
        }
        let den = shift(&d.limbs, self.scale);
        let num = format!(
            "{}{}",
            digits(&self.limbs),
            "0".repeat((d.scale + places) as usize)
        );
        let mut rem: Vec<u32> = Vec::new();
        let mut q = String::with_capacity(num.len());
        for c in num.bytes() {
            step(&mut rem, &den, u32::from(c - b'0'), &mut q);
        }
        if rem.is_empty() {
            return Some((
                Dec {
                    limbs: from_digits(&q),
                    scale: places,
                },
                false,
            ));
        }
        // Rounded at `places`, unless running on shows it ends.
        let at_places = (from_digits(&q), rem.clone());
        let more = 4 * digits(&den).len() as u32;
        let mut longer = q.clone();
        let mut r = rem;
        for extra in 1..=more {
            step(&mut r, &den, 0, &mut longer);
            if r.is_empty() {
                return Some((
                    Dec {
                        limbs: from_digits(&longer),
                        scale: places + extra,
                    },
                    false,
                ));
            }
        }
        let (mut limbs, rem) = at_places;
        let twice = add_limbs(&rem, &rem);
        let up = match cmp_limbs(&twice, &den) {
            Ordering::Greater => true,
            Ordering::Equal => limbs.first().is_some_and(|x| x % 2 == 1),
            Ordering::Less => false,
        };
        if up {
            limbs = add_limbs(&limbs, &[1]);
        }
        Some((
            Dec {
                limbs,
                scale: places,
            },
            true,
        ))
    }
}

impl std::fmt::Display for Dec {
    /// Digits, the point only when a non-zero digit follows it: trailing
    /// zeros after the point removed, never an exponent.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let d = digits(&self.limbs);
        let s = self.scale as usize;
        let d = if d.len() <= s {
            format!("{}{d}", "0".repeat(s + 1 - d.len()))
        } else {
            d
        };
        let (int, frac) = d.split_at(d.len() - s);
        let frac = frac.trim_end_matches('0');
        if frac.is_empty() {
            f.write_str(int)
        } else {
            write!(f, "{int}.{frac}")
        }
    }
}

impl Ord for Dec {
    /// By value: `12.50` equals `12.5`.
    fn cmp(&self, o: &Dec) -> Ordering {
        let s = self.scale.max(o.scale);
        cmp_limbs(&self.at_scale(s), &o.at_scale(s))
    }
}

impl PartialOrd for Dec {
    fn partial_cmp(&self, o: &Dec) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl PartialEq for Dec {
    fn eq(&self, o: &Dec) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}

impl Eq for Dec {}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Dec {
        Dec::parse(s).unwrap_or_else(|| panic!("{s} reads"))
    }

    #[test]
    fn decimals_read_as_written_and_print_without_trailing_zeros() {
        for (s, shown) in [
            ("12.50", "12.5"),
            ("0.0125", "0.0125"),
            ("100", "100"),
            ("0", "0"),
            ("0.000", "0"),
            ("007.10", "7.1"),
            (
                "123456789012345678901234567890",
                "123456789012345678901234567890",
            ),
        ] {
            assert_eq!(d(s).to_string(), shown, "{s}");
        }
        for s in [
            "",
            ".5",
            "1.",
            "-1",
            "+1",
            "1e3",
            "1,000",
            "1.2.3",
            " 1",
            "1 ",
            "1234567890123456789012345678901",
        ] {
            assert!(Dec::parse(s).is_none(), "{s:?}");
        }
        assert!(d("0.00").is_zero());
        assert_eq!(d("12.50"), d("12.5"));
        assert!(d("0.9") < d("1"));
        assert!(d("100") > d("99.999999999999999999"));
    }

    #[test]
    fn products_and_sums_are_exact() {
        for (a, b, p) in [
            ("12.50", "4", "50"),
            ("0.125", "0.125", "0.015625"),
            ("2.5", "0.0021", "0.00525"),
            (
                "999999999999999999999999999999",
                "999999999999999999999999999999",
                "999999999999999999999999999998000000000000000000000000000001",
            ),
            (
                "123456789.123456789",
                "987654321.987654321",
                "121932631356500531.347203169112635269",
            ),
            ("0", "123.4", "0"),
        ] {
            assert_eq!(d(a).mul(&d(b)).to_string(), p, "{a} × {b}");
        }
        for (a, b, s) in [
            ("0.1", "0.2", "0.3"),
            ("999999999.999999999", "0.000000001", "1000000000"),
            ("12.50", "0.0125", "12.5125"),
            ("0", "0", "0"),
        ] {
            assert_eq!(d(a).add(&d(b)).to_string(), s, "{a} + {b}");
        }
        assert_eq!(
            Dec::sum([&d("1.5"), &d("2.25"), &d("0.25")]).to_string(),
            "4"
        );
    }

    #[test]
    fn quotients_are_exact_when_they_end_and_rounded_half_even_when_not() {
        for (a, b, q, rounded) in [
            ("4.50", "100", "0.045", false),
            ("1", "1024", "0.0009765625", false),
            (
                "1",
                "1099511627776",
                "0.0000000000009094947017729282379150390625",
                false,
            ),
            ("1", "3", "0.333333333333", true),
            ("2", "3", "0.666666666667", true),
            ("12.50", "1", "12.5", false),
            ("0", "7", "0", false),
            // Just under half of the 12th place, and never ending: down.
            ("0.0000000000005", "1.000001", "0", true),
            ("1", "0.5", "2", false),
        ] {
            let (x, r) = d(a).div_round(&d(b), PLACES).unwrap();
            assert_eq!((x.to_string().as_str(), r), (q, rounded), "{a} ÷ {b}");
        }
        // An exact half at the 12th place ends one place on, so it is
        // given exactly, never rounded: ties can't happen.
        let half = d("0.0000000000025").div_round(&d("1"), 12);
        assert_eq!(
            half.map(|(x, r)| (x.to_string(), r)),
            Some(("0.0000000000025".into(), false))
        );
        let (x, r) = d("5").div_round(&d("2"), 0).unwrap();
        assert_eq!(
            (x.to_string(), r),
            ("2.5".into(), false),
            "ends past 0 places: exact"
        );
        let (x, r) = d("1").div_round(&d("6"), 0).unwrap();
        assert_eq!((x.to_string(), r), ("0".into(), true));
        let (x, r) = d("5").div_round(&d("6"), 0).unwrap();
        assert_eq!((x.to_string(), r), ("1".into(), true));
        assert!(d("1").div_round(&d("0"), PLACES).is_none());
    }
}
