//! Transmission-line impedance by closed-form models (design 1036,
//! ryueda 8.C), each written from its paper and cited where it is used.
//! Plain numbers in, plain numbers out: lengths in any one unit, εr
//! unitless, ohms. Every transcendental function is `ryu_math`'s and the
//! order of operations is fixed, so a result has the same bits on every
//! platform. Solder mask, losses and frequency dependence aren't
//! modelled (ryueda 12's field solver will be): every value is the
//! uncoated, static, lossless line's.
//!
//! The models' stated accuracy over their published ranges is about 1 %
//! to 3 % ([`Model::accuracy`]); outside a range nothing is extrapolated
//! silently ([`Model::range`], [`Geometry::in_range`]).

use ryu_math::{exp, ln, pow, sqrt};

/// Free space's wave impedance in ohms, μ0·c (CODATA 2018).
pub const ETA0: f64 = 376.730_313_668;
const PI: f64 = core::f64::consts::PI;
const E: f64 = core::f64::consts::E;

fn cosh(x: f64) -> f64 {
    let e = exp(x);
    (e + 1.0 / e) / 2.0
}

fn tanh(x: f64) -> f64 {
    if x > 20.0 {
        return 1.0;
    }
    let e = exp(2.0 * x);
    (e - 1.0) / (e + 1.0)
}

fn coth(x: f64) -> f64 {
    1.0 / tanh(x)
}

/// A single line: its characteristic impedance (ohms) and effective
/// permittivity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub z0: f64,
    pub eeff: f64,
}

/// Hammerstad and Jensen, "Accurate Models for Microstrip Computer-Aided
/// Design", IEEE MTT-S Digest 1980, pp. 407-409, eq. (1)-(2): the
/// zero-thickness impedance in air of a strip of normalised width `u`
/// (W/h). Stated accuracy: 0.01 % for u ≤ 1, 0.03 % for u ≤ 1000.
fn z01(u: f64) -> f64 {
    let f = 6.0 + (2.0 * PI - 6.0) * exp(-pow(30.666 / u, 0.7528));
    ETA0 / (2.0 * PI) * ln(f / u + sqrt(1.0 + 4.0 / (u * u)))
}

