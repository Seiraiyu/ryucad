//! What the slot rule is told of a part: each narrow gap between its faces,
//! and each that couldn't be measured.

use crate::hole::Unsure;
use ryukei::interval::Interval;
use std::collections::BTreeMap;

/// Faces of one body that face each other across less than was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub features: Vec<String>,
    /// Both sides' faces.
    pub members: Vec<String>,
    /// Halfway across, where it is narrowest.
    pub at: [f64; 3],
    /// The widest tool that goes between them there.
    pub width: Interval,
    /// How far apart its sides are there, metres, when that is less.
    pub straight: Option<f64>,
    /// How far apart its sides' outward normals are and how far the way
    /// across is off the worse of the two, degrees, when nowhere found are
    /// they 120 and 60: it is reported for its room of 2 degrees.
    pub lean: Option<[f64; 2]>,
}

/// A part's narrow gaps.
#[derive(Clone, Debug, Default)]
pub struct Gaps {
    pub gaps: Vec<Gap>,
    pub unsure: Vec<Unsure>,
    /// Narrow places that aren't slots, by why, with how many.
    pub passed: BTreeMap<&'static str, usize>,
    /// Where those are that somebody should look at, by why.
    pub places: BTreeMap<&'static str, Vec<Place>>,
}

/// One of the places counted as not judged that is worth a look.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub members: Vec<String>,
    pub at: [f64; 3],
}
