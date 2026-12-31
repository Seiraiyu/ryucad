//! What the hole rules are told of a part: each hole as it was measured,
//! and each place that couldn't be.

use ryukei::interval::Interval;
use std::collections::BTreeMap;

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

/// Why an inward curved wall isn't taken for a hole's. A wall that is none
/// of these is a hole's or [`Unsure`]. Only what is proven is let go
/// without a word: for the rest a drill may have made the wall, so each
/// rule says that it didn't judge it ([`Passed::said`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Passed {
    /// A hole feature made it, and its hole is judged by its size.
    Feature,
    /// A cone of 60 degrees or more: a drill's point, a countersink or a
    /// chamfer.
    Point,
    /// A ball, or a ring or a rolled fillet that bends too much over its
    /// own length to be a drill's.
    NotStraight,
    /// It and the walls like it that it touches turn by less than three
    /// degrees.
    Flat,
    /// A free-form wall that isn't straight along any line.
    Bent,
    /// It and the walls on its axis fit in half a turn: a rounded corner,
    /// or a slot's end.
    HalfTurn,
    /// There is material between most of it and its axis: a curved slot's
    /// side, or the outer side of an engraved letter's bowl.
    Curved,
    /// With the walls it touches it goes more than half a turn round, but
    /// no circle holds that much of it, as one would a drilled wall, and it
    /// is shallower than it is wide or far from round: a letter's side, or
    /// an oval pocket's.
    NotRound,
    /// A free-form round pocket, whole, with a flat floor and shallower
    /// than it is wide: an engraved dot, or the inside of a raised `o`. A
    /// drill leaves a point, and a bore cut open isn't whole.
    Recess,
}

impl Passed {
    /// What each rule says of the walls let go for this reason; none where
    /// it is proven that no drill's depth or size is in question.
    pub fn said(self) -> Option<&'static str> {
        match self {
            Passed::Feature
            | Passed::Point
            | Passed::NotStraight
            | Passed::Flat
            | Passed::Curved => None,
            Passed::HalfTurn => {
                Some("a round wall of half a turn or less is taken for a corner or a slot's end")
            }
            Passed::NotRound => Some(
                "an opening that is shallow or far from round, and on no one circle, isn't taken for a drilled hole",
            ),
            Passed::Bent => {
                Some("a free-form wall that isn't straight isn't taken for a drilled hole's")
            }
            Passed::Recess => Some("a shallow round pocket with a flat floor isn't a drilled hole"),
        }
    }
}

/// A part's holes.
#[derive(Clone, Debug, Default)]
pub struct Holes {
    pub holes: Vec<Hole>,
    pub unsure: Vec<Unsure>,
    /// The inward curved walls that aren't holes', each with the rule that
    /// says so.
    pub passed: Vec<(String, Passed)>,
    /// How many places were let go for each reason that isn't proof, walls
    /// that touch taken as one.
    pub counted: BTreeMap<Passed, usize>,
}

impl Holes {
    /// Another solid's added to these.
    pub fn join(&mut self, o: Holes) {
        self.holes.extend(o.holes);
        self.unsure.extend(o.unsure);
        self.passed.extend(o.passed);
        for (why, n) in o.counted {
            *self.counted.entry(why).or_default() += n;
        }
    }
}

impl Facts {
    /// Another solid's added to these.
    pub fn join(&mut self, o: Facts) {
        self.holes.join(o.holes);
        self.corners.corners.extend(o.corners.corners);
        self.corners.unsure.extend(o.corners.unsure);
        self.corners.spared.extend(o.corners.spared);
        let crate::gap::Gaps {
            gaps,
            unsure,
            passed,
            places,
        } = o.gaps;
        self.gaps.gaps.extend(gaps);
        self.gaps.unsure.extend(unsure);
        for (why, n) in passed {
            *self.gaps.passed.entry(why).or_default() += n;
        }
        for (why, all) in places {
            self.gaps.places.entry(why).or_default().extend(all);
        }
    }
}

/// Everything a part's rules read.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub holes: Holes,
    pub corners: crate::corner::Corners,
    pub gaps: crate::gap::Gaps,
}
