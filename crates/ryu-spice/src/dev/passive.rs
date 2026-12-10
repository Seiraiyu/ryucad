//! Resistors, capacitors and inductors: SPICE3's `RESload`, `CAPload`
//! and `INDload` (Quarles 1989; Nagel 1975, ch. 3), with their AC
//! admittances (`RESacLoad`, `CAPacLoad`, `INDacLoad`).

use crate::Error;
use crate::circuit::Node;
use crate::core::{AcLoad, C64, Device, Load, Mode, Trunc, Var};

fn invalid(element: &str, message: String) -> Error {
    Error::Invalid {
        element: element.to_owned(),
        message,
    }
}

/// A linear resistor: a conductance `1/r` between its nodes, in every
/// analysis. A negative resistance is allowed, as SPICE allows it.
#[derive(Clone, Debug)]
pub struct Resistor {
    name: String,
    a: Node,
    b: Node,
    g: f64,
}

impl Resistor {
    /// A resistor of `r` ohms from `a` to `b`; zero or not finite is
    /// `Error::Invalid`.
    pub fn new(name: &str, a: Node, b: Node, r: f64) -> Result<Resistor, Error> {
        if r == 0.0 || !r.is_finite() {
            return Err(invalid(
                name,
                format!("resistance {r} must be finite and non-zero"),
            ));
        }
        Ok(Resistor {
            name: name.to_owned(),
            a,
            b,
            g: 1.0 / r,
        })
    }

    /// Its conductance, siemens.
    pub fn conductance(&self) -> f64 {
        self.g
    }
}

impl Device for Resistor {
    fn name(&self) -> &str {
        &self.name
    }

    fn load(&self, ctx: &mut Load) {
        ctx.conductance(self.a, self.b, self.g);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        ctx.conductance(self.a, self.b, C64::real(self.g));
    }
}

/// A linear capacitor. Two states: its charge `q = c·v` and, at
/// `q + 1`, its current. In `Dc` and `TranOp` it is open (it stamps a
/// zero conductance, for the pattern) and stores the charge of the
/// operating point, so a transient starts from it; in `Tran` it
/// integrates the charge (`Load::integrate`). With `uic`, the
/// transient's starting load (`TranOp`) stores the charge of its `ic`
/// (0 when none is given) instead of its voltage, as `CAPload` does
/// under `MODEUIC`.
#[derive(Clone, Debug)]
pub struct Capacitor {
    name: String,
    a: Node,
    b: Node,
    c: f64,
    ic: Option<f64>,
    uic: bool,
    q: usize,
}

impl Capacitor {
    /// A capacitor of `c` farads from `a` to `b`, with its initial
    /// voltage `ic`; negative or not finite is `Error::Invalid`.
    pub fn new(name: &str, a: Node, b: Node, c: f64, ic: Option<f64>) -> Result<Capacitor, Error> {
        if !(c.is_finite() && c >= 0.0) {
            return Err(invalid(
                name,
                format!("capacitance {c} must be finite and not negative"),
            ));
        }
        if ic.is_some_and(|v| !v.is_finite()) {
            return Err(invalid(name, "its ic must be finite".into()));
        }
        Ok(Capacitor {
            name: name.to_owned(),
            a,
            b,
            c,
            ic,
            uic: false,
            q: 0,
        })
    }

    /// The same capacitor for a transient that starts from the
    /// elements' initial conditions (`uic`).
    pub fn with_uic(mut self, uic: bool) -> Capacitor {
        self.uic = uic;
        self
    }

    /// Its charge's state slot (its current is the next).
    pub fn charge_state(&self) -> usize {
        self.q
    }
}

impl Device for Capacitor {
    fn name(&self) -> &str {
        &self.name
    }

    fn states(&self) -> usize {
        2
    }

    fn set_states(&mut self, first: usize) {
        self.q = first;
    }

    fn load(&self, ctx: &mut Load) {
        match ctx.mode {
            Mode::Dc | Mode::TranOp => {
                let v = if ctx.mode == Mode::TranOp && self.uic {
                    self.ic.unwrap_or(0.0)
                } else {
                    ctx.vd(self.a, self.b)
                };
                ctx.state0[self.q] = self.c * v;
                ctx.state0[self.q + 1] = 0.0;
                ctx.conductance(self.a, self.b, 0.0);
            }
            Mode::Tran => {
                ctx.state0[self.q] = self.c * ctx.vd(self.a, self.b);
                let (geq, ceq) = ctx.integrate(self.q, self.c);
                ctx.conductance(self.a, self.b, geq);
                ctx.current(self.a, self.b, ceq);
            }
        }
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        ctx.admittance(self.a, self.b, 0.0, self.c);
    }

