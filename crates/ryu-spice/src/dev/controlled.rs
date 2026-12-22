//! Controlled sources: SPICE3's `VCVSload`, `CCCSload`, `VCCSload` and
//! `CCVSload` (Quarles 1989; Vladimirescu, *The SPICE Book*, ch. 2),
//! with their AC stamps, and ngspice's behavioural source `B` (ASRC):
//! a voltage or current given by an expression of node voltages,
//! branch currents and time, linearised each Newton iteration with the
//! expression's gradient.

use crate::Error;
use crate::circuit::Node;
use crate::core::{AcLoad, C64, Conv, Device, Load, Mode, Var};
use crate::expr::{Compiled, Expr};

fn invalid(element: &str, message: String) -> Error {
    Error::Invalid {
        element: element.to_owned(),
        message,
    }
}

fn finite_gain(name: &str, gain: f64) -> Result<f64, Error> {
    if gain.is_finite() {
        Ok(gain)
    } else {
        Err(invalid(name, format!("gain {gain} must be finite")))
    }
}

/// A branch's coupling into its nodes' rows: the branch current leaves
/// `p` and enters `n` (SPICE's sign, as a voltage source's).
fn branch_kcl(ctx: &mut Load, p: Node, n: Node, br: Var) {
    ctx.add(p, br, 1.0);
    ctx.add(n, br, -1.0);
}

fn branch_kcl_ac(ctx: &mut AcLoad, p: Node, n: Node, br: Var) {
    ctx.add(p, br, C64::real(1.0));
    ctx.add(n, br, C64::real(-1.0));
}

/// `E`: a voltage-controlled voltage source (`VCVSload`). A branch
/// current is its unknown, and its row is
/// `v(p) − v(n) − gain·(v(cp) − v(cn)) = 0`.
#[derive(Clone, Debug)]
pub struct Vcvs {
    name: String,
    p: Node,
    n: Node,
    cp: Node,
    cn: Node,
    gain: f64,
    br: Var,
}

impl Vcvs {
    /// `v(p) − v(n) = gain·(v(cp) − v(cn))`; a gain that isn't finite is
    /// `Error::Invalid`.
    pub fn new(name: &str, p: Node, n: Node, cp: Node, cn: Node, gain: f64) -> Result<Vcvs, Error> {
        Ok(Vcvs {
            name: name.to_owned(),
            p,
            n,
            cp,
            cn,
            gain: finite_gain(name, gain)?,
            br: 0,
        })
    }
}

impl Device for Vcvs {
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

    fn load(&self, ctx: &mut Load) {
        let br = self.br;
        branch_kcl(ctx, self.p, self.n, br);
        ctx.add(br, self.p, 1.0);
        ctx.add(br, self.n, -1.0);
        ctx.add(br, self.cp, -self.gain);
        ctx.add(br, self.cn, self.gain);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let br = self.br;
        branch_kcl_ac(ctx, self.p, self.n, br);
        ctx.add(br, self.p, C64::real(1.0));
        ctx.add(br, self.n, C64::real(-1.0));
        ctx.add(br, self.cp, C64::real(-self.gain));
        ctx.add(br, self.cn, C64::real(self.gain));
    }
}

/// `G`: a voltage-controlled current source (`VCCSload`): a current
/// `gain·(v(cp) − v(cn))` flowing out of `p`, through the source, into
/// `n`.
#[derive(Clone, Debug)]
pub struct Vccs {
    name: String,
    p: Node,
    n: Node,
    cp: Node,
    cn: Node,
    gain: f64,
}

impl Vccs {
    /// A transconductance of `gain` siemens; not finite is
    /// `Error::Invalid`.
    pub fn new(name: &str, p: Node, n: Node, cp: Node, cn: Node, gain: f64) -> Result<Vccs, Error> {
        Ok(Vccs {
            name: name.to_owned(),
            p,
            n,
            cp,
            cn,
            gain: finite_gain(name, gain)?,
        })
    }
}

impl Device for Vccs {
    fn name(&self) -> &str {
        &self.name
    }

    fn load(&self, ctx: &mut Load) {
        ctx.vccs(self.p, self.n, self.cp, self.cn, self.gain);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        ctx.vccs(self.p, self.n, self.cp, self.cn, C64::real(self.gain));
    }
}

/// `F`: a current-controlled current source (`CCCSload`): a current
/// `gain·i(vname)` flowing out of `p`, through the source, into `n`,
/// where `i(vname)` is the controlling element's branch current in
/// SPICE's sign (into its positive node).
#[derive(Clone, Debug)]
pub struct Cccs {
    name: String,
    p: Node,
    n: Node,
    control: Var,
    gain: f64,
}

impl Cccs {
    /// A current gain of `gain` on the branch `control`; not finite is
    /// `Error::Invalid`.
    pub fn new(name: &str, p: Node, n: Node, control: Var, gain: f64) -> Result<Cccs, Error> {
        Ok(Cccs {
            name: name.to_owned(),
            p,
            n,
            control,
            gain: finite_gain(name, gain)?,
        })
    }
}

