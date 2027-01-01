//! What a rule says of one place, and what a part is told of one cause.

use crate::verdict::{Bound, Verdict};
use ryukei::interval::Interval;

/// How a shop means a limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// It won't make a part past it.
    Least,
    /// It advises against it.
    Advised,
}

/// Worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
}

/// The limit something was judged by.
#[derive(Clone, Copy, Debug)]
pub struct Judged {
    /// Which of the check's limits it is, in the profile's order.
    pub index: usize,
    pub level: Level,
    pub bound: Bound,
    /// At the place that was measured.
    pub value: Interval,
}

/// One rule's answer for one place.
#[derive(Clone, Debug)]
pub struct Raw {
    pub rule: &'static str,
    pub verdict: Verdict,
    /// Why it can't be said; empty for the other verdicts.
    pub reason: String,
    /// The features that made the place.
    pub features: Vec<String>,
    /// The stable names of what was measured: faces, or a hole.
    pub members: Vec<String>,
    /// The one judged first, then those its limit reads, metres.
    pub measured: Vec<(&'static str, Interval)>,
    pub limit: Option<Judged>,
    /// No tool of the process can make it, whatever the profile says.
    pub impossible: bool,
    /// Its depth is a tool's reach from each of two sides.
    pub each_side: bool,
    pub at: Option<[f64; 3]>,
}

/// One cause, however many places it shows in.
#[derive(Clone, Debug)]
pub struct Finding {
    pub rule: &'static str,
    pub verdict: Verdict,
    pub severity: Severity,
    pub reason: String,
    pub features: Vec<String>,
    /// How many places.
    pub count: usize,
    /// Every place's names, sorted, each once.
    pub members: Vec<String>,
    /// The worst place's measurements and limit.
    pub measured: Vec<(&'static str, Interval)>,
    pub limit: Option<Judged>,
    /// No tool of the process can make it, whatever the profile says.
    pub impossible: bool,
    /// Its depth is a tool's reach from each of two sides.
    pub each_side: bool,
    /// The first place, by name.
    pub at: Option<[f64; 3]>,
}
