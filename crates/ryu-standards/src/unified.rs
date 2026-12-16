//! Unified inch screw threads: UNC, UNF, UNEF and the constant-pitch UN
//! series, internal classes 1B, 2B and 3B.
//!
//! Sources:
//! - Sizes, their major diameters (number sizes 0.060 + 0.013 n in) and
//!   each series' threads per inch are facts, as FED-STD-H28/2B (public
//!   domain) tabulates them.
//! - Internal limits are formulas: the minimum minor diameter is the
//!   basic minor diameter D − 5√3/8 · p, the minimum major diameter is D,
//!   and the maximum minor diameter adds the class's published
//!   minor-diameter tolerance (`minor_tolerance`). H28/2B adopts them from
//!   ASME B1.1 without restating them; its own printed limits (Appendix A,
//!   Tables II.A.1 and II.A.2) fix the bounds and the rounding, and every
//!   one of their 340 rows to 1-3/4 in is checked (`tests/h28_2b.rs`).
//!   `PRINTED` holds the two values it prints otherwise.
//! - Sizes from 1-13/16 to 3-3/4 in (ryucad 46, #790) are those H28/2B's
//!   Tables II.A.1 and II.A.2 print: UNC at 4.5 threads per inch for 2
//!   and 2-1/4 in and 4 from 2-1/2 in, and the constant-pitch UN series.
//!   Their printed limits check them as they check the rest
//!   (`tests/h28_2b.rs`). 4 in UNC (4 threads per inch, a fact) is built
//!   in too; H28/2B prints no row for it, so only the formulas give it.
//!
//! External classes (1A, 2A, 3A) arrive with ryucad 28.B.

use crate::exact::{Big, isqrt, prod, round_div};
use crate::{NM_PER_IN, Nm, Source, Valued};

/// A unified size and the threads per inch of each series it is in, in
/// tenths (`200` is 20 TPI, `45` is 4.5).
#[derive(Debug, PartialEq, Eq)]
pub struct Size {
    pub name: &'static str,
    pub major: Nm,
    pub unc: Option<u32>,
    pub unf: Option<u32>,
    pub unef: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
    Unc,
    Unf,
    Unef,
}

/// Thousandths of an inch to nanometres.
const fn mil(n: i64) -> Nm {
    n * 25_400
}

/// Number size n: 0.060 + 0.013 n in.
const fn number(n: i64) -> Nm {
    mil(60 + 13 * n)
}

/// A fraction of an inch.
const fn frac(num: i64, den: i64) -> Nm {
    NM_PER_IN * num / den
}

/// Whole threads per inch to tenths.
const fn tenths(t: Option<u32>) -> Option<u32> {
    match t {
        Some(x) => Some(x * 10),
        None => None,
    }
}

macro_rules! s {
    ($name:expr, $major:expr, $c:expr, $f:expr, $e:expr) => {
        Size { name: $name, major: $major, unc: tenths($c), unf: tenths($f), unef: tenths($e) }
    };
}