impl Device for Cccs {
    fn name(&self) -> &str {
        &self.name
    }

    fn load(&self, ctx: &mut Load) {
        ctx.add(self.p, self.control, self.gain);
        ctx.add(self.n, self.control, -self.gain);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        ctx.add(self.p, self.control, C64::real(self.gain));
        ctx.add(self.n, self.control, C64::real(-self.gain));
    }
}

/// `H`: a current-controlled voltage source (`CCVSload`). A branch
/// current is its unknown, and its row is
/// `v(p) − v(n) − gain·i(vname) = 0`.
#[derive(Clone, Debug)]
pub struct Ccvs {
    name: String,
    p: Node,
    n: Node,
    control: Var,
    gain: f64,
    br: Var,
}

impl Ccvs {
    /// A transresistance of `gain` ohms on the branch `control`; not
    /// finite is `Error::Invalid`.
    pub fn new(name: &str, p: Node, n: Node, control: Var, gain: f64) -> Result<Ccvs, Error> {
        Ok(Ccvs {
            name: name.to_owned(),
            p,
            n,
            control,
            gain: finite_gain(name, gain)?,
            br: 0,
        })
    }
}

impl Device for Ccvs {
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

    fn load(&self, ctx: &mut Load) {
        let br = self.br;
        branch_kcl(ctx, self.p, self.n, br);
        ctx.add(br, self.p, 1.0);
        ctx.add(br, self.n, -1.0);
        ctx.add(br, self.control, -self.gain);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let br = self.br;
        branch_kcl_ac(ctx, self.p, self.n, br);
        ctx.add(br, self.p, C64::real(1.0));
        ctx.add(br, self.n, C64::real(-1.0));
        ctx.add(br, self.control, C64::real(-self.gain));
    }
}

/// `B`: a behavioural source (ngspice's ASRC). Its expression `f` is
/// compiled against the unknowns, and each Newton iteration linearised
/// at the iterate `x⁰` with its gradient `g_k = ∂f/∂x_k`:
/// - a voltage source (`v=`) has a branch, its row
///   `v(p) − v(n) − Σ g_k·x_k = f(x⁰) − Σ g_k·x⁰_k`;
/// - a current source (`i=`) puts `f(x⁰) + Σ g_k·(x_k − x⁰_k)` out of
///   `p`, through the source, into `n`.
///
/// Its states are `f(x⁰)` and then each `g_k`, written every load, so
/// AC stamps the linearisation at the operating point. A partial that
/// isn't finite at an iterate is stamped and stored as 0 and the
/// iteration marked unconverged (a NaN is never stamped). A value that
/// isn't finite is stamped as 0 and stored as it is, so that if Newton
/// converges there the simulator finds the state and refuses the run
/// with `Error::Invalid` naming the source (`sim`'s check of states).
#[derive(Clone, Debug)]
pub struct Behavioural {
    name: String,
    p: Node,
    n: Node,
    voltage: bool,
    f: Compiled,
    br: Var,
    s: usize,
}

impl Behavioural {
    /// The source `p n` of `expr`, a voltage when `voltage`, its `V()`
    /// names resolved through `node` and its `I()` names through
    /// `branch`; a name neither resolves, or a parameter left in the
    /// expression, is `Error::Invalid`.
    pub fn new(
        name: &str,
        p: Node,
        n: Node,
        voltage: bool,
        expr: &Expr,
        node: &dyn Fn(&str) -> Option<Var>,
        branch: &dyn Fn(&str) -> Option<Var>,
    ) -> Result<Behavioural, Error> {
        let f = expr.compile(node, branch).map_err(|m| invalid(name, m))?;
        Ok(Behavioural {
            name: name.to_owned(),
            p,
            n,
            voltage,
            f,
            br: 0,
            s: 0,
        })
    }

    /// The unknowns its expression reads, ascending.
    pub fn deps(&self) -> &[Var] {
        self.f.deps()
    }
}

impl Device for Behavioural {
    fn name(&self) -> &str {
        &self.name
    }

    fn branches(&self) -> usize {
        usize::from(self.voltage)
    }

    fn set_branches(&mut self, first: Var) {
        self.br = first;
    }

    fn branch(&self) -> Option<Var> {
        self.voltage.then_some(self.br)
    }

    fn states(&self) -> usize {
        2 * self.f.deps().len() + 1
    }

    fn set_states(&mut self, first: usize) {
        self.s = first;
    }