/// Hammerstad and Jensen (1980) eq. (3)-(5): the zero-thickness
/// effective permittivity. Stated accuracy: 0.2 % for 0.01 ≤ u ≤ 100 and
/// εr ≤ 128.
fn eeff0(u: f64, er: f64) -> f64 {
    let u2 = u * u;
    let u4 = u2 * u2;
    let r = u / 52.0;
    let s = u / 18.1;
    let a = 1.0 + ln((u4 + r * r) / (u4 + 0.432)) / 49.0 + ln(1.0 + s * s * s) / 18.7;
    let b = 0.564 * pow((er - 0.9) / (er + 3.0), 0.053);
    (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * pow(1.0 + 10.0 / u, -a * b)
}

/// Hammerstad and Jensen's (1980) thickness corrections, eq. (6)-(8),
/// after Wheeler: the normalised width in air (`u1`) and in the
/// dielectric (`ur`) of a strip `t/h` thick.
fn thick_u(u: f64, th: f64, er: f64) -> (f64, f64) {
    if th <= 0.0 {
        return (u, u);
    }
    let c = coth(sqrt(6.517 * u));
    let du1 = th / PI * ln(1.0 + 4.0 * E / (th * c * c));
    let dur = 0.5 * (1.0 + 1.0 / cosh(sqrt(er - 1.0))) * du1;
    (u + du1, u + dur)
}

/// A microstrip of width `w` over a reference `h` away, copper `t`
/// thick, on a dielectric of `er`: Hammerstad and Jensen (1980) with
/// the thickness correction they give after Wheeler.
pub fn microstrip(w: f64, h: f64, t: f64, er: f64) -> Line {
    let (u1, ur) = thick_u(w / h, t / h, er);
    let zr = z01(ur);
    let er_r = eeff0(ur, er);
    let ratio = z01(u1) / zr;
    Line {
        z0: zr / sqrt(er_r),
        eeff: er_r * ratio * ratio,
    }
}

/// K(k)/K(k′), the ratio of complete elliptic integrals of the first
/// kind with k′ = √(1 − k²): Hilberg, "From Approximations to Exact
/// Relations for Characteristic Impedances", IEEE MTT-17, 1969
/// (relative error under 8·10⁻⁶). `1 − √k′` is formed without
/// cancellation for small k.
pub fn kratio(k: f64) -> f64 {
    let kp = sqrt((1.0 - k) * (1.0 + k));
    if k <= core::f64::consts::FRAC_1_SQRT_2 {
        let skp = sqrt(kp);
        let one_minus = (k * k / (1.0 + kp)) / (1.0 + skp);
        PI / ln(2.0 * (1.0 + skp) / one_minus)
    } else {
        let sk = sqrt(k);
        let one_minus = (kp * kp / (1.0 + k)) / (1.0 + sk);
        ln(2.0 * (1.0 + sk) / one_minus) / PI
    }
}

/// Wheeler, "Transmission-Line Properties of a Strip Line Between
/// Parallel Planes", IEEE MTT-26, 1978, eq. (5)-(6): how much wider a
/// strip of thickness `t` acts than a zero-thickness one, between plates
/// `b` apart: Δw/(b − t) = x/(π(1 − x))·{…} with x = t/b, that is
/// Δw = (t/π)·{…}. Stated for t/b ≤ 0.25.
pub fn wheeler_dw(w: f64, b: f64, t: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    let x = t / b;
    let m = 6.0 / (3.0 + 2.0 * x / (1.0 - x));
    let p = x / (2.0 - x);
    let q = 0.0796 * x / (w / b + 1.1 * x);
    t / PI * (1.0 - 0.5 * ln(p * p + pow(q, m)))
}

/// A stripline of width `w`, copper `t` thick, centred between planes
/// `b` apart (b includes t), in `er`: Cohn, "Characteristic Impedance of
/// the Shielded-Strip Transmission Line", IRE MTT-2, 1954, exact for
/// zero thickness (Z0 = 30π/√εr · K(k)/K(k′), k = sech(πw/2b)), with the
/// strip widened by Wheeler's Δw (1978) for its thickness. Wheeler's
/// zero-thickness equivalent lies between plates b − t apart, so the
/// widened strip is evaluated over b − t (equal to b at zero thickness).
pub fn stripline(w: f64, b: f64, t: f64, er: f64) -> Line {
    let we = w + wheeler_dw(w, b, t);
    let k = 1.0 / cosh(PI * we / (2.0 * (b - t)));
    Line {
        z0: 30.0 * PI / sqrt(er) * kratio(k),
        eeff: er,
    }
}

/// An offset stripline: `h1` of dielectric below the strip and `h2`
/// above. Wadell, Transmission Line Design Handbook (Artech House,
/// 1991), §3.6: the parallel combination of the two symmetric striplines
/// whose planes are 2·h1 + t and 2·h2 + t apart.
pub fn offset_stripline(w: f64, h1: f64, h2: f64, t: f64, er: f64) -> Line {
    let a = stripline(w, 2.0 * h1 + t, t, er).z0;
    let b = stripline(w, 2.0 * h2 + t, t, er).z0;
    Line {
        z0: 2.0 * a * b / (a + b),
        eeff: er,
    }
}

/// An edge-coupled pair's even and odd modes, ohms, and their effective
/// permittivities.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coupled {
    pub even: f64,
    pub odd: f64,
    pub eeff_even: f64,
    pub eeff_odd: f64,
}

impl Coupled {
    /// The differential impedance: twice the odd mode's.
    pub fn diff(&self) -> f64 {
        2.0 * self.odd
    }
}

