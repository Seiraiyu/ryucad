//! What a run is asked for and what it answers (ryueda 12.B): the
//! analyses, and waveforms with the run's log.

use crate::core::C64;

#[derive(Clone, Debug, PartialEq)]
pub enum Analysis {
    Op,
    Dc(DcSweep),
    Ac(AcSweep),
    Tran(TranSpec),
}

/// A DC sweep of an independent source's value (by its flat name) or of
/// a parameter, optionally nested in a second sweep.
#[derive(Clone, Debug, PartialEq)]
pub struct DcSweep {
    pub what: String,
    /// `what` is a `.param` rather than a source.
    pub param: bool,
    pub start: f64,
    pub stop: f64,
    pub step: f64,
    /// The outer sweep, run once per point of its own.
    pub outer: Option<Box<DcSweep>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcScale {
    Dec,
    Oct,
    Lin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AcSweep {
    pub scale: AcScale,
    /// Points per decade or octave, or in all for `Lin`.
    pub points: u64,
    pub start: f64,
    pub stop: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranSpec {
    /// The printing step, which also sets sources' default edges.
    pub step: f64,
    pub stop: f64,
    /// Points before it are solved but not answered.
    pub start: f64,
    pub max_step: Option<f64>,
    /// Start from the elements' `ic` values instead of an operating point.
    pub uic: bool,
}

/// How a run went: every Newton iteration, each continuation tried (in
/// order: `gmin`, `source`), and the transient's steps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunLog {
    pub iterations: u64,
    pub continuations: Vec<String>,
    pub accepted: u64,
    pub rejected: u64,
}

/// A run's answer: the scale (`time`, `frequency`, a swept source's or
/// parameter's name; empty for an operating point) and every node's
/// voltage (`v(<node>)`) and branch's current (`i(<element>)`), in the
/// order of the unknowns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waveforms {
    pub analysis: &'static str,
    pub scale: String,
    pub x: Vec<f64>,
    pub real: Vec<(String, Vec<f64>)>,
    pub complex: Vec<(String, Vec<C64>)>,
    pub log: RunLog,
}

impl Waveforms {
    /// A real vector by name (`v(out)`, `i(v1)`), case-insensitively.
    pub fn real(&self, name: &str) -> Option<&[f64]> {
        self.real
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_slice())
    }

    pub fn complex(&self, name: &str) -> Option<&[C64]> {
        self.complex
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_are_found_by_name_whatever_the_case() {
        let w = Waveforms {
            analysis: "op",
            real: vec![("v(out)".into(), vec![1.5])],
            complex: vec![("v(in)".into(), vec![C64::new(0.0, 1.0)])],
            ..Waveforms::default()
        };
        assert_eq!(w.real("V(OUT)"), Some(&[1.5][..]));
        assert_eq!(w.complex("v(in)").map(|v| v[0].im), Some(1.0));
        assert_eq!(w.real("v(in)"), None);
    }
}