    fn load(&self, ctx: &mut Load) {
        let deps = self.f.deps();
        let mut grad = vec![0.0; deps.len()];
        let time = if ctx.mode == Mode::Tran {
            ctx.time
        } else {
            0.0
        };
        let value = self.f.eval(ctx.x, time, &mut grad);
        ctx.state0[self.s] = value;
        // A value that isn't finite stamps as 0 with no gradient: the
        // state keeps it for the simulator's check. Otherwise a partial
        // that isn't finite stamps as 0 and leaves the iteration open.
        let finite = value.is_finite();
        let mut rest = if finite { value } else { 0.0 };
        let mut open = false;
        for (k, g) in grad.iter_mut().enumerate() {
            if !finite || !g.is_finite() {
                open |= finite;
                *g = 0.0;
            }
            ctx.state0[self.s + 1 + k] = *g;
            ctx.state0[self.s + 1 + deps.len() + k] = ctx.x[deps[k]];
            rest -= *g * ctx.x[deps[k]];
        }
        if open {
            ctx.unconverged(&self.name);
        }
        let (p, n) = (self.p, self.n);
        if self.voltage {
            let br = self.br;
            branch_kcl(ctx, p, n, br);
            ctx.add(br, p, 1.0);
            ctx.add(br, n, -1.0);
            for (&d, &g) in deps.iter().zip(&grad) {
                ctx.add(br, d, -g);
            }
            ctx.rhs(br, rest);
        } else {
            for (&d, &g) in deps.iter().zip(&grad) {
                ctx.add(p, d, g);
                ctx.add(n, d, -g);
            }
            ctx.current(p, n, rest);
        }
    }

    /// `ASRCconvTest`'s comparison, at the new solution: the
    /// expression's value there against its linearisation's,
    /// `f(x⁰) + Σ g_k·(x_k − x⁰_k)`, within `vntol` for a voltage source
    /// and `abstol` for a current one.
    fn conv_test(&self, ctx: &Conv) -> bool {
        let deps = self.f.deps();
        let s0 = &ctx.state0[self.s..];
        let mut predicted = s0[0];
        for (k, &d) in deps.iter().enumerate() {
            predicted += s0[1 + k] * (ctx.x[d] - s0[1 + deps.len() + k]);
        }
        let mut grad = vec![0.0; deps.len()];
        let value = self.f.eval(ctx.x, ctx.time, &mut grad);
        if !(value.is_finite() && predicted.is_finite()) {
            // The check of states refuses a value that isn't finite.
            return true;
        }
        if self.voltage {
            ctx.voltage(predicted, value)
        } else {
            ctx.current(predicted, value)
        }
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let deps = self.f.deps();
        let (p, n) = (self.p, self.n);
        if self.voltage {
            let br = self.br;
            branch_kcl_ac(ctx, p, n, br);
            ctx.add(br, p, C64::real(1.0));
            ctx.add(br, n, C64::real(-1.0));
            for (k, &d) in deps.iter().enumerate() {
                ctx.add(br, d, C64::real(-ctx.state0[self.s + 1 + k]));
            }
        } else {
            for (k, &d) in deps.iter().enumerate() {
                let g = ctx.state0[self.s + 1 + k];
                ctx.add(p, d, C64::real(g));
                ctx.add(n, d, C64::real(-g));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr;

    fn nodes(n: &str) -> Option<Var> {
        ["0", "a", "b"].iter().position(|x| *x == n)
    }

    fn no_branch(_: &str) -> Option<Var> {
        None
    }

    #[test]
    fn gains_must_be_finite() {
        assert!(Vcvs::new("e1", 1, 0, 2, 0, f64::NAN).is_err());
        assert!(Vccs::new("g1", 1, 0, 2, 0, f64::INFINITY).is_err());
        assert!(Cccs::new("f1", 1, 0, 3, f64::NAN).is_err());
        assert!(Ccvs::new("h1", 1, 0, 3, -f64::INFINITY).is_err());
        assert!(Vcvs::new("e1", 1, 0, 2, 0, -1e5).is_ok());
    }

    #[test]
    fn a_behavioural_source_names_what_it_reads() {
        let e = expr::parse("V(a)*V(b) + time").unwrap();
        let b = Behavioural::new("b1", 1, 0, true, &e, &nodes, &no_branch).unwrap();
        assert_eq!(b.deps(), [1, 2]);
        assert_eq!((b.states(), b.branches()), (5, 1));
        let e = expr::parse("V(c)").unwrap();
        assert!(matches!(
            Behavioural::new("b2", 1, 0, false, &e, &nodes, &no_branch),
            Err(Error::Invalid { element, .. }) if element == "b2"
        ));
    }
    /// `ASRCconvTest`'s comparison by hand: `i = V(a)²` linearised at
    /// V(a) = 1 V predicts `1 + 2·Δ`, against `(1 + Δ)²`, an error of
    /// `Δ²`: 1e-3 V off is 1e-6 A (within reltol 1e-3 of 1 mA… of 1 A:
    /// passes), 0.1 V off is 1e-2 A (fails).
    #[test]
    fn a_behavioural_sources_test_compares_with_its_linearisation() {
        use crate::dev::testing::{conv, settle};
        let e = expr::parse("V(a)^2").unwrap();
        let b = Behavioural::new("b1", 2, 0, false, &e, &nodes, &no_branch).unwrap();
        let x = [0.0, 1.0, 0.0];
        let states = settle(&b, &x);
        assert!(conv(&b, &x, &states));
        assert!(conv(&b, &[0.0, 1.001, 0.0], &states));
        assert!(!conv(&b, &[0.0, 1.1, 0.0], &states));
    }
}
