//! What the hole rules are told of a part: each hole as it was measured,
//! and each place that couldn't be.

use ryukei::interval::Interval;

/// A hole's thread, as far as it is known.
#[derive(Clone, Debug, PartialEq)]
pub enum Thread {
    None,
    /// A round hole no hole feature made, as an imported body's.
    Unknown,
    /// A taper pipe thread, or one with no nominal diameter: its depth is
    /// its standard's, and no profile's limits are for it.
    NotCovered,
    Known {
        /// Its nominal (major) diameter, metres.
        nominal: Interval,
        /// How much of the finished wall it covers.
        length: Interval,
        plain: Plain,
    },
}

/// The hole below its thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plain {
    /// It goes through, so there is no bottom for a tap to reach.
    Through,
    /// How much wall is left below the thread, metres.
    Below(Interval),
    /// It can't be told whether it goes through.
    Unsure,
}

/// One hole, metres.
#[derive(Clone, Debug)]
pub struct Hole {
    pub features: Vec<String>,
    /// Its reference, or its wall's faces when no feature made it.
    pub members: Vec<String>,
    pub at: [f64; 3],
    pub diameter: Interval,
    /// The drilled wall's length along its axis, right through where it
    /// goes through. A counterbore above it and a drill's point aren't
    /// counted.
    pub depth: Interval,
    /// Why the depth's bounds are far apart, when they are.
    pub doubt: Option<&'static str>,
    pub thread: Thread,
}

/// Something that can't be judged.
#[derive(Clone, Debug)]
pub struct Unsure {
    pub reason: String,
    pub features: Vec<String>,
    pub members: Vec<String>,
    pub at: Option<[f64; 3]>,
    /// Whether it is a whole solid, whose holes aren't known at all, not
    /// one wall.
    pub whole: bool,
}

/// A part's holes.
#[derive(Clone, Debug, Default)]
pub struct Holes {
    pub holes: Vec<Hole>,
    pub unsure: Vec<Unsure>,
}