/// Every size to 4 in, by major diameter, as H28/2B's Tables II.A.1
/// and II.A.2 list them (`tests/h28_2b.rs`).
pub const SIZES: &[Size] = &[
    s!("#0", number(0), None, Some(80), None),
    s!("#1", number(1), Some(64), Some(72), None),
    s!("#2", number(2), Some(56), Some(64), None),
    s!("#3", number(3), Some(48), Some(56), None),
    s!("#4", number(4), Some(40), Some(48), None),
    s!("#5", number(5), Some(40), Some(44), None),
    s!("#6", number(6), Some(32), Some(40), None),
    s!("#8", number(8), Some(32), Some(36), None),
    s!("#10", number(10), Some(24), Some(32), None),
    s!("#12", number(12), Some(24), Some(28), Some(32)),
    s!("1/4", frac(1, 4), Some(20), Some(28), Some(32)),
    s!("5/16", frac(5, 16), Some(18), Some(24), Some(32)),
    s!("3/8", frac(3, 8), Some(16), Some(24), Some(32)),
    s!("7/16", frac(7, 16), Some(14), Some(20), Some(28)),
    s!("1/2", frac(1, 2), Some(13), Some(20), Some(28)),
    s!("9/16", frac(9, 16), Some(12), Some(18), Some(24)),
    s!("5/8", frac(5, 8), Some(11), Some(18), Some(24)),
    s!("11/16", frac(11, 16), None, None, Some(24)),
    s!("3/4", frac(3, 4), Some(10), Some(16), Some(20)),
    s!("13/16", frac(13, 16), None, None, Some(20)),
    s!("7/8", frac(7, 8), Some(9), Some(14), Some(20)),
    s!("15/16", frac(15, 16), None, None, Some(20)),
    s!("1", NM_PER_IN, Some(8), Some(12), Some(20)),
    s!("1-1/16", frac(17, 16), None, None, Some(18)),
    s!("1-1/8", frac(9, 8), Some(7), Some(12), Some(18)),
    s!("1-3/16", frac(19, 16), None, None, Some(18)),
    s!("1-1/4", frac(5, 4), Some(7), Some(12), Some(18)),
    s!("1-5/16", frac(21, 16), None, None, Some(18)),
    s!("1-3/8", frac(11, 8), Some(6), Some(12), Some(18)),
    s!("1-7/16", frac(23, 16), None, None, Some(18)),
    s!("1-1/2", frac(3, 2), Some(6), Some(12), Some(18)),
    s!("1-9/16", frac(25, 16), None, None, Some(18)),
    s!("1-5/8", frac(13, 8), None, None, Some(18)),
    s!("1-11/16", frac(27, 16), None, None, Some(18)),
    s!("1-3/4", frac(7, 4), Some(5), None, None),
    s!("1-13/16", frac(29, 16), None, None, None),
    s!("1-7/8", frac(15, 8), None, None, None),
    s!("1-15/16", frac(31, 16), None, None, None),
    Size {
        name: "2",
        major: frac(2, 1),
        unc: Some(45),
        unf: None,
        unef: None,
    },
    s!("2-1/8", frac(17, 8), None, None, None),
    Size {
        name: "2-1/4",
        major: frac(9, 4),
        unc: Some(45),
        unf: None,
        unef: None,
    },
    s!("2-3/8", frac(19, 8), None, None, None),
    s!("2-1/2", frac(5, 2), Some(4), None, None),
    s!("2-5/8", frac(21, 8), None, None, None),
    s!("2-3/4", frac(11, 4), Some(4), None, None),
    s!("2-7/8", frac(23, 8), None, None, None),
    s!("3", frac(3, 1), Some(4), None, None),
    s!("3-1/4", frac(13, 4), Some(4), None, None),
    s!("3-1/2", frac(7, 2), Some(4), None, None),
    s!("3-3/4", frac(15, 4), Some(4), None, None),
    s!("4", frac(4, 1), Some(4), None, None),
];

/// Sizes above this were built in by ryucad 46 (#790). A project table
/// written before may define them, so `hole_standards` accepts an exact
/// restatement of their values (design 1404).
pub const WIDENED_ABOVE: Nm = frac(7, 4);

/// The constant-pitch series' threads per inch, in tenths.
pub const UN_TPI10: [u32; 8] = [40, 60, 80, 120, 160, 200, 280, 320];

pub fn size(name: &str) -> Option<&'static Size> {
    SIZES.iter().find(|s| s.name == name)
}

pub fn tpi(series: Series, s: &Size) -> Option<u32> {
    match series {
        Series::Unc => s.unc,
        Series::Unf => s.unf,
        Series::Unef => s.unef,
    }
}

/// An internal class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    B1,
    B2,
    B3,
}

impl Class {
    pub const DEFAULT: Class = Class::B2;
    pub const ALL: [Class; 3] = [Class::B1, Class::B2, Class::B3];

    pub fn parse(t: &str) -> Option<Class> {
        match t {
            "1B" => Some(Class::B1),
            "2B" => Some(Class::B2),
            "3B" => Some(Class::B3),
            _ => None,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Class::B1 => "1B",
            Class::B2 => "2B",
            Class::B3 => "3B",
        }
    }
}

pub use crate::iso_metric_limits::{Limits, Which};

/// H28/2B's printed values where the formulas round otherwise: size,
/// threads per inch in tenths, class, which limit, the printed value,
/// the table.
/// 1-1/2-18 UNEF's maximum works out to 1.4399 + 0.0127 = 1.4526 in,
/// printed 1.453 by the rule every other row follows; H28/2B prints
/// 1.452 (and a percent of thread to match).
/// 2-3/8-6 UN's maximum works out to 2.1950 + 0.0300 = 2.2250 in; H28/2B
/// prints 2.226 (and 68.8 percent of thread to match, where every other
/// 6 UN size prints 69.3).
pub const PRINTED: &[(&str, u32, &str, Which, Nm, &str)] = &[
    (
        "1-1/2",
        180,
        "1B",
        Which::MinorMax,
        36_880_800,
        "FED-STD-H28/2B Table II.A.1",
    ),
    (
        "1-1/2",
        180,
        "2B",
        Which::MinorMax,
        36_880_800,
        "FED-STD-H28/2B Table II.A.1",
    ),
    (
        "2-3/8",
        60,
        "1B",
        Which::MinorMax,
        56_540_400,
        "FED-STD-H28/2B Table II.A.1",
    ),
    (
        "2-3/8",
        60,
        "2B",
        Which::MinorMax,
        56_540_400,
        "FED-STD-H28/2B Table II.A.1",
    ),
];

