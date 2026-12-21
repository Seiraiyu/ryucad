//! The engine's core (ryueda 12.B): unknowns, the load contexts devices
//! stamp through, numerical integration, the truncation-error estimate,
//! options, caps and the `Device` trait. The shape is SPICE3's: each
//! Newton iteration every device stamps its linearised companion (a
//! Jacobian entry and the right-hand side that makes the solve give the
//! next iterate) into one matrix, and keeps whatever it must remember
//! (charges, junction voltages for limiting, small-signal values for AC)
//! in the state vector, never in itself.
//!
//! Every device stamps the same entries on every call, adding `0.0`
//! where a value vanishes: the matrix's pattern is found once, by a
//! load in pattern mode, and never changes.

use crate::circuit::Node;
use crate::matrix::{Pattern, Sparse};
use std::sync::atomic::{AtomicBool, Ordering};

/// An unknown's index: 0 is ground (never solved, always 0), 1..=n the
/// nodes as `circuit::Node` numbers them, then the branch currents.
pub type Var = usize;

/// Ground.
pub const GROUND: Var = 0;

/// A complex number, for AC. Arithmetic only: no transcendental is
/// needed but `abs`, through `ryu_math::hypot`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

impl C64 {
    pub const ZERO: C64 = C64 { re: 0.0, im: 0.0 };

    pub fn new(re: f64, im: f64) -> C64 {
        C64 { re, im }
    }

    pub fn real(re: f64) -> C64 {
        C64 { re, im: 0.0 }
    }

    /// `j·im`.
    pub fn imag(im: f64) -> C64 {
        C64 { re: 0.0, im }
    }

    pub fn abs(self) -> f64 {
        ryu_math::hypot(self.re, self.im)
    }

    /// The phase in degrees, `(-180, 180]`.
    pub fn phase_deg(self) -> f64 {
        ryu_math::atan2(self.im, self.re) * 180.0 / std::f64::consts::PI
    }

    /// From a magnitude and a phase in degrees.
    pub fn polar_deg(mag: f64, deg: f64) -> C64 {
        let (s, c) = ryu_math::sin_cos(deg * std::f64::consts::PI / 180.0);
        C64::new(mag * c, mag * s)
    }
}

impl std::ops::Add for C64 {
    type Output = C64;
    fn add(self, o: C64) -> C64 {
        C64::new(self.re + o.re, self.im + o.im)
    }
}

impl std::ops::Sub for C64 {
    type Output = C64;
    fn sub(self, o: C64) -> C64 {
        C64::new(self.re - o.re, self.im - o.im)
    }
}

impl std::ops::Mul for C64 {
    type Output = C64;
    fn mul(self, o: C64) -> C64 {
        C64::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}

impl std::ops::Div for C64 {
    type Output = C64;
    /// Smith's algorithm, so a large or small divisor doesn't overflow.
    fn div(self, o: C64) -> C64 {
        if o.re.abs() >= o.im.abs() {
            let r = o.im / o.re;
            let d = o.re + o.im * r;
            C64::new((self.re + self.im * r) / d, (self.im - self.re * r) / d)
        } else {
            let r = o.re / o.im;
            let d = o.re * r + o.im;
            C64::new((self.re * r + self.im) / d, (self.im * r - self.re) / d)
        }
    }
}

impl std::ops::Neg for C64 {
    type Output = C64;
    fn neg(self) -> C64 {
        C64::new(-self.re, -self.im)
    }
}

/// Transient integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Trapezoidal,
    Gear,
}

/// Tolerances and choices: SPICE3's names and defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub reltol: f64,
    /// Current tolerance, A.
    pub abstol: f64,
    /// Voltage tolerance, V.
    pub vntol: f64,
    /// Charge tolerance, C.
    pub chgtol: f64,
    pub trtol: f64,
    /// The conductance put across every junction, S.
    pub gmin: f64,
    /// Newton iterations for an operating point (`itl1`).
    pub itl1: usize,
    /// For a DC sweep point (`itl2`).
    pub itl2: usize,
    /// For a time point (`itl4`).
    pub itl4: usize,
    pub method: Method,
    /// 1 or 2.
    pub maxord: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            reltol: 1e-3,
            abstol: 1e-12,
            vntol: 1e-6,
            chgtol: 1e-14,
            trtol: 7.0,
            gmin: 1e-12,
            itl1: 100,
            itl2: 50,
            itl4: 10,
            method: Method::Trapezoidal,
            maxord: 2,
        }
    }
}