/// Two microstrips of width `w`, `s` apart, over a reference `h` away:
/// Kirschning and Jansen, "Accurate Wide-Range Design Equations for the
/// Frequency-Dependent Characteristic of Parallel Coupled Microstrip
/// Lines", IEEE MTT-32, 1984, their static (zero-frequency) equations for
/// εeff,e, εeff,o, Z0e and Z0o with Q1-Q10. Stated for 0.1 ≤ u ≤ 10,
/// 0.1 ≤ g ≤ 10, 1 ≤ εr ≤ 18. Copper thickness enters as Hammerstad
/// and Jensen's single-line correction (the corrected u and the single
/// line's Z0 and εeff): an approximation, stated.
pub fn coupled_microstrip(w: f64, s: f64, h: f64, t: f64, er: f64) -> Coupled {
    let single = microstrip(w, h, t, er);
    let (z0, ee) = (single.z0, single.eeff);
    let u = thick_u(w / h, t / h, er).1;
    let g = s / h;
    let g2 = g * g;
    // Even mode's permittivity.
    let v = u * (20.0 + g2) / (10.0 + g2) + g * exp(-g);
    let v2 = v * v;
    let v4 = v2 * v2;
    let (r, q) = (v / 52.0, v / 18.1);
    let ae = 1.0 + ln((v4 + r * r) / (v4 + 0.432)) / 49.0 + ln(1.0 + q * q * q) / 18.7;
    let be = 0.564 * pow((er - 0.9) / (er + 3.0), 0.053);
    let eeff_even = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * pow(1.0 + 10.0 / v, -ae * be);
    // Odd mode's.
    let ao = 0.7287 * (ee - (er + 1.0) / 2.0) * (1.0 - exp(-0.179 * u));
    let bo = 0.747 * er / (0.15 + er);
    let co = bo - (bo - 0.207) * exp(-0.414 * u);
    let d_o = 0.593 + 0.694 * exp(-0.562 * u);
    let eeff_odd = ((er + 1.0) / 2.0 + ao - ee) * exp(-co * pow(g, d_o)) + ee;
    // Impedances, with Q1-Q10.
    let g10 = pow(g, 10.0);
    let q1 = 0.8695 * pow(u, 0.194);
    let q2 = 1.0 + 0.7519 * g + 0.189 * pow(g, 2.31);
    let q3 = 0.1975
        + pow(16.6 + pow(8.4 / g, 6.0), -0.387)
        + ln(g10 / (1.0 + pow(g / 3.4, 10.0))) / 241.0;
    let q4 = 2.0 * q1 / q2 / (exp(-g) * pow(u, q3) + (2.0 - exp(-g)) * pow(u, -q3));
    let q5 = 1.794 + 1.14 * ln(1.0 + 0.638 / (g + 0.517 * pow(g, 2.43)));
    let q6 = 0.2305
        + ln(g10 / (1.0 + pow(g / 5.8, 10.0))) / 281.3
        + ln(1.0 + 0.598 * pow(g, 1.154)) / 5.1;
    let q7 = (10.0 + 190.0 * g2) / (1.0 + 82.3 * g2 * g);
    let q8 = exp(-6.5 - 0.95 * ln(g) - pow(g / 0.15, 5.0));
    let q9 = ln(q7) * (q8 + 1.0 / 16.5);
    let q10 = q4 - q5 / q2 * exp(q6 * ln(u) / pow(u, q9));
    let se = sqrt(ee);
    Coupled {
        even: z0 * sqrt(ee / eeff_even) / (1.0 - q4 * se * z0 / ETA0),
        odd: z0 * sqrt(ee / eeff_odd) / (1.0 - q10 * se * z0 / ETA0),
        eeff_even,
        eeff_odd,
    }
}

/// Two striplines of width `w`, `s` apart, centred between planes `b`
/// apart: Cohn, "Shielded Coupled-Strip Transmission Line", IRE MTT-3,
/// 1955, exact for zero thickness (Z0e = 30π/√εr · K(k′e)/K(ke) with
/// ke = tanh(πw/2b)·tanh(π(w+s)/2b), Z0o likewise with
/// ko = tanh(πw/2b)·coth(π(w+s)/2b)). Thickness widens each strip by
/// Wheeler's Δw and narrows the gap by as much, the centres kept, over
/// plates b − t apart as [`stripline`]: an approximation, stated for
/// t/b ≤ 0.1.
pub fn coupled_stripline(w: f64, s: f64, b: f64, t: f64, er: f64) -> Coupled {
    let dw = wheeler_dw(w, b, t);
    let (we, se) = (w + dw, s - dw);
    let bt = b - t;
    let a = tanh(PI * we / (2.0 * bt));
    let c = PI * (we + se) / (2.0 * bt);
    let ke = a * tanh(c);
    let ko = a * coth(c);
    let k = 30.0 * PI / sqrt(er);
    Coupled {
        even: k / kratio(ke),
        odd: k / kratio(ko),
        eeff_even: er,
        eeff_odd: er,
    }
}