/// The basic minor diameter D − 5√3/8 · p, with p = 10/tpi10 in, to the
/// nanometre (the floor of an irrational number is never a tie).
pub fn basic_minor(major: Nm, tpi10: u32) -> Nm {
    // 8 · 5√3/8 · p in thousandths of a nanometre:
    // √(75 · (254·10^9)² / tpi10²), the same rational as with whole TPI.
    let x8 = isqrt(75 * (254_000_000_000u128).pow(2) / u128::from(tpi10).pow(2)) as i128;
    round_div(i128::from(major) * 8_000 - x8, 8_000) as Nm
}

/// Ten-thousandths of an inch.
const TENTH_MIL: Nm = 2_540;

/// The class's minor-diameter tolerance in ten-thousandths of an inch.
/// H28/2B states no formula of its own (it refers to ASME B1.1); the
/// formulas here are the published ones, and their bounds are the ones
/// H28/2B's printed limits (Tables II.A.1 and II.A.2) all agree with.
/// Threads per inch are in tenths here (n = tpi10 / 10); every formula is
/// the whole-TPI one rewritten as the same rational.
fn minor_tolerance(major: Nm, tpi10: u32, class: Class) -> i128 {
    let n10 = i128::from(tpi10);
    let quarter = major >= NM_PER_IN / 4;
    match class {
        Class::B1 | Class::B2 if quarter => {
            if tpi10 <= 40 {
                // 0.15 p, in 0.0001 in: 1500 / n = 15000 / n10.
                round_div(15_000, n10)
            } else {
                // 0.25 p - 0.40 p², in 0.0001 in: (2500 n - 4000) / n²
                // = (25000 n10 - 400000) / n10².
                round_div(25_000 * n10 - 400_000, n10 * n10)
            }
        }
        // Never more than 0.394 p (the printed limits of #0 to #2 hold the
        // formula to it; 0.394 is the only third decimal they all agree
        // with), nor less than 0.23 p - 1.5 p² or 0.120 p, whichever is
        // greater (3B from 3/8 in: the first at 14 threads per inch and
        // finer, the second at 13 and coarser).
        _ => small_tolerance(major, tpi10)
            .min(round_div(39_400, n10))
            .max(round_div(23_000 * n10 - 1_500_000, n10 * n10))
            .max(round_div(12_000, n10)),
    }
}

/// 0.05 p^(2/3) + 0.03 p/D - 0.002 in, in 0.0001 in (nearest; the
/// p^(2/3) term decided by cubing), over n = tpi10 / 10: both sides of
/// the comparison are the whole-TPI ones times ten.
fn small_tolerance(major: Nm, tpi10: u32) -> i128 {
    let n10 = u128::from(tpi10);
    let d = major as u128; // nm; D in inches is d / 25.4e6.
    // Is the tolerance at least k/2 (half ten-thousandths)? Then the
    // nearest whole k is found by stepping.
    let at_least_half = |k2: i128| {
        // 0.05 p^(2/3) >= R = k2/2e4 - 0.03·25.4e6/(n d) + 0.002, with
        // numerator and denominator ten times the whole-TPI ones
        // (n10 = 10 n).
        let nd = (n10 * d) as i128;
        let r_num = k2 * nd + 40 * nd - 2 * 762_000 * 100_000;
        let r_den = 20_000 * nd;
        if r_num <= 0 {
            return true;
        }
        // (0.05)^3 p^2 = 1 / (80 n10^2) >= r_num^3 / r_den^3.
        let left: Big = prod(&[(r_den as u128, 3)]);
        left >= prod(&[(80, 1), (n10, 2), (r_num as u128, 3)])
    };
    let mut k = 0i128;
    while at_least_half(2 * k + 1) {
        k += 1;
    }
    k
}