/// Caps on a run's work: passing one is `Error::CapExceeded` naming it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Accepted and rejected time points together.
    pub time_points: u64,
    pub freq_points: u64,
    pub sweep_points: u64,
    /// Flat elements in a circuit.
    pub elements: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            time_points: 1_000_000,
            freq_points: 100_001,
            sweep_points: 100_001,
            elements: 1_000_000,
        }
    }
}

/// What a run may do: its caps and the caller's cancel flag.
#[derive(Clone, Copy, Debug, Default)]
pub struct Work<'a> {
    pub limits: Limits,
    pub cancel: Option<&'a AtomicBool>,
}

impl Work<'_> {
    /// `Err(Cancelled)` once the flag is set.
    pub fn poll(&self) -> Result<(), crate::Error> {
        match self.cancel {
            Some(c) if c.load(Ordering::Relaxed) => Err(crate::Error::Cancelled),
            _ => Ok(()),
        }
    }
}

/// What the run is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// An operating point or a DC sweep point: capacitors open,
    /// inductors shorts, sources at their DC values.
    Dc,
    /// The operating point a transient starts from: as `Dc`, but sources
    /// at their value at time 0.
    TranOp,
    /// A time point.
    Tran,
}

/// SPICE3's initialisation modes, in Newton's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Init {
    /// The first iteration: junctions start at their critical or
    /// initial voltages (`off` ones at 0) rather than the iterate.
    Junction,
    /// Iterations until the first converges: `off` devices held off.
    Fix,
    /// Normal iterations.
    Float,
}

/// Where stamps go: the pattern, when it is being found, or the values.
pub(crate) enum Sink<'a, T> {
    Pattern(&'a mut Pattern),
    Values(&'a mut Sparse<T>, &'a mut [T]),
}

impl<T: crate::matrix::Scalar> Sink<'_, T> {
    fn add(&mut self, r: Var, c: Var, v: T) {
        if r == GROUND || c == GROUND {
            return;
        }
        match self {
            Sink::Pattern(p) => p.insert(r - 1, c - 1),
            Sink::Values(m, _) => m.add(r - 1, c - 1, v),
        }
    }

    fn rhs(&mut self, r: Var, v: T) {
        if r == GROUND {
            return;
        }
        if let Sink::Values(_, b) = self {
            b[r - 1] = b[r - 1] + v;
        }
    }
}

/// The integration coefficients of the present step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Integration {
    /// `dq/dt ≈ ag[0]·q0 + …` as the method writes it.
    pub ag: [f64; 3],
    /// 1 or 2.
    pub order: usize,
    pub trapezoidal: bool,
}

impl Integration {
    /// The coefficients for step `h`, the step before `h1` (Gear's).
    pub fn new(method: Method, order: usize, h: f64, h1: f64) -> Integration {
        match (method, order) {
            (_, 1) => Integration {
                ag: [1.0 / h, -1.0 / h, 0.0],
                order: 1,
                trapezoidal: false,
            },
            (Method::Trapezoidal, _) => Integration {
                ag: [2.0 / h, 1.0, 0.0],
                order: 2,
                trapezoidal: true,
            },
            (Method::Gear, _) => Integration {
                ag: [
                    (2.0 * h + h1) / (h * (h + h1)),
                    -(h + h1) / (h * h1),
                    h / (h1 * (h + h1)),
                ],
                order: 2,
                trapezoidal: false,
            },
        }
    }
}