    fn trunc(&self, ctx: &Trunc) -> f64 {
        ctx.terr(self.q)
    }
}

/// A linear inductor: a branch current `i` as an unknown, and two
/// states: its flux `φ = L·i` and, at `φ + 1`, the flux's derivative
/// (the voltage across it). Its branch row is
/// `v(a) − v(b) − dφ/dt = 0`, integrated as
/// `v(a) − v(b) − req·i = veq` (`INDload`); in `Dc` and `TranOp` it is a
/// short (`req = veq = 0`) and stores the flux of the operating point,
/// or with `uic` the flux of its `ic` (0 when none is given). The
/// current flows from `a` through the inductor to `b`: `+i` leaves `a`'s
/// row and enters `b`'s.
///
/// A mutual inductance `K` between inductors 1 and 2, `M = k·√(L1·L2)`
/// (SPICE3's `MUTload`), is a later device that loads after both (it
/// names them, so `dev::build` builds it in its second pass), and
/// touches only these rows and states, read through
/// `dev::Branches::inductor`:
/// - every mode: `state0[φ1] += M·x[i2]` and `state0[φ2] += M·x[i1]`
///   (the coupled flux, so a transient starts from it and the history
///   carries it); in `Tran` also `state0[φ1 + 1] += ag[0]·M·x[i2]` and
///   `state0[φ2 + 1] += ag[0]·M·x[i1]`, the derivative the inductor's
///   `integrate` would have given had the flux held the term, since
///   every method's derivative is affine in the present flux with slope
///   `ag[0]` (the inductor's `veq` is unchanged for the same reason);
/// - the matrix: `(i1, i2) −= ag[0]·M` and `(i2, i1) −= ag[0]·M` in
///   `Tran`, and `0.0` there in `Dc` and `TranOp` (the pattern);
/// - AC: `(i1, i2) −= jωM` and `(i2, i1) −= jωM`.
#[derive(Clone, Debug)]
pub struct Inductor {
    name: String,
    a: Node,
    b: Node,
    l: f64,
    ic: Option<f64>,
    uic: bool,
    br: Var,
    flux: usize,
}

impl Inductor {
    /// An inductor of `l` henries from `a` to `b`, with its initial
    /// current `ic`; zero, negative or not finite is `Error::Invalid`.
    pub fn new(name: &str, a: Node, b: Node, l: f64, ic: Option<f64>) -> Result<Inductor, Error> {
        if !(l.is_finite() && l > 0.0) {
            return Err(invalid(
                name,
                format!("inductance {l} must be finite and positive"),
            ));
        }
        if ic.is_some_and(|v| !v.is_finite()) {
            return Err(invalid(name, "its ic must be finite".into()));
        }
        Ok(Inductor {
            name: name.to_owned(),
            a,
            b,
            l,
            ic,
            uic: false,
            br: 0,
            flux: 0,
        })
    }

    /// The same inductor for a transient that starts from the elements'
    /// initial conditions (`uic`).
    pub fn with_uic(mut self, uic: bool) -> Inductor {
        self.uic = uic;
        self
    }

    /// Its branch current's `Var` (as `Device::branch`).
    pub fn branch_var(&self) -> Var {
        self.br
    }

    /// Its flux's state slot (the flux's derivative is the next).
    pub fn flux_state(&self) -> usize {
        self.flux
    }

    /// Its inductance, henries.
    pub fn inductance(&self) -> f64 {
        self.l
    }

    fn stamp(&self, ctx: &mut Load, req: f64, veq: f64) {
        let (a, b, br) = (self.a, self.b, self.br);
        ctx.add(a, br, 1.0);
        ctx.add(b, br, -1.0);
        ctx.add(br, a, 1.0);
        ctx.add(br, b, -1.0);
        ctx.add(br, br, -req);
        ctx.rhs(br, veq);
    }
}

impl Device for Inductor {
    fn name(&self) -> &str {
        &self.name
    }

    fn branches(&self) -> usize {
        1
    }

    fn set_branches(&mut self, first: Var) {
        self.br = first;
    }

    fn branch(&self) -> Option<Var> {
        Some(self.br)
    }

    fn states(&self) -> usize {
        2
    }

    fn set_states(&mut self, first: usize) {
        self.flux = first;
    }

