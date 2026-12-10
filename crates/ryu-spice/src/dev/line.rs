//! The lossless transmission line `T`: SPICE3's `TRA` (Quarles 1989;
//! Vladimirescu, *The SPICE Book*, §2.5; Branin 1967 for the method of
//! characteristics).
//!
//! Its unknowns are two branch currents: `i1` into `a1` (out of `b1`)
//! and `i2` into `a2` (out of `b2`), each flowing into the line at its
//! port as a voltage source's current does. With `v1 = v(a1) − v(b1)`
//! and `v2 = v(a2) − v(b2)`:
//! - DC (`Dc`, `TranOp`): the line is a pair of wires, `v1 = v2` and
//!   `i1 = −i2`.
//! - Transient: each port is `z0` in series with the wave arriving from
//!   the other port `td` earlier,
//!   `v1(t) − z0·i1(t) = v2(t − td) + z0·i2(t − td)` and the same with
//!   1 and 2 exchanged, the delayed values interpolated linearly in the
//!   accepted history. A step is never longer than `td` (`max_step`),
//!   so `t − td` is never after the last accepted point and the
//!   incident waves are known, never part of the present solve.
//! - AC: the exact two-port, `v1 = cos βl·v2 − j·z0·sin βl·i2` and
//!   `i1 = j·sin βl/z0·v2 − cos βl·i2`, with `βl = ω·td`.
//!
//! The DC solution is the transient's steady state (with constant
//! ports the two characteristic equations give `v1 = v2` and
//! `i1 = −i2`), and the AC two-port at ω = 0 is the DC one.
//!
//! Four states hold the ports at the start of the transient (`v1 i1 v2
//! i2` of the operating point, or of the `uic` start), written in `Dc`
//! and `TranOp` and carried unchanged through the transient's states,
//! so the incident wave before `td` is the operating point's, and the
//! history (kept in the device, which `accept` extends) starts from
//! them.
//!
//! SPICE3 also adds a breakpoint `td` after each corner of a port's
//! waveform it detects (`TRAaccept`'s slope test); here no breakpoint
//! is added: steps are bounded by `td` alone, and the incident wave's
//! corners fall between accepted points, smoothed by the linear
//! interpolation over one step.

use crate::Error;
use crate::circuit::Node;
use crate::core::{AcLoad, Accept, C64, Device, Load, Mode, Var};

/// One accepted point of a line's ports: time, `v1`, `i1`, `v2`, `i2`.
type Point = [f64; 5];

/// A lossless line between port 1 (`a1 b1`) and port 2 (`a2 b2`).
#[derive(Clone, Debug)]
pub struct Line {
    name: String,
    a1: Node,
    b1: Node,
    a2: Node,
    b2: Node,
    z0: f64,
    td: f64,
    br: Var,
    s: usize,
    history: Vec<Point>,
}

impl Line {
    /// A line of characteristic impedance `z0` ohms and delay `td`
    /// seconds; either not finite and positive is `Error::Invalid`.
    pub fn new(
        name: &str,
        a1: Node,
        b1: Node,
        a2: Node,
        b2: Node,
        z0: f64,
        td: f64,
    ) -> Result<Line, Error> {
        for (what, v) in [("z0", z0), ("td", td)] {
            if !(v.is_finite() && v > 0.0) {
                return Err(Error::Invalid {
                    element: name.to_owned(),
                    message: format!("{what} {v} must be finite and positive"),
                });
            }
        }
        Ok(Line {
            name: name.to_owned(),
            a1,
            b1,
            a2,
            b2,
            z0,
            td,
            br: 0,
            s: 0,
            history: Vec::new(),
        })
    }

    /// The ports at time `t`, by linear interpolation in the history
    /// (the starting ports, `start`, before the first accepted point).
    fn at(&self, t: f64, start: [f64; 4]) -> [f64; 4] {
        let h = &self.history;
        let first = h.first().map_or(f64::INFINITY, |p| p[0]);
        if t <= first || h.len() < 2 {
            return h.first().map_or(start, |p| [p[1], p[2], p[3], p[4]]);
        }
        // The first point at or after `t`; the last if `t` is past all.
        let j = h.partition_point(|p| p[0] < t).min(h.len() - 1);
        let (p, q) = (h[j - 1], h[j]);
        let w = if q[0] > p[0] {
            ((t - p[0]) / (q[0] - p[0])).min(1.0)
        } else {
            1.0
        };
        let mut out = [0.0; 4];
        for (k, o) in out.iter_mut().enumerate() {
            *o = p[k + 1] + w * (q[k + 1] - p[k + 1]);
        }
        out
    }

    /// The number of accepted points it keeps.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    fn ports(&self, x: &[f64]) -> [f64; 4] {
        let (i1, i2) = (self.br, self.br + 1);
        [
            x[self.a1] - x[self.b1],
            x[i1],
            x[self.a2] - x[self.b2],
            x[i2],
        ]
    }
}

impl Device for Line {
    fn name(&self) -> &str {
        &self.name
    }

    fn branches(&self) -> usize {
        2
    }

    fn set_branches(&mut self, first: Var) {
        self.br = first;
    }

