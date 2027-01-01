//! What the corner rule is told of a part: each inner corner, with the ways
//! a tool could come at it.

use crate::hole::Unsure;
use ryukei::interval::Interval;
use std::collections::BTreeMap;

/// Whether a straight tool can come along an inner edge from outside the
/// part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    Open,
    /// The part is in the way at both ends, for a tool however thin.
    Closed,
    /// It can't be told.
    Unsure,
}

/// One inner edge of a corner. A tool that comes along it leaves its own
/// radius there.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    /// The features whose faces it is or lies between.
    pub features: Vec<String>,
    /// Its rounded faces, or the sharp edges it is.
    pub members: Vec<String>,
    pub at: [f64; 3],
    /// 0 for a sharp one.
    pub radius: Interval,
    /// How far along it a tool has to reach.
    pub depth: Interval,
    /// Its pieces are cut from both its ends, with air between, and `depth`
    /// is the longer reach of the two.
    pub each_side: bool,
    pub access: Access,
}

/// Where three inner edges meet, or an inner edge of an opening right
/// through, which has one way.
#[derive(Clone, Debug, PartialEq)]
pub struct Corner {
    /// Never empty.
    pub ways: Vec<Way>,
}

/// Why an inner edge or an inward curved wall isn't judged as a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Spared {
    /// It is a hole's, and the hole rules' to judge.
    Hole,
    /// It is in no corner and round no opening: a step's edge, or a boss's
    /// foot.
    Aside,
    /// It isn't straight, or it isn't smooth with the walls beside it, so
    /// it isn't a corner's rounding.
    Curved,
}

impl Spared {
    /// What the rule says of them; none where another rule judges them.
    pub fn said(self) -> Option<&'static str> {
        match self {
            Spared::Hole => None,
            Spared::Aside => Some("an inner edge that is in no closed corner isn't judged"),
            Spared::Curved => {
                Some("a curved inner wall that isn't a corner's rounding isn't judged as one")
            }
        }
    }
}

/// A part's inner corners.
#[derive(Clone, Debug, Default)]
pub struct Corners {
    pub corners: Vec<Corner>,
    pub unsure: Vec<Unsure>,
    /// The inner edges and inward curved walls that are in no corner, each
    /// with why.
    pub spared: Vec<(String, Spared)>,
}

impl Corners {
    /// How many were spared for each reason the rule has to say.
    pub fn counted(&self) -> BTreeMap<Spared, usize> {
        let mut out = BTreeMap::new();
        for (_, why) in &self.spared {
            if why.said().is_some() {
                *out.entry(*why).or_default() += 1;
            }
        }
        out
    }
}
