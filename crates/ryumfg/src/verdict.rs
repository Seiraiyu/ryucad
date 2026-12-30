//! The three verdicts, and the one place a measurement meets a limit.

use ryukei::interval::Interval;

/// A measurement within this of a limit is at it, and at it is clear:
/// people and agents design to a shop's limit. The kernel's resolution.
pub const ALLOWANCE: f64 = ryukei::tol::LINEAR_RESOLUTION;

/// Worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Verdict {
    Fault,
    /// The bounds hold the limit, or something wasn't measured.
    CannotSay,
    Clear,
}

/// Which side of the limit is sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bound {
    /// At least the limit.
    Min,
    /// At most the limit.
    Max,
}

/// Whether what was measured meets the limit, for every value either may
/// have.
pub fn judge(measured: Interval, limit: Interval, bound: Bound) -> Verdict {
    // How far short: everything it may be is at most zero when it meets.
    let short = match bound {
        Bound::Min => limit - measured,
        Bound::Max => measured - limit,
    };
    if short.hi() <= ALLOWANCE {
        Verdict::Clear
    } else if short.lo() > ALLOWANCE {
        Verdict::Fault
    } else {
        Verdict::CannotSay
    }
}