/// An offset edge-coupled stripline: each mode the parallel combination
/// of the two symmetric pairs (as [`offset_stripline`]): an
/// approximation, stated.
pub fn offset_coupled_stripline(w: f64, s: f64, h1: f64, h2: f64, t: f64, er: f64) -> Coupled {
    let a = coupled_stripline(w, s, 2.0 * h1 + t, t, er);
    let b = coupled_stripline(w, s, 2.0 * h2 + t, t, er);
    let par = |x: f64, y: f64| 2.0 * x * y / (x + y);
    Coupled {
        even: par(a.even, b.even),
        odd: par(a.odd, b.odd),
        eeff_even: er,
        eeff_odd: er,
    }
}

/// A line's model, named in rules' sources (`impedance:<name>`) and
/// findings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Model {
    Microstrip,
    CoupledMicrostrip,
    Stripline,
    OffsetStripline,
    CoupledStripline,
    OffsetCoupledStripline,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Microstrip => "microstrip",
            Model::CoupledMicrostrip => "coupled-microstrip",
            Model::Stripline => "stripline",
            Model::OffsetStripline => "offset-stripline",
            Model::CoupledStripline => "coupled-stripline",
            Model::OffsetCoupledStripline => "offset-coupled-stripline",
        }
    }

    /// The papers it is written from.
    pub fn citation(self) -> &'static str {
        match self {
            Model::Microstrip => "Hammerstad and Jensen (1980), thickness after Wheeler",
            Model::CoupledMicrostrip => "Kirschning and Jansen (1984), static",
            Model::Stripline => "Cohn (1954), thickness after Wheeler (1978)",
            Model::OffsetStripline => "Wadell (1991) over Cohn (1954)",
            Model::CoupledStripline => "Cohn (1955), thickness after Wheeler (1978)",
            Model::OffsetCoupledStripline => "Wadell's combination over Cohn (1955)",
        }
    }

    /// The range it is stated for, as text.
    pub fn range(self) -> &'static str {
        match self {
            Model::Microstrip => "0.1 <= w/h <= 20, t/h <= 0.2, 1 <= er <= 128",
            Model::CoupledMicrostrip => {
                "0.1 <= w/h <= 10, 0.1 <= s/h <= 10, t/h <= 0.2, 1 <= er <= 18"
            }
            Model::Stripline | Model::OffsetStripline => "0.1 <= w/(b-t) <= 10, t/b <= 0.25",
            Model::CoupledStripline | Model::OffsetCoupledStripline => {
                "0.1 <= w/(b-t) <= 10, 0.05 <= s/b <= 5, t/b <= 0.1"
            }
        }
    }

    /// Its stated accuracy over that range.
    pub fn accuracy(self) -> &'static str {
        match self {
            Model::Microstrip => "about 1 %",
            Model::CoupledMicrostrip => "about 1 % (static), 2 % with thickness",
            Model::Stripline => "under 1 %",
            Model::OffsetStripline | Model::CoupledStripline => "about 2 %",
            Model::OffsetCoupledStripline => "about 3 %",
        }
    }
}

/// What a track on a layer is, from the stackup: over one reference, or
/// between two (`h1` of dielectric on one side of the strip, `h2` on the
/// other).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geometry {
    Microstrip { h: f64, t: f64, er: f64 },
    Stripline { h1: f64, h2: f64, t: f64, er: f64 },
}

impl Geometry {
    /// A single line of width `w`: its model and impedance.
    pub fn single(&self, w: f64) -> (Model, f64) {
        match *self {
            Geometry::Microstrip { h, t, er } => (Model::Microstrip, microstrip(w, h, t, er).z0),
            Geometry::Stripline { h1, h2, t, er } if h1 == h2 => {
                (Model::Stripline, stripline(w, h1 + h2 + t, t, er).z0)
            }
            Geometry::Stripline { h1, h2, t, er } => (
                Model::OffsetStripline,
                offset_stripline(w, h1, h2, t, er).z0,
            ),
        }
    }

