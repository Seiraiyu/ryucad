//! The automatic stop of a testbench's transient (22.E, #1537 item 4):
//! `ryu_spice::analysis::Until` over the testbench's measures and
//! probes. It stops at a print point after which every measure on the
//! analysis has a value, and every probe has stayed, for the last
//! quarter of the time since the last source breakpoint, within 0.1 %
//! of its range so far, the window reaching back to the last accepted
//! point at or before its start. A probe that hasn't moved yet is never
//! settled while a source has a breakpoint ahead, so a delayed stimulus
//! is waited for. It is decided on the engine's accepted
//! points alone, so the stop is the same everywhere.

use super::bench::Bench;
use super::circuit::{Built, Vector};
use super::measure::{self, Data};
use crate::id::Id;
use ryu_spice::analysis::{Partial, Until};

/// A probe's spread allowed over the window: 0.1 % of its range so far.
pub const SETTLED: f64 = 1e-3;

/// The rule for analysis `analysis` of `b`, built as `built`.
pub struct Settle<'a> {
    pub b: &'a Bench,
    pub built: &'a Built,
    pub analysis: Id,
}

impl Settle<'_> {
    fn column(&self, at: &Partial, v: &Vector) -> Option<Vec<f64>> {
        match v {
            Vector::Ground => Some(vec![0.0; at.x.len()]),
            Vector::Named(n) => at.column(n),
        }
    }

    fn probe(&self, at: &Partial, id: &Id) -> Option<Vec<f64>> {
        let (_, v) = self.built.probes.iter().find(|(p, _)| p == id)?;
        self.column(at, v)
    }
}

/// The least and greatest of `values`.
fn span(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
        (l.min(v), h.max(v))
    })
}

impl Until for Settle<'_> {
    fn stop(&mut self, at: &Partial) -> bool {
        if at.time <= at.since {
            return false;
        }
        let from = at.time - (at.time - at.since) / 4.0;
        // Every probe the bench reads, settled.
        for (_, v) in &self.built.probes {
            let Some(y) = self.column(at, v) else {
                return false;
            };
            let (lo, hi) = span(y.iter().copied());
            // A probe that hasn't moved yet isn't settled while a source
            // has a breakpoint ahead: it may be waiting for a delayed
            // stimulus (PR #1965's review). One that never moves runs
            // to `max`, and says so.
            if hi <= lo && at.ahead.is_some() {
                return false;
            }
            // The window from the last accepted point at or before its
            // start: the engine's steps are sparse, and a window of one
            // point would read as settled.
            let first = at.x.iter().rposition(|t| *t <= from).unwrap_or(0);
            let (wl, wh) = span(y[first..].iter().copied());
            if wh - wl > SETTLED * (hi - lo) {
                return false;
            }
        }
        self.b
            .measures
            .iter()
            .filter(|m| m.analysis == self.analysis)
            .all(|m| {
                let Some(of) = self.probe(at, &m.of) else {
                    return false;
                };
                let r = m
                    .reference
                    .as_ref()
                    .and_then(|r| self.probe(at, r))
                    .map(Data::Real);
                measure::compute(self.b, m, at.x, &Data::Real(of), r.as_ref()).is_ok()
            })
    }
}
