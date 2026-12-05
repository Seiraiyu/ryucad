//! Altium's lengths: integers of 1/10,000 mil (2.54 nm; AltiumSharp
//! `PcbLibReader.cs` 946–957, MIT), in schematics 10 mil units with a
//! fraction of 1/100,000 of one (`SchLibReader.cs` 2483). Each becomes the
//! nearest nanometre, half to even, exact on i128, and every rounding is
//! counted once per file (`import_rounded`, with the largest error).

/// Roundings in one file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rounding {
    pub count: u64,
    /// The largest error, in picometres.
    pub largest_pm: u64,
}

impl Rounding {
    pub fn add(&mut self, other: Rounding) {
        self.count += other.count;
        self.largest_pm = self.largest_pm.max(other.largest_pm);
    }
}

/// `num / den` to the nearest integer, half to even, noting the error.
fn div_even(num: i128, den: i128, r: &mut Rounding) -> i64 {
    let q = num.div_euclid(den);
    let rem = num.rem_euclid(den);
    let up = rem * 2 > den || (rem * 2 == den && q % 2 != 0);
    let q = if up { q + 1 } else { q };
    if rem != 0 {
        r.count += 1;
        let err_pm = ((q * den - num).abs() * 1000 / den) as u64;
        r.largest_pm = r.largest_pm.max(err_pm);
    }
    q as i64
}

/// Internal units (2.54 nm) as nanometres: `raw × 127 / 50`. Altium keeps
/// a length drawn in millimetres to within a unit (observed: 1 mm stored
/// as 393,700 units, 999,998 nm; 0.4 mm as 157,480, 399,999.2 nm), so a
/// whole micrometre less than one unit (2.54 nm) away is the length: a
/// design drawn in millimetres comes back to its millimetres. Else the
/// nearest nanometre, half to even. Whole and tenth mils are never within
/// a unit of a micrometre they aren't, so a design drawn in mils is
/// exact.
pub fn nm(raw: i64, r: &mut Rounding) -> i64 {
    let num = i128::from(raw) * 127; // the length × 50
    let um = (num * 2 + 50_000 * num.signum()) / 100_000 * 1000; // nearest µm
    if num % 50_000 != 0 && (um * 50 - num).abs() < 127 {
        r.count += 1;
        let err_pm = ((um * 50 - num).abs() * 1000 / 50) as u64;
        r.largest_pm = r.largest_pm.max(err_pm);
        return um as i64;
    }
    div_even(num, 50, r)
}

/// A schematic coordinate: `units` of 10 mil and `frac` 1/100,000 of one.
pub fn sch(units: i64, frac: i64, r: &mut Rounding) -> i64 {
    nm(units * 100_000 + frac, r)
}

/// A vertex stored as f64 internal units; `None` when it isn't finite or
/// is beyond ±2^46 (where `v × 127` stops being exact).
pub fn nm_f64(v: f64, r: &mut Rounding) -> Option<i64> {
    if !v.is_finite() || v.abs() > 70_368_744_177_664.0 {
        return None;
    }
    // `v × 127` is exact here and `/ 50` correctly rounded, where `v ×
    // 2.54` would carry 2.54's binary error.
    let x = v * 127.0 / 50.0;
    let um = (x / 1000.0).round() * 1000.0;
    let n = if (um - x).abs() < 2.54 {
        um
    } else {
        x.round_ties_even()
    };
    if n != x {
        r.count += 1;
        r.largest_pm = r.largest_pm.max(((n - x).abs() * 1000.0) as u64);
    }
    Some(n as i64)
}

/// A length already in nanometres (from text in mils, written to 0.0001
/// mil, one unit): a whole micrometre less than a unit (2.54 nm) away is
/// the length, as [`nm`] judges.
pub fn snap(v: i64, r: &mut Rounding) -> i64 {
    let um = (v as f64 / 1000.0).round() as i64 * 1000;
    if um != v && (um - v).abs() < 3 {
        r.count += 1;
        r.largest_pm = r.largest_pm.max((um - v).unsigned_abs() * 1000);
        return um;
    }
    v
}

/// Degrees as millidegrees, half to even, in 0..360,000.
pub fn mdeg(deg: f64, r: &mut Rounding) -> i64 {
    if !deg.is_finite() {
        return 0;
    }
    let x = deg * 1000.0;
    let n = x.round_ties_even();
    if n != x {
        r.count += 1;
    }
    (n as i64).rem_euclid(360_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altium_units_round_half_to_even_and_count() {
        let mut r = Rounding::default();
        assert_eq!(nm(10_000, &mut r), 25_400, "a mil");
        assert_eq!(
            nm(39_370, &mut r),
            100_000,
            "a tenth of a millimetre, 99,999.8 nm"
        );
        assert_eq!(nm(-39_370, &mut r), -100_000);
        assert_eq!(nm(25, &mut r), 64, "63.5 nm rounds to the even 64");
        assert_eq!(nm(75, &mut r), 190, "190.5 nm rounds to the even 190");
        assert_eq!(
            nm(157_480, &mut Rounding::default()),
            400_000,
            "0.4 mm, 399,999.2 nm"
        );
        assert_eq!(nm(-157_480, &mut Rounding::default()), -400_000);
        assert_eq!(
            nm(393_700, &mut Rounding::default()),
            1_000_000,
            "1 mm, exact"
        );
        assert_eq!(
            nm(1, &mut Rounding::default()),
            3,
            "2.54 nm: no micrometre within a unit"
        );
        for mils in [1i64, 7, 13, 25, 39] {
            for tenths in 0..10 {
                let raw = mils * 10_000 + tenths * 1_000;
                assert_eq!(
                    nm(raw, &mut Rounding::default()),
                    raw * 127 / 50,
                    "{raw}: tenth mils are exact"
                );
            }
        }
        assert_eq!(r.count, 4);
        assert_eq!(r.largest_pm, 500);
        assert_eq!(
            sch(-63, -14_950, &mut r),
            -16_039_973,
            "(-63 × 100,000 − 14,950) × 127 / 50, exact"
        );
        assert_eq!(r.count, 4);
        assert_eq!(nm_f64(39_370.0, &mut r), Some(100_000));
        assert_eq!(nm_f64(f64::NAN, &mut r), None);
        assert_eq!(mdeg(45.5, &mut r), 45_500);
        assert_eq!(mdeg(-90.0, &mut r), 270_000);
    }
}