    /// A pair of width `w`, `s` apart: its model and differential
    /// impedance.
    pub fn diff(&self, w: f64, s: f64) -> (Model, f64) {
        match *self {
            Geometry::Microstrip { h, t, er } => (
                Model::CoupledMicrostrip,
                coupled_microstrip(w, s, h, t, er).diff(),
            ),
            Geometry::Stripline { h1, h2, t, er } if h1 == h2 => (
                Model::CoupledStripline,
                coupled_stripline(w, s, h1 + h2 + t, t, er).diff(),
            ),
            Geometry::Stripline { h1, h2, t, er } => (
                Model::OffsetCoupledStripline,
                offset_coupled_stripline(w, s, h1, h2, t, er).diff(),
            ),
        }
    }

    /// Whether `w` (and the gap `s` for a pair) lie in the model's range.
    pub fn in_range(&self, w: f64, s: Option<f64>) -> bool {
        match *self {
            Geometry::Microstrip { h, t, er } => {
                let (u, th) = (w / h, t / h);
                match s {
                    None => (0.1..=20.0).contains(&u) && th <= 0.2 && (1.0..=128.0).contains(&er),
                    Some(s) => {
                        (0.1..=10.0).contains(&u)
                            && (0.1..=10.0).contains(&(s / h))
                            && th <= 0.2
                            && (1.0..=18.0).contains(&er)
                    }
                }
            }
            Geometry::Stripline { h1, h2, t, .. } => {
                // The nearer plane's symmetric line bounds both forms.
                let b = 2.0 * h1.min(h2) + t;
                let r = w / (b - t);
                let single = (0.1..=10.0).contains(&r) && t / b <= 0.25;
                match s {
                    None => single,
                    Some(s) => single && (0.05..=5.0).contains(&(s / b)) && t / b <= 0.1,
                }
            }
        }
    }
}

/// Impedance rounded once, to the milliohm (design 1036: every rule is
/// judged against the rounded value).
pub fn mohm(z: f64) -> i64 {
    (z * 1000.0 + 0.5) as i64
}

/// Solved widths and gaps are rounded to this, 1 µm (question 1446: the
/// 50 µm routing grid moves a pair's impedance by up to about 7 %).
pub const SOLVE_GRID_NM: i64 = 1_000;
/// Bisection steps: fixed, so a solve does the same work everywhere.
pub const SOLVE_STEPS: usize = 64;
/// The widest strip and gap a solve looks at: 10 mm.
pub const SOLVE_MAX_NM: i64 = 10_000_000;

/// A solve's answer: the value (nanometres, on the solve grid), or the
/// closest end's impedance when no value in [floor, max] meets the
/// target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solve {
    Found(i64),
    Unreachable { at: i64, closest_mohm: i64 },
}

/// The `x` in [`floor`, [`SOLVE_MAX_NM`]] where `f(x)` meets `target`
/// (milliohms), by bisection in [`SOLVE_STEPS`] steps; `falling` when `f`
/// falls as `x` grows (a width), else rises (a gap).
fn solve(f: impl Fn(f64) -> f64, target_mohm: i64, floor: i64, falling: bool) -> Solve {
    let target = target_mohm as f64 / 1000.0;
    let (lo, hi) = (floor as f64, SOLVE_MAX_NM as f64);
    let (at_lo, at_hi) = (f(lo), f(hi));
    let reachable = if falling {
        at_hi <= target && target <= at_lo
    } else {
        at_lo <= target && target <= at_hi
    };
    if !reachable {
        // Past the floor's end, the floor is the closest a rule allows;
        // past the far end, the far end is.
        let floor_side = if falling {
            target > at_lo
        } else {
            target < at_lo
        };
        let (at, z) = if floor_side {
            (floor, at_lo)
        } else {
            (SOLVE_MAX_NM, at_hi)
        };
        return Solve::Unreachable {
            at,
            closest_mohm: mohm(z),
        };
    }
    let (mut a, mut b) = (lo, hi);
    for _ in 0..SOLVE_STEPS {
        let m = (a + b) / 2.0;
        let above = f(m) > target;
        if above == falling {
            a = m;
        } else {
            b = m;
        }
    }
    let x = (a + b) / 2.0;
    let g = SOLVE_GRID_NM as f64;
    let snapped = ((x / g) + 0.5) as i64 * SOLVE_GRID_NM;
    Solve::Found(snapped.max(floor))
}