/// A Newton iteration's context for `Device::load`.
pub struct Load<'a> {
    pub(crate) sink: Sink<'a, f64>,
    /// The present iterate, by `Var` (`x[0]` is 0).
    pub x: &'a [f64],
    /// This iteration's states, written by the devices.
    pub state0: &'a mut [f64],
    /// The states of the last three accepted time points (in `Dc` and
    /// `TranOp`, all equal to the starting state).
    pub state1: &'a [f64],
    pub state2: &'a [f64],
    pub mode: Mode,
    pub init: Init,
    /// The time being solved for (0 outside a transient).
    pub time: f64,
    /// The transient's step and stop, for sources' defaults (0 outside
    /// a transient).
    pub tstep: f64,
    pub tstop: f64,
    pub integration: Integration,
    pub gmin: f64,
    /// Source stepping's factor, 1 normally: every independent source
    /// multiplies its value by it.
    pub src_factor: f64,
    /// The circuit's temperature, kelvin.
    pub temp: f64,
    pub(crate) unconverged: Option<String>,
}

impl Load<'_> {
    pub fn add(&mut self, r: Var, c: Var, v: f64) {
        self.sink.add(r, c, v);
    }

    pub fn rhs(&mut self, r: Var, v: f64) {
        self.sink.rhs(r, v);
    }

    /// A conductance `g` between `a` and `b`.
    pub fn conductance(&mut self, a: Var, b: Var, g: f64) {
        self.add(a, a, g);
        self.add(b, b, g);
        self.add(a, b, -g);
        self.add(b, a, -g);
    }

    /// A current source of `i` amperes flowing out of `a`, through the
    /// device, into `b`.
    pub fn current(&mut self, a: Var, b: Var, i: f64) {
        self.rhs(a, -i);
        self.rhs(b, i);
    }

    /// A current `g·(v(cp) − v(cn))` flowing out of `a`, through the
    /// device, into `b`: the Jacobian part only.
    pub fn vccs(&mut self, a: Var, b: Var, cp: Var, cn: Var, g: f64) {
        self.add(a, cp, g);
        self.add(a, cn, -g);
        self.add(b, cp, -g);
        self.add(b, cn, g);
    }

    /// The iterate's value of `v`.
    pub fn v(&self, v: Var) -> f64 {
        self.x[v]
    }

    /// `v(a) − v(b)`.
    pub fn vd(&self, a: Node, b: Node) -> f64 {
        self.x[a] - self.x[b]
    }

    /// Marks this iteration unconverged because of `device` (limiting
    /// changed a junction voltage, or a switch changed state).
    pub fn unconverged(&mut self, device: &str) {
        if self.unconverged.is_none() {
            self.unconverged = Some(device.to_owned());
        }
    }

    /// Integrates the charge in `state0[q]` (its current goes to
    /// `state0[q + 1]`) with capacitance `cap`: the companion's
    /// conductance and current, `i = geq·v + ceq`. Only in `Tran`.
    pub fn integrate(&mut self, q: usize, cap: f64) -> (f64, f64) {
        let ig = self.integration;
        let q0 = self.state0[q];
        let ccap = if ig.order == 1 {
            ig.ag[0] * q0 + ig.ag[1] * self.state1[q]
        } else if ig.trapezoidal {
            -self.state1[q + 1] * ig.ag[1] + ig.ag[0] * (q0 - self.state1[q])
        } else {
            ig.ag[0] * q0 + ig.ag[1] * self.state1[q] + ig.ag[2] * self.state2[q]
        };
        self.state0[q + 1] = ccap;
        let geq = ig.ag[0] * cap;
        (geq, ccap - ig.ag[0] * q0)
    }
}

/// An AC frequency point's context for `Device::ac_load`.
pub struct AcLoad<'a> {
    pub(crate) sink: Sink<'a, C64>,
    /// The operating point, by `Var`.
    pub x: &'a [f64],
    /// The operating point's states: devices read the small-signal
    /// values they stored there.
    pub state0: &'a [f64],
    /// 2πf.
    pub omega: f64,
}