    fn load(&self, ctx: &mut Load) {
        match ctx.mode {
            Mode::Dc | Mode::TranOp => {
                let i = if ctx.mode == Mode::TranOp && self.uic {
                    self.ic.unwrap_or(0.0)
                } else {
                    ctx.v(self.br)
                };
                ctx.state0[self.flux] = self.l * i;
                ctx.state0[self.flux + 1] = 0.0;
                self.stamp(ctx, 0.0, 0.0);
            }
            Mode::Tran => {
                ctx.state0[self.flux] = self.l * ctx.v(self.br);
                let (req, veq) = ctx.integrate(self.flux, self.l);
                self.stamp(ctx, req, veq);
            }
        }
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let (a, b, br) = (self.a, self.b, self.br);
        let one = C64::real(1.0);
        ctx.add(a, br, one);
        ctx.add(b, br, -one);
        ctx.add(br, a, one);
        ctx.add(br, b, -one);
        ctx.add(br, br, C64::imag(-ctx.omega * self.l));
    }

    fn trunc(&self, ctx: &Trunc) -> f64 {
        ctx.terr(self.flux)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Init, Integration, Sink};
    use crate::matrix::{Pattern, Sparse};

    fn context<'a>(
        sink: Sink<'a, f64>,
        x: &'a [f64],
        state0: &'a mut [f64],
        zeros: &'a [f64],
        mode: Mode,
    ) -> Load<'a> {
        Load {
            sink,
            x,
            state0,
            state1: zeros,
            state2: zeros,
            mode,
            init: Init::Float,
            time: 0.0,
            tstep: 0.0,
            tstop: 0.0,
            integration: Integration::default(),
            gmin: 1e-12,
            src_factor: 1.0,
            temp: 300.15,
            unconverged: None,
        }
    }

    /// One load of `d` at `x` in `mode`: the matrix, the right-hand side
    /// and the states it wrote.
    fn load_at(d: &dyn Device, x: &[f64], mode: Mode) -> (Sparse<f64>, Vec<f64>, Vec<f64>) {
        let n = x.len() - 1;
        let zeros = vec![0.0; d.states()];
        let mut state0 = zeros.clone();
        let mut pattern = Pattern::new(n);
        d.load(&mut context(
            Sink::Pattern(&mut pattern),
            x,
            &mut state0,
            &zeros,
            mode,
        ));
        let mut m = Sparse::new(&pattern);
        let mut rhs = vec![0.0; n];
        d.load(&mut context(
            Sink::Values(&mut m, &mut rhs),
            x,
            &mut state0,
            &zeros,
            mode,
        ));
        (m, rhs, state0)
    }

    #[test]
    fn a_capacitor_is_open_in_dc_and_keeps_its_charge() {
        let c = Capacitor::new("c1", 1, 0, 2e-6, Some(5.0)).unwrap();
        let (m, rhs, s) = load_at(&c, &[0.0, 3.0], Mode::Dc);
        assert_eq!((m.get(0, 0), rhs[0]), (0.0, 0.0));
        assert_eq!(s, [2e-6 * 3.0, 0.0]);
        let (_, _, s) = load_at(&c.clone().with_uic(true), &[0.0, 3.0], Mode::TranOp);
        assert_eq!(s, [2e-6 * 5.0, 0.0]);
    }

    #[test]
    fn an_inductor_is_a_short_in_dc_and_keeps_its_flux() {
        let mut l = Inductor::new("l1", 1, 0, 1e-3, Some(2.0)).unwrap();
        l.set_branches(2);
        let (m, _, s) = load_at(&l, &[0.0, 0.0, 4.0], Mode::Dc);
        // Row 2 is the branch: v(1) − 0·i = 0; row 1 takes +i.
        assert_eq!((m.get(1, 0), m.get(1, 1), m.get(0, 1)), (1.0, 0.0, 1.0));
        assert_eq!(s, [4e-3, 0.0]);
        let (_, _, s) = load_at(&l.clone().with_uic(true), &[0.0, 0.0, 4.0], Mode::TranOp);
        assert_eq!(s, [2e-3, 0.0]);
    }

    #[test]
    fn values_a_device_cannot_take_are_invalid() {
        assert!(Resistor::new("r1", 1, 0, f64::NAN).is_err());
        assert!(Capacitor::new("c1", 1, 0, -1e-6, None).is_err());
        assert!(Inductor::new("l1", 1, 0, 0.0, None).is_err());
        assert!(Resistor::new("r1", 1, 0, -50.0).is_ok());
    }
}