/// The single line's width for `target_mohm`, no narrower than `floor`.
pub fn solve_width(g: &Geometry, target_mohm: i64, floor: i64) -> Solve {
    solve(|w| g.single(w).1, target_mohm, floor, true)
}

/// A pair's width at gap `s` for a differential `target_mohm`.
pub fn solve_pair_width(g: &Geometry, target_mohm: i64, s: i64, floor: i64) -> Solve {
    solve(|w| g.diff(w, s as f64).1, target_mohm, floor, true)
}

/// A pair's gap at width `w` for a differential `target_mohm`, no
/// narrower than `floor` (the clearance).
pub fn solve_pair_gap(g: &Geometry, target_mohm: i64, w: i64, floor: i64) -> Solve {
    solve(|s| g.diff(w as f64, s).1, target_mohm, floor, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(got: f64, want: f64, rel: f64) {
        assert!(
            (got - want).abs() <= want.abs() * rel,
            "got {got}, want {want} within {rel}"
        );
    }

    /// Hammerstad and Jensen's zero-thickness line in air at w/h = 1:
    /// 60·ln(6 + √5) ≈ 126.4 Ω, εeff = 1.
    #[test]
    fn a_square_microstrip_in_air() {
        let l = microstrip(1.0, 1.0, 0.0, 1.0);
        near(l.z0, 126.4239, 1e-5);
        near(l.eeff, 1.0, 1e-12);
    }

    /// Pozar, Microwave Engineering (4th ed., 2012), Example 3.7: a 50 Ω
    /// line on εr = 2.20 has W/d = 3.081 and εe = 1.87. Pozar's Z0 is
    /// Hammerstad's simplified form (within 0.5 % here); his εe is the
    /// simpler (1 + 12/u)^-½ form, 0.6 % under the full model's 1.881.
    #[test]
    fn pozars_fifty_ohm_line() {
        let l = microstrip(3.081, 1.0, 0.0, 2.20);
        near(l.z0, 50.0, 5e-3);
        near(l.eeff, 1.87, 1e-2);
    }

    /// The formula's own values, from an independent transcription
    /// (Python, the same equations) on 2026-11-30: jlc-4l's top layer,
    /// 0.2 mm and 0.35 mm over 0.2104 mm of 7628 (εr 4.4), 35 µm copper.
    #[test]
    fn jlc_4l_top_layer_lines() {
        let a = microstrip(200_000.0, 210_400.0, 35_000.0, 4.4);
        near(a.z0, 67.94068, 1e-5);
        near(a.eeff, 2.992866, 1e-5);
        let b = microstrip(350_000.0, 210_400.0, 35_000.0, 4.4);
        near(b.z0, 51.71111, 1e-5);
    }

    #[test]
    fn copper_thickness_lowers_the_impedance() {
        let thin = microstrip(200_000.0, 210_400.0, 0.0, 4.4).z0;
        let thick = microstrip(200_000.0, 210_400.0, 35_000.0, 4.4).z0;
        assert!(thick < thin, "{thick} < {thin}");
    }

    /// Pozar (4th ed.), Example 3.5: a 50 Ω stripline with b = 0.32 cm
    /// and εr = 2.20 has W = 0.266 cm.
    #[test]
    fn pozars_fifty_ohm_stripline() {
        near(stripline(0.266, 0.32, 0.0, 2.20).z0, 50.0, 5e-3);
    }

    /// Hilberg's ratio against the complete elliptic integrals at k = 0.5
    /// (K = 1.685750354812596, K' = K(√0.75) = 2.156515647499643,
    /// Abramowitz and Stegun table 17.1); and K(k)/K(k') · K(k')/K(k) = 1.
    #[test]
    fn hilbergs_ratio() {
        near(
            kratio(0.5),
            1.685_750_354_812_596 / 2.156_515_647_499_643,
            1e-5,
        );
        near(kratio(0.9) * kratio(sqrt(1.0 - 0.81)), 1.0, 1e-5);
    }

    /// Cohn's exact zero-thickness form at w/b = 1 in air, and Wheeler's
    /// closed form (1978) for it, 65.2066 Ω: within 0.5 %.
    #[test]
    fn cohn_and_wheeler_agree() {
        let c = stripline(1.0, 1.0, 0.0, 1.0).z0;
        near(c, 65.39887, 1e-5);
        near(c, 65.2066, 5e-3);
    }

    /// A thick strip against Wheeler's closed form (1978, his eq. (2)-(6),
    /// stated within 0.5 % for w′/(b − t) < 10), εr 4.4, computed in
    /// Python on 2026-11-30 with Δw = (t/π)·{…} (review of #1243: the
    /// first references went through the same short Δw as the code).
    #[test]
    fn a_thick_stripline_agrees_with_wheeler() {
        near(stripline(150.0, 450.0, 35.0, 4.4).z0, 49.39, 5e-3);
        near(stripline(100.0, 400.0, 35.0, 4.4).z0, 54.18, 5e-3);
        near(stripline(300.0, 600.0, 17.0, 4.4).z0, 44.80, 5e-3);
        near(stripline(50.0, 200.0, 35.0, 4.4).z0, 46.79, 5e-3);
    }

    /// Wheeler's Δw for a wide strip against Cohn's exact fringing (Cohn
    /// 1954; Wheeler 1978 eq. (4)): Δw/(b − t) = (1/π)[2y·ln(y + 1) −
    /// (y − 1)·ln(y² − 1) − 2·ln 2] with y = 1/(1 − x), 0.13856 at
    /// x = t/b = 0.1. Wheeler's approximation is 0.13951 there, within
    /// 1 %. Computed here, not through the function under test.
    #[test]
    fn wheelers_widening_meets_cohns_exact_fringing() {
        let (b, t) = (1.0, 0.1);
        let y = 1.0 / (1.0 - t / b);
        let cohn = (2.0 * y * ln(y + 1.0) - (y - 1.0) * ln(y * y - 1.0) - 2.0 * ln(2.0)) / PI;
        near(cohn, 0.13856, 1e-4);
        let wide = wheeler_dw(1.0e9, b, t) / (b - t);
        near(wide, cohn, 1e-2);
        near(wide, 0.13951, 1e-4);
    }

    #[test]
    fn a_centred_offset_stripline_is_the_symmetric_one() {
        let s = stripline(150_000.0, 500_000.0, 15_200.0, 4.4).z0;
        let h = (500_000.0 - 15_200.0) / 2.0;
        let o = offset_stripline(150_000.0, h, h, 15_200.0, 4.4).z0;
        near(o, s, 1e-12);
        let nearer = offset_stripline(150_000.0, h / 2.0, h, 15_200.0, 4.4).z0;
        assert!(nearer < s, "nearer one plane is lower: {nearer} < {s}");
    }

    /// The formula's own values (Python transcription, 2026-11-30).
    #[test]
    fn coupled_microstrip_modes() {
        let c = coupled_microstrip(1.0, 1.0, 1.0, 0.0, 10.0);
        near(c.even, 55.17869, 1e-5);
        near(c.odd, 42.04994, 1e-5);
        near(c.eeff_even, 7.271459, 1e-5);
        near(c.eeff_odd, 5.984036, 1e-5);
        let j = coupled_microstrip(150_000.0, 150_000.0, 210_400.0, 0.0, 4.4);
        near(j.diff(), 131.0447, 1e-5);
    }

    /// Far apart, both modes are the single line's (within 0.5 %).
    #[test]
    fn far_apart_halves_are_single_lines() {
        let c = coupled_microstrip(1.0, 20.0, 1.0, 0.0, 4.4);
        let s = microstrip(1.0, 1.0, 0.0, 4.4).z0;
        near(c.even, s, 5e-3);
        near(c.odd, s, 5e-3);
        // With thickness too: far apart, the coupled form is the single one.
        let thick = coupled_stripline(150.0, 20_000.0, 450.0, 35.0, 4.4);
        let single = stripline(150.0, 450.0, 35.0, 4.4).z0;
        near(thick.even, single, 1e-6);
        near(thick.odd, single, 1e-6);
        let cs = coupled_stripline(1.0, 50.0, 1.0, 0.0, 1.0);
        near(cs.even, 65.39887, 1e-5);
        near(cs.odd, 65.39887, 1e-5);
    }

    #[test]
    fn edge_coupled_stripline_modes() {
        let c = coupled_stripline(0.2, 0.2, 1.0, 0.0, 4.0);
        near(c.even, 94.63296, 1e-5);
        near(c.odd, 57.15802, 1e-5);
    }

    #[test]
    fn a_wider_gap_raises_the_differential_impedance() {
        let a = coupled_microstrip(150_000.0, 100_000.0, 210_400.0, 35_000.0, 4.4).diff();
        let b = coupled_microstrip(150_000.0, 200_000.0, 210_400.0, 35_000.0, 4.4).diff();
        assert!(b > a, "{b} > {a}");
    }

    fn top() -> Geometry {
        Geometry::Microstrip {
            h: 210_400.0,
            t: 35_000.0,
            er: 4.4,
        }
    }

    #[test]
    fn a_fifty_ohm_width_on_jlc_4ls_top() {
        // 372,118 nm by the formula (Python, 2026-11-30); the solve grid
        // is 1 µm.
        match solve_width(&top(), 50_000, 90_000) {
            Solve::Found(w) => {
                assert_eq!(w, 372_000);
                let (_, z) = top().single(w as f64);
                assert!((z - 50.0).abs() < 0.05, "{z}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_ninety_ohm_pair_width_at_a_set_gap() {
        // 311,034 nm at a 150 µm gap by the formula.
        match solve_pair_width(&top(), 90_000, 150_000, 90_000) {
            Solve::Found(w) => assert_eq!(w, 311_000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_target_past_the_floor_is_unreachable() {
        // 200 Ω would need a strip narrower than the 90 µm floor.
        match solve_width(&top(), 200_000, 90_000) {
            Solve::Unreachable { at, closest_mohm } => {
                assert_eq!(at, 90_000);
                assert_eq!(closest_mohm, mohm(top().single(90_000.0).1));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ranges_are_the_papers() {
        assert!(top().in_range(200_000.0, None));
        assert!(!top().in_range(20_000.0, None), "w/h under 0.1");
        assert!(!top().in_range(200_000.0, Some(10_000.0)), "g under 0.1");
        let s = Geometry::Stripline {
            h1: 210_400.0,
            h2: 210_400.0,
            t: 15_200.0,
            er: 4.4,
        };
        assert_eq!(s.single(150_000.0).0, Model::Stripline);
        let o = Geometry::Stripline {
            h1: 210_400.0,
            h2: 1_065_000.0,
            t: 15_200.0,
            er: 4.5,
        };
        assert_eq!(o.single(150_000.0).0, Model::OffsetStripline);
        assert_eq!(
            o.diff(150_000.0, 150_000.0).0,
            Model::OffsetCoupledStripline
        );
    }

    #[test]
    fn milliohms_round_once() {
        assert_eq!(mohm(50.0004), 50_000);
        assert_eq!(mohm(50.0006), 50_001);
    }

    /// JLC's impedance calculator for JLC04161H-7628's outer layer, read
    /// by the coxswain from <URL> on <DATE>: <QUOTE>. Within 3 % (design
    /// 1036).
    #[test]
    #[ignore = "waits for the coxswain's JLC figure"]
    fn jlcs_calculator_agrees_within_three_percent() {
        let jlc_ohms: f64 = f64::NAN; // <the figure>
        let (_, z) = Geometry::Microstrip {
            h: 210_400.0,
            t: 35_000.0,
            er: 4.4,
        }
        .single(200_000.0);
        assert!(
            (z - jlc_ohms).abs() <= jlc_ohms * 0.03,
            "{z} against JLC's {jlc_ohms}"
        );
    }
}
