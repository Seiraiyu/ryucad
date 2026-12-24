//! Transmission-line impedance by closed-form models (design 1036,
//! ryueda 8.C), each written from its paper and cited where it is used.
//! Plain numbers in, plain numbers out: lengths in any one unit, εr
//! unitless, ohms. Every transcendental function is `ryu_math`'s and the
//! order of operations is fixed, so a result has the same bits on every
//! platform. An outer layer under a solder mask is [`coated_microstrip`]
//! (#1246). Impedances are the static, lossless line's; losses enter
//! through [`Geometry::rlgc`] and [`Geometry::pair_rlgc`] (ryueda 12.D),
//! the line's per-metre R, L, G and C at a frequency.
//!
//! The models' stated accuracy over their published ranges is about 1 %
//! to 3 % ([`Model::accuracy`]); outside a range nothing is extrapolated
//! silently ([`Model::range`], [`Geometry::in_range`]).

use ryu_math::{atan2, cos, exp, ln, pow, sin, sqrt};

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

/// A solder mask over an outer layer: its thickness over the bare
/// dielectric beside a track (`c`, in the strip's unit) and its εr.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mask {
    pub c: f64,
    pub er: f64,
}

/// Wan and Hoorfar's share of a strip's field in a cover reaching
/// `h2n` = (h + c)/h, for normalised width `u`: "Improved design
/// equations for multilayer microstrip lines", IEEE MGWL 10(6), 2000,
/// eqs. (2), (4), (5) and (12), after Svačina's conformal mapping
/// ("Analysis of multilayer microstrip lines by a conformal mapping
/// method", IEEE MTT-40(4), 1992). Their wide-strip form at every width:
/// the narrow-strip form (eqs. (6), (8), (13)) jumps at u = 1, which would
/// make Z0 non-monotone in width (ryueda 8.D). The equations were read
/// through KiCad's transmission-line calculator's documentation, which
/// quotes these numbers; no code was copied (question 1463).
fn cover_q2(u: f64, h2n: f64) -> f64 {
    let wb = u + 2.0 / PI * ln(17.08 * (u / 2.0 + 0.92));
    let q1 = 1.0 - ln(PI * wb - 1.0) / (2.0 * wb);
    let v = 2.0 / PI * atan2(2.0 * PI / (PI * wb - 4.0) * (h2n - 1.0), 1.0);
    let (s, c) = (sin(PI * v / 2.0), cos(PI * v / 2.0));
    1.0 - q1 - (1.0 - v) / (2.0 * wb) * ln(2.0 * wb * c / (2.0 * h2n - 1.0 + v) + s)
}

/// The share of the field a cover `c` thick moves from air into the mask:
/// q₂(h̄₂) − q₂(1), exactly 0 when `c` is.
fn cover_dq(w: f64, h: f64, c: f64) -> f64 {
    if c <= 0.0 {
        return 0.0;
    }
    let u = w / h;
    cover_q2(u, (h + c) / h) - cover_q2(u, 1.0)
}

