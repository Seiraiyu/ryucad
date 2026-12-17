//! Independent voltage and current sources: SPICE3's `VSRCload` and
//! `ISRCload`, with their AC excitations (`VSRCacLoad`, `ISRCacLoad`).

use crate::circuit::{Node, SourceValues};
use crate::core::{AcLoad, C64, Device, Load, Mode, Var};

/// A source's value in `ctx`'s mode: its DC value in `Dc`, its wave at
/// time 0 in `TranOp` and at `ctx.time` in `Tran` (its DC value when it
/// has no wave), times source stepping's factor.
fn value(src: &SourceValues, ctx: &Load) -> f64 {
    let v = match (ctx.mode, &src.wave) {
        (Mode::Dc, _) | (_, None) => src.dc,
        (Mode::TranOp, Some(w)) => w.value(0.0, ctx.tstep, ctx.tstop),
        (Mode::Tran, Some(w)) => w.value(ctx.time, ctx.tstep, ctx.tstop),
    };
    v * ctx.src_factor
}

fn excitation(src: &SourceValues) -> C64 {
    C64::polar_deg(src.ac_mag, src.ac_phase)
}

fn wave_breakpoints(src: &SourceValues, tstep: f64, tstop: f64, out: &mut Vec<f64>) {
    if let Some(w) = &src.wave {
        out.extend(w.breakpoints(tstep, tstop));
    }
}

/// An independent voltage source: `v(p) − v(n) = value`, with its
/// branch current as an unknown. The current is SPICE's: it flows into
/// `p`, through the source, out of `n`, so a source delivering power has
/// a negative current.
#[derive(Clone, Debug)]
pub struct Vsource {
    name: String,
    p: Node,
    n: Node,
    src: SourceValues,
    br: Var,
}

impl Vsource {
    /// A voltage source from `p` (positive) to `n`.
    pub fn new(name: &str, p: Node, n: Node, src: &SourceValues) -> Vsource {
        Vsource {
            name: name.to_owned(),
            p,
            n,
            src: src.clone(),
            br: 0,
        }
    }
}

impl Device for Vsource {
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
        let (p, n, br) = (self.p, self.n, self.br);
        ctx.add(p, br, 1.0);
        ctx.add(n, br, -1.0);
        ctx.add(br, p, 1.0);
        ctx.add(br, n, -1.0);
        let v = value(&self.src, ctx);
        ctx.rhs(br, v);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let (p, n, br) = (self.p, self.n, self.br);
        let one = C64::real(1.0);
        ctx.add(p, br, one);
        ctx.add(n, br, -one);
        ctx.add(br, p, one);
        ctx.add(br, n, -one);
        ctx.rhs(br, excitation(&self.src));
    }

    fn breakpoints(&self, tstep: f64, tstop: f64, out: &mut Vec<f64>) {
        wave_breakpoints(&self.src, tstep, tstop, out);
    }
}

/// An independent current source: `value` amperes flowing from `p`,
/// through the source, to `n` (SPICE's convention: `I1 0 1 1m` drives a
/// milliampere into node 1).
#[derive(Clone, Debug)]
pub struct Isource {
    name: String,
    p: Node,
    n: Node,
    src: SourceValues,
}

impl Isource {
    /// A current source from `p` to `n`.
    pub fn new(name: &str, p: Node, n: Node, src: &SourceValues) -> Isource {
        Isource {
            name: name.to_owned(),
            p,
            n,
            src: src.clone(),
        }
    }
}

impl Device for Isource {
    fn name(&self) -> &str {
        &self.name
    }

    fn load(&self, ctx: &mut Load) {
        let i = value(&self.src, ctx);
        ctx.current(self.p, self.n, i);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        ctx.current(self.p, self.n, excitation(&self.src));
    }

    fn breakpoints(&self, tstep: f64, tstop: f64, out: &mut Vec<f64>) {
        wave_breakpoints(&self.src, tstep, tstop, out);
    }
}