/// The limits of `size` at `tpi` in `class`.
pub fn internal_limits(size: &Size, tpi10: u32, class: Class) -> Limits {
    let formula = Source::Formula("FED-STD-H28/2B");
    // H28/2B's printed limits round so (each rule fixed by its rows):
    // - the minimum is the basic minor diameter to 0.0001 in, printed to
    //   0.001 in from #6 (0.138 in) up, for every class;
    // - 1B and 2B's maximum is that 0.0001 in minimum plus the tolerance
    //   (1/4-20: 0.1959 + 0.0115 = 0.2074, printed 0.207), printed as the
    //   minimum is;
    // - 3B's maximum is the unrounded basic minor diameter plus the
    //   tolerance, to 0.0001 in (#8-32: 0.130171 + 0.0087 = 0.1389), and
    //   always printed so.
    let tenth = |nm: Nm| round_div(i128::from(nm), i128::from(TENTH_MIL)) as Nm * TENTH_MIL;
    let thou = |nm: Nm| {
        if size.major < number(6) {
            nm
        } else {
            round_div(i128::from(nm), 25_400) as Nm * 25_400
        }
    };
    let basic = basic_minor(size.major, tpi10);
    let tol = minor_tolerance(size.major, tpi10, class) as Nm * TENTH_MIL;
    let min = tenth(basic);
    let max = match class {
        Class::B3 => tenth(basic + tol),
        Class::B1 | Class::B2 => thou(min + tol),
    };
    let mut out = Limits {
        minor: (Valued::new(thou(min), formula), Valued::new(max, formula)),
        major_min: Valued::new(size.major, formula),
    };
    for &(name, t, c, which, value, table) in PRINTED {
        if (name, t, c) == (size.name, tpi10, class.text()) {
            let v = Valued::new(value, Source::Public(table));
            match which {
                Which::MinorMin => out.minor.0 = v,
                Which::MinorMax => out.minor.1 = v,
                Which::MajorMin => out.major_min = v,
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_series() {
        let q = size("1/4").unwrap();
        assert_eq!(q.major, NM_PER_IN / 4);
        assert_eq!((q.unc, q.unf, q.unef), (Some(200), Some(280), Some(320)));
        assert_eq!(size("#10").unwrap().major, 4_826_000); // 0.190 in
        assert_eq!(size("#0").unwrap().unc, None);
        assert_eq!(size("#0").unwrap().unf, Some(800));
        assert_eq!(size("1-1/2").unwrap().unc, Some(60));
        assert_eq!(tpi(Series::Unc, size("1/2").unwrap()), Some(130));
        assert!(SIZES.windows(2).all(|w| w[0].major < w[1].major));
    }

    #[test]
    fn quarter_twenty_2b_by_hand() {
        // H28/2B: 1/4-20 UNC-2B minor 0.196 to 0.207, major at least 0.2500.
        let l = internal_limits(size("1/4").unwrap(), 200, Class::B2);
        assert_eq!(
            (l.minor.0.value, l.minor.1.value, l.major_min.value),
            (4_978_400, 5_257_800, 6_350_000)
        );
        assert_eq!(l.minor.1.source, crate::Source::Formula("FED-STD-H28/2B"));
    }

    #[test]
    fn tenths_are_the_same_rationals() {
        // basic_minor over tenths equals the whole-TPI formula's value.
        assert_eq!(basic_minor(NM_PER_IN / 4, 200), 4_975_185);
        // 4.5 TPI: 2 - 5√3/8 · (1/4.5) in.
        assert_eq!(basic_minor(2 * NM_PER_IN, 45), 44_689_710);
    }

    #[test]
    fn sizes_to_four_inches() {
        let two = size("2").unwrap();
        assert_eq!((two.major, two.unc), (2 * NM_PER_IN, Some(45)));
        assert_eq!(size("2-1/4").unwrap().unc, Some(45));
        assert_eq!(size("2-1/2").unwrap().unc, Some(40));
        assert_eq!(size("4").unwrap().unc, Some(40));
        assert_eq!(size("4").unwrap().major, 4 * NM_PER_IN);
        // UNF and UNEF stop below 2 in; the UN series covers every size.
        let wide = || SIZES.iter().filter(|s| s.major > WIDENED_ABOVE);
        assert!(wide().all(|s| s.unf.is_none() && s.unef.is_none()));
        assert_eq!(wide().count(), 16);
        let l = internal_limits(two, 45, Class::B2);
        assert!(l.minor.0.value < l.minor.1.value);
    }

    #[test]
    fn classes() {
        for t in ["1B", "2B", "3B"] {
            assert_eq!(Class::parse(t).unwrap().text(), t);
        }
        assert_eq!(
            Class::parse("2A"),
            None,
            "external classes arrive with 28.B"
        );
        assert_eq!(Class::DEFAULT, Class::B2);
    }
}