    fn branch(&self) -> Option<Var> {
        Some(self.br)
    }

    fn states(&self) -> usize {
        4
    }

    fn set_states(&mut self, first: usize) {
        self.s = first;
    }

    fn load(&self, ctx: &mut Load) {
        let (a1, b1, a2, b2) = (self.a1, self.b1, self.a2, self.b2);
        let (i1, i2) = (self.br, self.br + 1);
        ctx.add(a1, i1, 1.0);
        ctx.add(b1, i1, -1.0);
        ctx.add(a2, i2, 1.0);
        ctx.add(b2, i2, -1.0);
        // Row i1: port 1's voltage; row i2: port 2's (or KCL in DC).
        ctx.add(i1, a1, 1.0);
        ctx.add(i1, b1, -1.0);
        if ctx.mode == Mode::Tran {
            let start = [
                ctx.state0[self.s],
                ctx.state0[self.s + 1],
                ctx.state0[self.s + 2],
                ctx.state0[self.s + 3],
            ];
            let [v1, c1, v2, c2] = self.at(ctx.time - self.td, start);
            let z0 = self.z0;
            ctx.add(i1, a2, 0.0);
            ctx.add(i1, b2, 0.0);
            ctx.add(i1, i1, -z0);
            ctx.rhs(i1, v2 + z0 * c2);
            ctx.add(i2, a2, 1.0);
            ctx.add(i2, b2, -1.0);
            ctx.add(i2, i1, 0.0);
            ctx.add(i2, i2, -z0);
            ctx.rhs(i2, v1 + z0 * c1);
        } else {
            let p = self.ports(ctx.x);
            ctx.state0[self.s..self.s + 4].copy_from_slice(&p);
            ctx.add(i1, a2, -1.0);
            ctx.add(i1, b2, 1.0);
            ctx.add(i1, i1, 0.0);
            ctx.add(i2, a2, 0.0);
            ctx.add(i2, b2, 0.0);
            ctx.add(i2, i1, 1.0);
            ctx.add(i2, i2, 1.0);
        }
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let (a1, b1, a2, b2) = (self.a1, self.b1, self.a2, self.b2);
        let (i1, i2) = (self.br, self.br + 1);
        let one = C64::real(1.0);
        let (s, c) = ryu_math::sin_cos(ctx.omega * self.td);
        ctx.add(a1, i1, one);
        ctx.add(b1, i1, -one);
        ctx.add(a2, i2, one);
        ctx.add(b2, i2, -one);
        // v1 − cos·v2 + j·z0·sin·i2 = 0
        ctx.add(i1, a1, one);
        ctx.add(i1, b1, -one);
        ctx.add(i1, a2, C64::real(-c));
        ctx.add(i1, b2, C64::real(c));
        ctx.add(i1, i2, C64::imag(self.z0 * s));
        // i1 − j·sin/z0·v2 + cos·i2 = 0
        ctx.add(i2, i1, one);
        ctx.add(i2, a2, C64::imag(-s / self.z0));
        ctx.add(i2, b2, C64::imag(s / self.z0));
        ctx.add(i2, i2, C64::real(c));
    }

    fn accept(&mut self, ctx: &Accept) {
        if self.history.is_empty() {
            let s = self.s;
            let st = &ctx.state0[s..s + 4];
            self.history.push([0.0, st[0], st[1], st[2], st[3]]);
        }
        let [v1, i1, v2, i2] = self.ports(ctx.x);
        self.history.push([ctx.time, v1, i1, v2, i2]);
        // Later loads ask for times after `time − td`: keep the last
        // point at or before it, and everything after.
        let keep = self.history.partition_point(|p| p[0] <= ctx.time - self.td);
        if keep > 1 {
            self.history.drain(..keep - 1);
        }
    }

    fn max_step(&self) -> f64 {
        self.td
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_needs_a_positive_impedance_and_delay() {
        assert!(Line::new("t1", 1, 0, 2, 0, 0.0, 1e-9).is_err());
        assert!(Line::new("t1", 1, 0, 2, 0, 50.0, -1e-9).is_err());
        assert!(Line::new("t1", 1, 0, 2, 0, f64::NAN, 1e-9).is_err());
        let t = Line::new("t1", 1, 0, 2, 0, 50.0, 1e-9).unwrap();
        assert_eq!((t.branches(), t.states(), t.max_step()), (2, 4, 1e-9));
    }

    #[test]
    fn the_history_interpolates_and_keeps_only_a_delays_worth() {
        let mut t = Line::new("t1", 1, 0, 2, 0, 50.0, 1.0).unwrap();
        t.set_branches(3);
        let start = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(t.at(-0.5, start), start);
        for k in 1..=10 {
            let time = k as f64 * 0.5;
            let x = [0.0, time, 0.0, 0.0, 0.0];
            t.accept(&Accept {
                time,
                x: &x,
                state0: &start,
            });
        }
        // Points at 4, 4.5 and 5 remain: 4 is the last at or before 5 − 1.
        assert_eq!(t.history_len(), 3);
        let p = t.at(4.25, start);
        assert!((p[0] - 4.25).abs() < 1e-15, "{p:?}");
    }
}
