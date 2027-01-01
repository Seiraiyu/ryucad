//! Which way a body's edge bends (ryumfg 1.B): the blends' certified
//! reading of it, for any edge, with a refusal where that one assumes.

use crate::blend::convex::{self, Bend, BendFail};
use crate::topo::{Body, EdgeId};

/// Which way an edge's two faces fold, seen from outside the body (on a
/// sheet, from the side its faces' normals point to).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeBend {
    /// Away from each other all along it: a block's edge. Certified.
    Convex,
    /// Towards each other all along it: a pocket's corner. Certified.
    Concave,
    /// They run on into each other: tangent within the edge's tolerance at
    /// every one of 17 places along it.
    Smooth,
}

/// Why [`edge_bend`] doesn't say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BendRefusal {
    /// It isn't a live edge of the body.
    NotAnEdge,
    /// It isn't between two faces: a sheet's rim.
    Open,
    /// It isn't drawn on both its faces.
    NoPcurve,
    /// It bends differently along its length: both ways, or one way and
    /// smooth in places.
    Changes,
    /// Rounding leaves a stretch of it open: the crossing itself, where it
    /// changes between the places looked at, is one.
    Uncertain,
}

/// How `body`'s `edge` bends.
pub fn edge_bend(body: &Body, edge: EdgeId) -> Result<EdgeBend, BendRefusal> {
    if body.edge(edge).is_none() {
        return Err(BendRefusal::NotAnEdge);
    }
    let fins: Vec<_> = body.edge_fins(edge).collect();
    if fins.len() != 2 {
        return Err(BendRefusal::Open);
    }
    if fins.iter().any(|&f| body.fins[f].pcurve.is_none()) {
        return Err(BendRefusal::NoPcurve);
    }
    match convex::bend(body, edge) {
        Ok(Bend::Convex) => Ok(EdgeBend::Convex),
        Ok(Bend::Concave) => Ok(EdgeBend::Concave),
        // That is smooth somewhere.
        Ok(Bend::Smooth) if convex::smooth_along(body, edge) => Ok(EdgeBend::Smooth),
        Ok(Bend::Smooth) | Err(BendFail::Changes) => Err(BendRefusal::Changes),
        Err(BendFail::Uncertain) => Err(BendRefusal::Uncertain),
    }
}