impl AcLoad<'_> {
    pub fn add(&mut self, r: Var, c: Var, v: C64) {
        self.sink.add(r, c, v);
    }

    pub fn rhs(&mut self, r: Var, v: C64) {
        self.sink.rhs(r, v);
    }

    pub fn conductance(&mut self, a: Var, b: Var, y: C64) {
        self.add(a, a, y);
        self.add(b, b, y);
        self.add(a, b, -y);
        self.add(b, a, -y);
    }

    /// A conductance `g` and a capacitance `c` in parallel.
    pub fn admittance(&mut self, a: Var, b: Var, g: f64, c: f64) {
        self.conductance(a, b, C64::new(g, self.omega * c));
    }

    pub fn vccs(&mut self, a: Var, b: Var, cp: Var, cn: Var, y: C64) {
        self.add(a, cp, y);
        self.add(a, cn, -y);
        self.add(b, cp, -y);
        self.add(b, cn, y);
    }

    /// An AC current source, flowing out of `a` into `b`.
    pub fn current(&mut self, a: Var, b: Var, i: C64) {
        self.rhs(a, -i);
        self.rhs(b, i);
    }
}

/// What the truncation-error estimate reads: the accepted states and
/// steps.
pub struct Trunc<'a> {
    /// `states[0]` is the point just solved, `states[k]` k points back.
    pub states: [&'a [f64]; 4],
    /// `deltas[0]` the step just taken, `deltas[k]` k steps back.
    pub deltas: [f64; 4],
    pub integration: Integration,
    pub options: &'a Options,
}

impl Trunc<'_> {
    /// The largest step the local truncation error of the charge in
    /// `states[·][q]` (its current at `q + 1`) allows (SPICE3's
    /// `CKTterr`).
    pub fn terr(&self, q: usize) -> f64 {
        let o = self.options;
        let order = self.integration.order;
        let s = &self.states;
        let volttol = o.abstol + o.reltol * s[0][q + 1].abs().max(s[1][q + 1].abs());
        let chargetol = o.reltol * s[0][q].abs().max(s[1][q].abs()).max(o.chgtol) / self.deltas[0];
        let tol = volttol.max(chargetol);
        let mut diff = [0.0f64; 4];
        for (i, d) in diff.iter_mut().enumerate().take(order + 2) {
            *d = s[i][q];
        }
        let mut deltmp = [0.0f64; 4];
        deltmp[..=order].copy_from_slice(&self.deltas[..=order]);
        let mut j = order as isize;
        loop {
            for i in 0..=j as usize {
                diff[i] = (diff[i] - diff[i + 1]) / deltmp[i];
            }
            j -= 1;
            if j < 0 {
                break;
            }
            for i in 0..=j as usize {
                deltmp[i] = deltmp[i + 1] + self.deltas[i];
            }
        }
        let factor = match (self.integration.trapezoidal, order) {
            (_, 1) => 0.5,
            (true, _) => 1.0 / 12.0,
            (false, _) => 2.0 / 9.0,
        };
        let del = o.trtol * tol / o.abstol.max(factor * diff[0].abs());
        if order == 2 { ryu_math::sqrt(del) } else { del }
    }
}

/// What a device's convergence test reads (SPICE3's `*convTest`): the
/// new solution, and the states its last load wrote at the iterate it
/// linearised about.
pub struct Conv<'a> {
    /// The new solution, by `Var` (`x[0]` is 0).
    pub x: &'a [f64],
    /// The states the last load wrote.
    pub state0: &'a [f64],
    /// The time solved for (0 outside a transient).
    pub time: f64,
    pub gmin: f64,
    pub reltol: f64,
    pub abstol: f64,
    pub vntol: f64,
}

impl Conv<'_> {
    /// `v(a) − v(b)` at the new solution.
    pub fn vd(&self, a: Node, b: Node) -> f64 {
        self.x[a] - self.x[b]
    }

    /// Whether a current computed at the new solution, `actual`, is
    /// within `reltol·max(|predicted|, |actual|) + abstol` of the one
    /// the linearisation predicted.
    pub fn current(&self, predicted: f64, actual: f64) -> bool {
        (predicted - actual).abs() <= self.reltol * predicted.abs().max(actual.abs()) + self.abstol
    }

    /// The same for a voltage, within `vntol`.
    pub fn voltage(&self, predicted: f64, actual: f64) -> bool {
        (predicted - actual).abs() <= self.reltol * predicted.abs().max(actual.abs()) + self.vntol
    }
}