/// A microstrip under a solder mask (#1246): Hammerstad and Jensen's line
/// (as [`microstrip`]) with the cover's share of the field, [`cover_dq`],
/// taken from air into the mask, εeff + Δq·(εr,mask − 1), the linear sum
/// of Bahl and Stuchly ("Analysis of a Microstrip Covered with a Lossy
/// Dielectric", IEEE MTT-28(2), 1980, eq. (22)); Z0 scales by
/// √(εeff/εeff,coated). The mask is a plane `mask.c` thick over the
/// dielectric: its thickness over the strip isn't modelled. Within about
/// 2 % of JLC's field-solved figures (#1246). An approximation, stated.
pub fn coated_microstrip(w: f64, h: f64, t: f64, er: f64, mask: Mask) -> Line {
    let bare = microstrip(w, h, t, er);
    let dq = cover_dq(w, h, mask.c);
    if dq == 0.0 {
        return bare;
    }
    let eeff = bare.eeff + dq * (mask.er - 1.0);
    Line {
        z0: bare.z0 * sqrt(bare.eeff / eeff),
        eeff,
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

/// Two microstrips under a solder mask: [`coupled_microstrip`]'s modes,
/// each mode's εeff raised by the single strip's cover share as
/// [`coated_microstrip`] raises one line's, and its impedance scaled by
/// √(εeff/εeff,coated). The mask between the strips is taken as the
/// single line's: an approximation, stated.
pub fn coupled_coated_microstrip(w: f64, s: f64, h: f64, t: f64, er: f64, mask: Mask) -> Coupled {
    let bare = coupled_microstrip(w, s, h, t, er);
    let dq = cover_dq(w, h, mask.c);
    if dq == 0.0 {
        return bare;
    }
    let add = dq * (mask.er - 1.0);
    let (ee, eo) = (bare.eeff_even + add, bare.eeff_odd + add);
    Coupled {
        even: bare.even * sqrt(bare.eeff_even / ee),
        odd: bare.odd * sqrt(bare.eeff_odd / eo),
        eeff_even: ee,
        eeff_odd: eo,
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
    CoatedMicrostrip,
    CoupledCoatedMicrostrip,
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
            Model::CoatedMicrostrip => "coated-microstrip",
            Model::CoupledCoatedMicrostrip => "coupled-coated-microstrip",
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
            Model::CoatedMicrostrip => {
                "Hammerstad and Jensen (1980) under a cover by Wan and Hoorfar (2000) after Svačina (1992), Bahl and Stuchly's sum (1980)"
            }
            Model::CoupledCoatedMicrostrip => {
                "Kirschning and Jansen (1984) with the single line's cover (Wan and Hoorfar 2000)"
            }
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
            Model::CoatedMicrostrip => "0.1 <= w/h <= 20, t/h <= 0.2, c/h <= 0.5, 1 <= er <= 128",
            Model::CoupledCoatedMicrostrip => {
                "0.1 <= w/h <= 10, 0.1 <= s/h <= 10, t/h <= 0.2, c/h <= 0.5, 1 <= er <= 18"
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
            Model::CoatedMicrostrip => "about 2 % against JLC's field solver (#1246)",
            Model::CoupledCoatedMicrostrip => "about 3 % (the cover's share from the single line)",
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
    Microstrip {
        h: f64,
        t: f64,
        er: f64,
    },
    /// An outer layer under a solder mask (ryueda 8.D, #1246).
    CoatedMicrostrip {
        h: f64,
        t: f64,
        er: f64,
        mask: Mask,
    },
    Stripline {
        h1: f64,
        h2: f64,
        t: f64,
        er: f64,
    },
}

impl Geometry {
    /// A single line of width `w`: its model and impedance.
    pub fn single(&self, w: f64) -> (Model, f64) {
        let (m, l) = self.single_line(w);
        (m, l.z0)
    }

    /// A single line of width `w`: its model and line, its effective
    /// permittivity beside its impedance (ryueda 16.F's delays).
    pub fn single_line(&self, w: f64) -> (Model, Line) {
        match *self {
            Geometry::Microstrip { h, t, er } => (Model::Microstrip, microstrip(w, h, t, er)),
            Geometry::CoatedMicrostrip { h, t, er, mask } => (
                Model::CoatedMicrostrip,
                coated_microstrip(w, h, t, er, mask),
            ),
            Geometry::Stripline { h1, h2, t, er } if h1 == h2 => {
                (Model::Stripline, stripline(w, h1 + h2 + t, t, er))
            }
            Geometry::Stripline { h1, h2, t, er } => {
                (Model::OffsetStripline, offset_stripline(w, h1, h2, t, er))
            }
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
            Geometry::CoatedMicrostrip { h, t, er, mask } => (
                Model::CoupledCoatedMicrostrip,
                coupled_coated_microstrip(w, s, h, t, er, mask).diff(),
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
            Geometry::Microstrip { h, t, er } | Geometry::CoatedMicrostrip { h, t, er, .. } => {
                let cover = match *self {
                    Geometry::CoatedMicrostrip { mask, .. } => mask.c / h <= 0.5,
                    _ => true,
                };
                let (u, th) = (w / h, t / h);
                cover
                    && match s {
                        None => {
                            (0.1..=20.0).contains(&u) && th <= 0.2 && (1.0..=128.0).contains(&er)
                        }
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

/// The magnetic constant, H/m (CODATA 2018).
pub const MU0: f64 = 1.256_637_062_12e-6;
/// The speed of light, m/s.
pub const C0: f64 = 299_792_458.0;
/// Annealed copper's conductivity, S/m (IACS 100 %).
pub const COPPER_SIGMA: f64 = 5.8e7;
/// The Djordjevic-Sarkar model's corner frequencies, rad/s: 10⁴ and
/// 10¹² (their paper's choice; the band of interest lies between).
pub const DS_M1: f64 = 4.0;
pub const DS_M2: f64 = 12.0;

/// What a line loses: the conductor's conductivity (S/m) and RMS
/// roughness (m), the dielectric's loss tangent, and the frequency its εr
/// and loss tangent were measured at, when the stackup gives it (then
/// the Djordjevic-Sarkar wideband model; else εr and the loss tangent
/// are held constant over frequency).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loss {
    pub sigma: f64,
    pub rough_rms: f64,
    pub tan_d: f64,
    pub at_hz: Option<f64>,
}

impl Loss {
    /// Smooth copper and a lossless dielectric.
    pub const NONE: Loss = Loss {
        sigma: f64::INFINITY,
        rough_rms: 0.0,
        tan_d: 0.0,
        at_hz: None,
    };
}

/// A line's distributed parameters at a frequency, per metre: series
/// resistance `r` and internal reactance `x` (ohms; the skin effect's
/// surface impedance makes them equal above the DC floor), external
/// inductance `l` (H), shunt conductance `g` (S) and capacitance `c` (F).
/// The series impedance is `r + j(x + ωl)`, the shunt admittance
/// `g + jωc`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rlgc {
    pub r: f64,
    pub x: f64,
    pub l: f64,
    pub g: f64,
    pub c: f64,
}

/// The skin depth, m: `δ = 1/√(π·f·μ0·σ)`.
pub fn skin_depth(f: f64, sigma: f64) -> f64 {
    1.0 / sqrt(PI * f * MU0 * sigma)
}

/// The surface resistance, ohms: `Rs = √(π·f·μ0/σ)`.
pub fn surface_resistance(f: f64, sigma: f64) -> f64 {
    sqrt(PI * f * MU0 / sigma)
}

/// Hammerstad and Jensen (1980), eq. (24)'s roughness factor: the
/// conductor loss of copper with RMS roughness `rms`, over smooth
/// copper's, at skin depth `delta`: `1 + (2/π)·atan(1.4·(Δ/δ)²)`. It
/// tends to 2 as the roughness passes the skin depth.
pub fn hammerstad_roughness(rms: f64, delta: f64) -> f64 {
    let q = rms / delta;
    1.0 + 2.0 / PI * atan2(1.4 * q * q, 1.0)
}

/// Djordjevic, Biljić, Likar-Smiljanić and Sarkar, "Wideband
/// Frequency-Domain Characterization of FR-4 and Time-Domain Causality",
/// IEEE Trans. EMC 43(4), 2001, eq. (8): a dielectric measured at `at_hz`
/// as `er` with loss tangent `tan_d` is
/// `ε(ω) = ε∞ + Δε/((m2 − m1)·ln 10) · ln((ω2 + jω)/(ω1 + jω))`, `Δε` and
/// `ε∞` fitted to the measurement. Its εr and loss tangent at `f`.
pub fn djordjevic_sarkar(er: f64, tan_d: f64, at_hz: f64, f: f64) -> (f64, f64) {
    if tan_d == 0.0 {
        return (er, 0.0);
    }
    let (w1, w2) = (pow(10.0, DS_M1), pow(10.0, DS_M2));
    let k = 1.0 / ((DS_M2 - DS_M1) * core::f64::consts::LN_10);
    // ln((w2 + jw)/(w1 + jw)) = ln|…| + j·(atan(w/w2) − atan(w/w1)).
    let log = |w: f64| {
        let re = 0.5 * ln((w2 * w2 + w * w) / (w1 * w1 + w * w));
        let im = atan2(w, w2) - atan2(w, w1);
        (re * k, im * k)
    };
    let (lr, li) = log(2.0 * PI * at_hz);
    // ε = er·(1 − j·tanδ) at the measurement: −er·tanδ = Δε·li.
    let de = -er * tan_d / li;
    let einf = er - de * lr;
    let (r, i) = log(2.0 * PI * f);
    let re = einf + de * r;
    (re, -de * i / re)
}

impl Geometry {
    /// The same geometry with every length times `k` (nanometres to
    /// metres is `1e-9`).
    pub fn scaled(&self, k: f64) -> Geometry {
        match *self {
            Geometry::Microstrip { h, t, er } => Geometry::Microstrip {
                h: h * k,
                t: t * k,
                er,
            },
            Geometry::CoatedMicrostrip { h, t, er, mask } => Geometry::CoatedMicrostrip {
                h: h * k,
                t: t * k,
                er,
                mask: Mask {
                    c: mask.c * k,
                    er: mask.er,
                },
            },
            Geometry::Stripline { h1, h2, t, er } => Geometry::Stripline {
                h1: h1 * k,
                h2: h2 * k,
                t: t * k,
                er,
            },
        }
    }

    fn er(&self) -> f64 {
        match *self {
            Geometry::Microstrip { er, .. }
            | Geometry::CoatedMicrostrip { er, .. }
            | Geometry::Stripline { er, .. } => er,
        }
    }

    fn t(&self) -> f64 {
        match *self {
            Geometry::Microstrip { t, .. }
            | Geometry::CoatedMicrostrip { t, .. }
            | Geometry::Stripline { t, .. } => t,
        }
    }

    /// The geometry with the dielectric's εr replaced (the mask's too
    /// when `air`).
    fn with_er(&self, er: f64, air: bool) -> Geometry {
        match *self {
            Geometry::Microstrip { h, t, .. } => Geometry::Microstrip { h, t, er },
            Geometry::CoatedMicrostrip { h, t, mask, .. } => Geometry::CoatedMicrostrip {
                h,
                t,
                er,
                mask: Mask {
                    c: mask.c,
                    er: if air { 1.0 } else { mask.er },
                },
            },
            Geometry::Stripline { h1, h2, t, .. } => Geometry::Stripline { h1, h2, t, er },
        }
    }

    /// Every conductor wall receded by `n` (Wheeler's rule): the strip
    /// `2n` narrower and thinner, each dielectric `2n` thicker (the strip's
    /// face and the plane's both recede). The width is the caller's.
    fn receded(&self, n: f64) -> Geometry {
        match *self {
            Geometry::Microstrip { h, t, er } => Geometry::Microstrip {
                h: h + 2.0 * n,
                t: t - 2.0 * n,
                er,
            },
            Geometry::CoatedMicrostrip { h, t, er, mask } => Geometry::CoatedMicrostrip {
                h: h + 2.0 * n,
                t: t - 2.0 * n,
                er,
                mask,
            },
            Geometry::Stripline { h1, h2, t, er } => Geometry::Stripline {
                h1: h1 + 2.0 * n,
                h2: h2 + 2.0 * n,
                t: t - 2.0 * n,
                er,
            },
        }
    }

    /// A single line of width `w`: its impedance and effective εr.
    pub fn line(&self, w: f64) -> Line {
        match *self {
            Geometry::Microstrip { h, t, er } => microstrip(w, h, t, er),
            Geometry::CoatedMicrostrip { h, t, er, mask } => coated_microstrip(w, h, t, er, mask),
            Geometry::Stripline { h1, h2, t, er } if h1 == h2 => stripline(w, h1 + h2 + t, t, er),
            Geometry::Stripline { h1, h2, t, er } => offset_stripline(w, h1, h2, t, er),
        }
    }

    /// A pair of width `w`, `s` apart: its modes.
    pub fn coupled(&self, w: f64, s: f64) -> Coupled {
        match *self {
            Geometry::Microstrip { h, t, er } => coupled_microstrip(w, s, h, t, er),
            Geometry::CoatedMicrostrip { h, t, er, mask } => {
                coupled_coated_microstrip(w, s, h, t, er, mask)
            }
            Geometry::Stripline { h1, h2, t, er } if h1 == h2 => {
                coupled_stripline(w, s, h1 + h2 + t, t, er)
            }
            Geometry::Stripline { h1, h2, t, er } => offset_coupled_stripline(w, s, h1, h2, t, er),
        }
    }

    /// A single line's distributed parameters at `f`, the geometry and
    /// `w` in metres.
    ///
    /// - L and C from the lossless line at the frequency's εr:
    ///   `l = Z0·√εeff/c0`, `c = √εeff/(c0·Z0)`.
    /// - Conductor loss by Wheeler's incremental inductance rule
    ///   (Wheeler, "Formulas for the Skin Effect", Proc. IRE 30, 1942):
    ///   `R = (Rs/η0)·∂Z0,air/∂n`, the derivative of the air line's
    ///   impedance as every wall recedes by `n`, taken as a central
    ///   difference at `n = t/1000`; times Hammerstad's roughness factor.
    ///   The internal reactance equals it. Below the frequency where it
    ///   falls under the strip's DC resistance `1/(σ·w·t)`, the DC
    ///   resistance holds (`r = √(Rdc² + Rac²)`).
    /// - Dielectric loss through the filling factor (Pozar, Microwave
    ///   Engineering, 4th ed., eq. 3.199's ratio):
    ///   `g = ω·c·tanδ·εr(εeff − 1)/(εeff(εr − 1))`, which is `ω·c·tanδ`
    ///   for a stripline.
    pub fn rlgc(&self, w: f64, loss: &Loss, f: f64) -> Rlgc {
        let (er, tan_d) = match loss.at_hz {
            Some(at) if f > 0.0 => djordjevic_sarkar(self.er(), loss.tan_d, at, f),
            Some(at) => djordjevic_sarkar(self.er(), loss.tan_d, at, 1.0),
            None => (self.er(), loss.tan_d),
        };
        let g = self.with_er(er, false);
        let line = g.line(w);
        let se = sqrt(line.eeff);
        let air = |geo: &Geometry, w: f64| geo.with_er(1.0, true).line(w).z0;
        let r = self.conductor_r(w, loss, f, |geo, w| air(geo, w));
        let c = se / (C0 * line.z0);
        let fill = if er > 1.0 {
            er * (line.eeff - 1.0) / (line.eeff * (er - 1.0))
        } else {
            1.0
        };
        Rlgc {
            r: r.0,
            x: r.1,
            l: line.z0 * se / C0,
            g: 2.0 * PI * f * c * tan_d * fill,
            c,
        }
    }

    /// A pair's distributed parameters at `f` for its even and odd modes,
    /// as [`Geometry::rlgc`] gives a single line's: each mode's L and C
    /// from its impedance and εeff, its conductor loss by Wheeler's rule
    /// on its air impedance (the gap widening by `2n` as the walls
    /// recede), its dielectric loss through its own filling factor.
    pub fn pair_rlgc(&self, w: f64, s: f64, loss: &Loss, f: f64) -> (Rlgc, Rlgc) {
        let (er, tan_d) = match loss.at_hz {
            Some(at) => djordjevic_sarkar(self.er(), loss.tan_d, at, f.max(1.0)),
            None => (self.er(), loss.tan_d),
        };
        let geo = self.with_er(er, false);
        let modes = geo.coupled(w, s);
        let mode = |z: f64, ee: f64, odd: bool| {
            let se = sqrt(ee);
            let c = se / (C0 * z);
            let fill = if er > 1.0 {
                er * (ee - 1.0) / (ee * (er - 1.0))
            } else {
                1.0
            };
            let r = self.conductor_r(w, loss, f, |g, wn| {
                // The gap grows as the strips narrow: s + (w − wn).
                let a = g.with_er(1.0, true).coupled(wn, s + (w - wn));
                if odd { a.odd } else { a.even }
            });
            Rlgc {
                r: r.0,
                x: r.1,
                l: z * se / C0,
                g: 2.0 * PI * f * c * tan_d * fill,
                c,
            }
        };
        (
            mode(modes.even, modes.eeff_even, false),
            mode(modes.odd, modes.eeff_odd, true),
        )
    }

    /// Wheeler's rule's resistance and internal reactance per metre, with
    /// the roughness factor and the DC floor.
    fn conductor_r(
        &self,
        w: f64,
        loss: &Loss,
        f: f64,
        z_air: impl Fn(&Geometry, f64) -> f64,
    ) -> (f64, f64) {
        if !loss.sigma.is_finite() {
            return (0.0, 0.0);
        }
        let t = self.t();
        let rdc = 1.0 / (loss.sigma * w * t);
        if f <= 0.0 {
            return (rdc, 0.0);
        }
        let n = t / 1000.0;
        let dz = (z_air(&self.receded(n), w - 2.0 * n) - z_air(&self.receded(-n), w + 2.0 * n))
            / (2.0 * n);
        let delta = skin_depth(f, loss.sigma);
        let rac = surface_resistance(f, loss.sigma) / ETA0
            * dz
            * hammerstad_roughness(loss.rough_rms, delta);
        (sqrt(rdc * rdc + rac * rac), rac)
    }
}

#[cfg(test)]
mod tests {
    /// ryueda 16.F: each geometry's line is its model's, its impedance
    /// what `single` gives.
    #[test]
    fn single_line_eeff_matches_the_models() {
        use super::*;
        let mask = Mask {
            c: 20_000.0,
            er: 3.8,
        };
        let cases = [
            (
                Geometry::Microstrip {
                    h: 200_000.0,
                    t: 35_000.0,
                    er: 4.3,
                },
                microstrip(300_000.0, 200_000.0, 35_000.0, 4.3),
            ),
            (
                Geometry::CoatedMicrostrip {
                    h: 200_000.0,
                    t: 35_000.0,
                    er: 4.3,
                    mask,
                },
                coated_microstrip(300_000.0, 200_000.0, 35_000.0, 4.3, mask),
            ),
            (
                Geometry::Stripline {
                    h1: 200_000.0,
                    h2: 200_000.0,
                    t: 17_500.0,
                    er: 4.3,
                },
                stripline(300_000.0, 417_500.0, 17_500.0, 4.3),
            ),
            (
                Geometry::Stripline {
                    h1: 200_000.0,
                    h2: 1_000_000.0,
                    t: 17_500.0,
                    er: 4.3,
                },
                offset_stripline(300_000.0, 200_000.0, 1_000_000.0, 17_500.0, 4.3),
            ),
        ];
        for (g, want) in cases {
            let (m, l) = g.single_line(300_000.0);
            assert_eq!(l, want, "{m:?}");
            assert_eq!(g.single(300_000.0), (m, want.z0));
            assert!(l.eeff >= 1.0 && l.eeff <= 4.3 + 1e-12, "{m:?}: {}", l.eeff);
        }
    }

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

    /// JLC's impedance calculator (https://jlcpcb.com/pcb-impedance-calculator,
    /// read 2026-11-30 18:49-18:56 UTC, #1246): JLC04161H-7628, L1 over L2,
    /// 1 oz, single-ended, non-coplanar, model W2_CoatedMicrostrip1B (mask
    /// 1 mil over the dielectric and 0.6 mil over the trace, εr 3.8; H1
    /// 8.2835 mil, Er1 4.3, T1 1.6 mil; a trapezoid, W2 = W1 - 0.5 mil). It
    /// solves a width from a target: 50 Ω gave W1 0.3586 mm (49.836 Ω),
    /// 65 Ω 0.2032 mm (65.005 Ω), 66 Ω 0.1946 mm (66.171 Ω). Ours on JLC's
    /// inputs at the trapezoid's mean width, under the 1 mil cover, within
    /// 3 % (design 1036): +1.70 %, +2.12 %, +2.14 % when written.
    #[test]
    fn jlcs_calculator_agrees_within_three_percent() {
        const MIL: f64 = 25_400.0;
        let g = Geometry::CoatedMicrostrip {
            h: 8.2835 * MIL,
            t: 1.6 * MIL,
            er: 4.3,
            mask: Mask { c: MIL, er: 3.8 },
        };
        for (w1_mm, jlc_ohms) in [(0.3586, 49.836), (0.2032, 65.005), (0.1946, 66.171)] {
            let w = w1_mm * 1e6 - 0.25 * MIL;
            let (m, z) = g.single(w);
            assert_eq!(m, Model::CoatedMicrostrip);
            assert!(
                (z - jlc_ohms).abs() <= jlc_ohms * 0.03,
                "{w} nm: {z} against JLC's {jlc_ohms}"
            );
        }
    }

    /// The formula's own values (Python transcription, 2026-11-30, the
    /// plan of ryueda 8.D): JLC's inputs at the mean widths above, and
    /// jlc-4l's top at 200 µm under jlc-4l's mask.
    #[test]
    fn coated_microstrip_values() {
        const MIL: f64 = 25_400.0;
        let jlc = Mask { c: MIL, er: 3.8 };
        near(
            coated_microstrip(352_370.0, 210_400.0, 40_640.0, 4.3, jlc).z0,
            50.68511,
            1e-5,
        );
        near(
            coated_microstrip(196_850.0, 210_400.0, 40_640.0, 4.3, jlc).z0,
            66.38618,
            1e-5,
        );
        near(
            coated_microstrip(188_250.0, 210_400.0, 40_640.0, 4.3, jlc).z0,
            67.58463,
            1e-5,
        );
        let top = coated_microstrip(200_000.0, 210_400.0, 35_000.0, 4.4, jlc);
        near(top.z0, 65.88923, 1e-5);
        near(top.eeff, 3.182133, 1e-5);
    }

    /// No cover is the uncoated line, bit for bit; a cover lowers Z0 and
    /// raises εeff, more on a narrow strip than a wide one.
    #[test]
    fn a_cover_lowers_the_impedance_and_none_changes_nothing() {
        let none = Mask { c: 0.0, er: 3.8 };
        for w in [50_000.0, 200_000.0, 800_000.0] {
            assert_eq!(
                coated_microstrip(w, 210_400.0, 35_000.0, 4.4, none),
                microstrip(w, 210_400.0, 35_000.0, 4.4)
            );
        }
        let mask = Mask {
            c: 25_400.0,
            er: 3.8,
        };
        let drop = |w: f64| {
            let bare = microstrip(w, 210_400.0, 35_000.0, 4.4);
            let coated = coated_microstrip(w, 210_400.0, 35_000.0, 4.4, mask);
            assert!(coated.eeff > bare.eeff, "{w}");
            1.0 - coated.z0 / bare.z0
        };
        let (narrow, wide) = (drop(100_000.0), drop(800_000.0));
        assert!(narrow > wide && wide > 0.0, "{narrow} > {wide} > 0");
    }

    /// Z0 falls as the strip widens across the model's whole range, so a
    /// solve's bisection has one crossing (the narrow-strip form of Wan and
    /// Hoorfar jumps at w/h = 1 and was left out for this).
    #[test]
    fn the_coated_line_falls_monotonically_with_width() {
        let mask = Mask {
            c: 25_400.0,
            er: 3.8,
        };
        let mut prev = f64::INFINITY;
        for i in 0..=2_000 {
            let w = 21_040.0 + i as f64 * 2_083.0; // w/h from 0.1 to about 20
            let z = coated_microstrip(w, 210_400.0, 35_000.0, 4.4, mask).z0;
            assert!(z < prev, "at {w}: {z} after {prev}");
            prev = z;
        }
    }

    /// A pair under the mask: each mode's εeff gains the single line's
    /// cover share, so both modes and the differential impedance fall, and
    /// no cover changes nothing.
    #[test]
    fn a_coated_pair_is_lower_and_no_cover_is_the_bare_pair() {
        let bare = coupled_microstrip(200_000.0, 150_000.0, 210_400.0, 35_000.0, 4.4);
        let none = coupled_coated_microstrip(
            200_000.0,
            150_000.0,
            210_400.0,
            35_000.0,
            4.4,
            Mask { c: 0.0, er: 3.8 },
        );
        assert_eq!(none, bare);
        let mask = Mask {
            c: 25_400.0,
            er: 3.8,
        };
        let c = coupled_coated_microstrip(200_000.0, 150_000.0, 210_400.0, 35_000.0, 4.4, mask);
        assert!(c.odd < bare.odd && c.even < bare.even, "{c:?} {bare:?}");
        assert!(c.eeff_odd > bare.eeff_odd && c.eeff_even > bare.eeff_even);
        let g = Geometry::CoatedMicrostrip {
            h: 210_400.0,
            t: 35_000.0,
            er: 4.4,
            mask,
        };
        let (m, d) = g.diff(200_000.0, 150_000.0);
        assert_eq!(m, Model::CoupledCoatedMicrostrip);
        assert_eq!(d, c.diff());
    }
}