/// What a device sees when a time point is accepted.
pub struct Accept<'a> {
    pub time: f64,
    pub x: &'a [f64],
    pub state0: &'a [f64],
}

/// One device: an element of the flat circuit, with its unknowns and
/// states assigned. Built once per run; `load` and `ac_load` take
/// `&self`, so whatever changes between iterations lives in the states.
pub trait Device: Send + Sync {
    /// The flat element's name (`x1.d3`).
    fn name(&self) -> &str;

    /// Internal nodes it adds as unknowns (the inner terminal of a
    /// series resistance), each by its suffix: the builder names them
    /// `v(<name>#<suffix>)`, places them before the device's branches,
    /// and the simulator treats them as voltages.
    fn internal_nodes(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// Its first internal node's `Var` (the others follow in order),
    /// before any load.
    fn set_internal_nodes(&mut self, _first: Var) {}

    /// Branch currents it adds as unknowns.
    fn branches(&self) -> usize {
        0
    }

    /// Its first branch's `Var`, before any load.
    fn set_branches(&mut self, _first: Var) {}

    /// Its branch current's `Var`, for the sources and switches that a
    /// current controls (`F`, `H`, `W`, `I()` in `B`). `None` when it has
    /// no branch.
    fn branch(&self) -> Option<Var> {
        None
    }

    /// State slots it uses.
    fn states(&self) -> usize {
        0
    }

    /// Its first state slot, before any load.
    fn set_states(&mut self, _first: usize) {}

    /// Stamps its linearised companion for this iteration.
    fn load(&self, ctx: &mut Load);

    /// Stamps its small-signal admittances at `ctx.omega`.
    fn ac_load(&self, ctx: &mut AcLoad);

    /// Times in `(0, stop]` where its waveform has a corner.
    fn breakpoints(&self, _tstep: f64, _tstop: f64, _out: &mut Vec<f64>) {}

    /// The largest next step its charges allow (`Trunc::terr` per
    /// charge); infinite when it holds none.
    fn trunc(&self, _ctx: &Trunc) -> f64 {
        f64::INFINITY
    }

    /// Whether its currents at the new solution `ctx.x` match those its
    /// last load's linearisation predicts there (SPICE3's `*convTest`),
    /// asked once the unknowns have converged. True by default: a
    /// linear device's prediction is exact.
    fn conv_test(&self, _ctx: &Conv) -> bool {
        true
    }

    /// A time point was accepted (a line records its ports' history).
    fn accept(&mut self, _ctx: &Accept) {}

    /// The largest next step it allows for reasons of its own (a line's
    /// delay); infinite by default.
    fn max_step(&self) -> f64 {
        f64::INFINITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complex_arithmetic() {
        let a = C64::new(3.0, 4.0);
        assert_eq!(a.abs(), 5.0);
        let b = C64::new(1.0, -2.0);
        assert_eq!(a * b, C64::new(11.0, -2.0));
        let q = a / b;
        assert!((q.re - -1.0).abs() < 1e-15 && (q.im - 2.0).abs() < 1e-15);
        assert_eq!(-a, C64::new(-3.0, -4.0));
        assert!((C64::new(0.0, 1.0).phase_deg() - 90.0).abs() < 1e-12);
        let p = C64::polar_deg(2.0, 90.0);
        assert!(p.re.abs() < 1e-15 && (p.im - 2.0).abs() < 1e-15);
    }

    #[test]
    fn gear_two_reduces_to_bdf2_on_an_even_step() {
        let g = Integration::new(Method::Gear, 2, 0.5, 0.5);
        assert_eq!(g.ag, [3.0, -4.0, 1.0]);
        let t = Integration::new(Method::Trapezoidal, 2, 0.5, 0.5);
        assert_eq!(t.ag, [4.0, 1.0, 0.0]);
        let be = Integration::new(Method::Trapezoidal, 1, 0.5, 0.5);
        assert_eq!(be.ag, [2.0, -2.0, 0.0]);
    }

    /// Each method differentiates q = t² exactly where it should: Gear 2
    /// and the trapezoid exactly, backward Euler with its h/2·q'' error.
    #[test]
    fn integration_gives_the_charges_current() {
        let (h, t) = (0.1, 1.0);
        let q = |t: f64| t * t;
        for (method, order, want) in [
            (Method::Gear, 2, 2.0 * t),
            (Method::Trapezoidal, 1, 2.0 * t - h),
        ] {
            let mut s0 = vec![q(t), 0.0];
            let s1 = vec![q(t - h), 0.0];
            let s2 = vec![q(t - 2.0 * h), 0.0];
            let mut pattern = Pattern::new(1);
            let mut ctx = Load {
                sink: Sink::Pattern(&mut pattern),
                x: &[0.0, 0.0],
                state0: &mut s0,
                state1: &s1,
                state2: &s2,
                mode: Mode::Tran,
                init: Init::Float,
                time: t,
                tstep: h,
                tstop: 1.0,
                integration: Integration::new(method, order, h, h),
                gmin: 1e-12,
                src_factor: 1.0,
                temp: 300.15,
                unconverged: None,
            };
            ctx.integrate(0, 1.0);
            assert!(
                (s0[1] - want).abs() < 1e-12,
                "{method:?} {order}: {}",
                s0[1]
            );
        }
        // The trapezoid: i0 = 2/h·(q0 − q1) − i1, with i1 = q'(t − h).
        let mut s0 = vec![q(t), 0.0];
        let s1 = vec![q(t - h), 2.0 * (t - h)];
        let mut pattern = Pattern::new(1);
        let mut ctx = Load {
            sink: Sink::Pattern(&mut pattern),
            x: &[0.0, 0.0],
            state0: &mut s0,
            state1: &s1,
            state2: &s1,
            mode: Mode::Tran,
            init: Init::Float,
            time: t,
            tstep: h,
            tstop: 1.0,
            integration: Integration::new(Method::Trapezoidal, 2, h, h),
            gmin: 1e-12,
            src_factor: 1.0,
            temp: 300.15,
            unconverged: None,
        };
        ctx.integrate(0, 1.0);
        assert!((s0[1] - 2.0 * t).abs() < 1e-12, "{}", s0[1]);
    }

    /// q = t³ has a constant third derivative, so the trapezoid's error
    /// estimate is the same at every point, and a smaller tolerance
    /// asks for a smaller step.
    #[test]
    fn truncation_error_scales_with_the_charges_curvature() {
        let o = Options::default();
        let h = 1e-3;
        let pts: Vec<Vec<f64>> = (0..4)
            .map(|k| {
                let t = 1.0 - k as f64 * h;
                vec![t * t * t * 1e-9, 3.0 * t * t * 1e-9]
            })
            .collect();
        let tr = Trunc {
            states: [&pts[0], &pts[1], &pts[2], &pts[3]],
            deltas: [h; 4],
            integration: Integration::new(Method::Trapezoidal, 2, h, h),
            options: &o,
        };
        let step = tr.terr(0);
        assert!(step.is_finite() && step > 0.0);
        let tight = Options {
            reltol: 1e-6,
            ..o.clone()
        };
        let tr2 = Trunc {
            options: &tight,
            ..tr
        };
        assert!(tr2.terr(0) < step);
    }

    #[test]
    fn a_cancelled_run_says_so() {
        let flag = AtomicBool::new(false);
        let w = Work {
            cancel: Some(&flag),
            ..Work::default()
        };
        assert_eq!(w.poll(), Ok(()));
        flag.store(true, Ordering::Relaxed);
        assert_eq!(w.poll(), Err(crate::Error::Cancelled));
    }
}
