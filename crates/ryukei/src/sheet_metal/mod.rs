//! Sheet metal: recognizing a solid as sheet metal, and unfolding it.
//!
//! [`recognize`] reads any solid, built here or healed from a file, as a
//! sheet-metal part: its thickness, its flanges (rigid pieces between two
//! parallel planar sides `t` apart, holding anything certified to lie
//! between their planes), its bends (pairs of coaxial cylinders of radii
//! `r` and `r + t`, joined tangentially to two flanges along lines parallel
//! to their axis) and how they join. Where it isn't one, it says exactly
//! why, naming the faces ([`crate::SheetMetalError`]).
//!
//! [`unfold`] maps a recognized body face for face onto its flat: the same
//! faces, loops, edges and vertices with the same names, each `Modified`
//! in the journal, on new geometry. Flanges move rigidly; each unfolded
//! bend's region maps by its strip map, a point at angle `φ` from the
//! bend's start, `ρ` from its axis and `y` along it going to
//! `(φ · ba / θ, ρ - r, y)` in the strip, where `ba` is the developed
//! length the caller's [`Allowance`] gives. Bend lines stay as edges
//! between coplanar faces. Beside the flat solid it returns a
//! [`FlatPattern`] of exact plane curves and a [`FlatMap`], what refolding
//! needs.
//!
//! [`redraw`] draws the pattern of a flat cut since it was unfolded, seen
//! as the unfold's pattern saw it.
//!
//! [`flange`] adds bends and flanges on straight sheet edges: each
//! [`EdgeFlange`] is a bend (a revolve of the sheet's section about the
//! bend's axis) and a flange (an extrude of its end section), with the
//! base cut back by its position's trim and its reliefs, all exact sweeps
//! applied in two booleans (cut, then unite). The result must recognize as
//! sheet metal again, each new bend where it was planned.
//!
//! Everything either decides comes from closed forms, certified
//! enclosures and [`crate::tol`]; nothing is built until every image has
//! been found.

mod bends;
mod cells;
pub(crate) mod curve2;
mod cuts;
mod flange;
mod flanges;
mod form;
mod graph;
mod imprint;
mod pairs;
mod pattern;
mod radial;
mod recognize;
mod refold;
mod regions;
mod shape;
mod slab;
mod unfold;

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
pub(crate) use form::tools::end_faces as end_faces_of;
#[cfg(test)]
pub(crate) use form::tools::glue_fixture;

pub use flange::{bend_ends, flange, flange_with, notch_key};
pub use form::{
    CouldOpen, bead_end_axes, bead_lead_outs, could_open, cut_key, form, form_footprint, form_loop,
    form_outline, form_renamed, form_tools, forms_made, pilot_radius,
};

pub use pattern::{BendLine, FlatPattern, PatternLoop, PatternSegment, redraw, redraw_with};
pub use recognize::{recognize, recognize_with};
pub use refold::refold;
pub use unfold::{blocked_ends, unfold};

use crate::geom::{Frame, Plane, Rigid};
use crate::name::{Journal, Name};
use crate::topo::Body;

/// The tolerance recognition judges thickness, radii and walls within,
/// when the caller gives none: a tenth of a micron, wide enough for a
/// healed file written to six decimals in millimetres.
pub const DEFAULT_TOLERANCE: f64 = 1e-7;

/// How closely recognition holds geometry to sheet metal's rules. The
/// tolerance is never taken below [`crate::tol::LINEAR_RESOLUTION`], and
/// each comparison adds the tolerances of the edges and vertices
/// involved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetOptions {
    pub tolerance: f64,
}

impl Default for SheetOptions {
    fn default() -> Self {
        Self {
            tolerance: DEFAULT_TOLERANCE,
        }
    }
}

/// A body read as sheet metal.
#[derive(Clone, PartialEq)]
pub struct SheetModel {
    pub thickness: f64,
    /// The tolerance it was recognized within: what unfolding adds to an
    /// edge of a wall recognition accepted as radial within it.
    pub tolerance: f64,
    /// By name.
    pub flanges: Vec<Flange>,
    /// By name.
    pub bends: Vec<Bend>,
    /// The flange unfolding holds still when the caller names none: the
    /// one holding the least-named side face.
    pub fixed: usize,
    /// The first loop the flanges and bends make, if they make one. A body
    /// with a loop is recognized, but can't be unfolded.
    pub cycle: Option<Cycle>,
    /// The forms set aside (ryucad 42.B), by name, each with the flange
    /// it moves with.
    pub forms: Vec<FormIn>,
}

/// The derived text, with `forms` written only when there are some: the
/// golden sections hash a model's `Debug` text.
impl core::fmt::Debug for SheetModel {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut d = f.debug_struct("SheetModel");
        d.field("thickness", &self.thickness)
            .field("tolerance", &self.tolerance)
            .field("flanges", &self.flanges)
            .field("bends", &self.bends)
            .field("fixed", &self.fixed)
            .field("cycle", &self.cycle);
        if !self.forms.is_empty() {
            d.field("forms", &self.forms);
        }
        d.finish()
    }
}

impl SheetModel {
    /// Whether the bends join the flanges as a tree, so it unfolds.
    pub fn is_tree(&self) -> bool {
        self.cycle.is_none()
    }

    /// The bend of this name.
    pub fn bend(&self, name: Name) -> Option<&Bend> {
        self.bends.iter().find(|b| b.name == name)
    }
}

/// Flanges and bends joined in a loop: its bends, sorted, and the inner and
/// outer faces of the bend that closes it, sorted, where a rip would open
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cycle {
    pub bends: Vec<Name>,
    pub faces: Vec<Name>,
}

/// A rigid piece of sheet between two parallel planes.
#[derive(Clone, Debug, PartialEq)]
pub struct Flange {
    /// The least name among its side faces.
    pub name: Name,
    /// Every face of the piece, sides included, sorted. Walls shared with
    /// bends (the faces square to a bend's axis) are the bends'.
    pub faces: Vec<Name>,
    /// Its two sides, the one whose plane comes first in name order first.
    pub sides: [Side; 2],
}

/// One side of a flange: its plane, whose frame's `z` is the side's
/// outward normal, and the faces on it, sorted.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub plane: Plane,
    pub faces: Vec<Name>,
}

/// Which way a bend folds, seen in the flat from the side away from the
/// first bend's centre (the side [`FlatPattern`] draws): `Up` towards the
/// viewer, `Down` away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BendDirection {
    Up,
    Down,
}

/// A cylindrical bend between two flanges.
#[derive(Clone, Debug, PartialEq)]
pub struct Bend {
    /// The least name among its inner and outer faces.
    pub name: Name,
    /// Its faces on the inner cylinder (radius `r`), sorted.
    pub inner: Vec<Name>,
    /// Its faces on the outer cylinder (radius `r + t`), sorted.
    pub outer: Vec<Name>,
    /// The other faces meeting it: planes square to its axis, planes
    /// through it and radial walls, sorted.
    pub walls: Vec<Name>,
    /// On the axis: `z` along it, `x` towards the bend line on
    /// `flanges[0]`, so the bend's angle runs from 0 there to `angle` at
    /// `flanges[1]`'s.
    pub axis: Frame,
    /// The inner radius `r`.
    pub radius: f64,
    /// Its angle `θ`, in `(0, π]`.
    pub angle: f64,
    /// The flange nearer [`SheetModel::fixed`] first.
    pub flanges: [usize; 2],
    /// Its bend-line edges on each flange's side, as `flanges` orders
    /// them, sorted.
    pub lines: [Vec<Name>; 2],
    pub direction: BendDirection,
}

/// How long a bend's region is in the flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Allowance {
    /// The neutral radius is `r + k t`, with `k` in `[0, 1]`: the developed
    /// length is `θ (r + k t)`.
    KFactor(f64),
    /// The developed length itself, positive.
    Length(f64),
}

impl Allowance {
    /// The developed length for a bend of inner radius `r` and angle `θ`
    /// in sheet of thickness `t`, or `None` when the allowance is out of
    /// range.
    pub fn length(self, r: f64, t: f64, theta: f64) -> Option<f64> {
        let ba = match self {
            Self::KFactor(k) => {
                if !(0.0..=1.0).contains(&k) {
                    return None;
                }
                theta * (r + k * t)
            }
            Self::Length(ba) => ba,
        };
        (ba.is_finite() && ba >= crate::tol::LINEAR_RESOLUTION).then_some(ba)
    }
}

/// What to unfold and how far.
#[derive(Clone, Debug, PartialEq)]
pub struct UnfoldSpec {
    /// A side face of the flange to hold still, by name; else
    /// [`SheetModel::fixed`].
    pub fixed: Option<Name>,
    /// The bends to unfold, by name; `None` unfolds them all. A bend left
    /// folded is carried rigidly with the flange beyond it.
    pub bends: Option<Vec<Name>>,
    /// Every bend's allowance, unless `overrides` names it.
    pub allowance: Allowance,
    pub overrides: Vec<(Name, Allowance)>,
}

impl UnfoldSpec {
    /// Every bend unfolded about the default flange with one allowance.
    pub fn all(allowance: Allowance) -> Self {
        Self {
            fixed: None,
            bends: None,
            allowance,
            overrides: Vec::new(),
        }
    }
}

/// An unfolded body, its journal, its flat pattern and what refolding
/// needs.
#[derive(Clone, Debug)]
pub struct Unfolded {
    pub body: Body,
    pub journal: Journal,
    pub pattern: FlatPattern,
    pub map: FlatMap,
}

/// How a flat was made from its folded body, by name only, so it stays
/// valid after the flat has been cut. It has a codec
/// ([`crate::codec::encode_flat_map`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FlatMap {
    pub thickness: f64,
    /// Each unfolded bend's strip, in the order unfolding met them.
    pub strips: Vec<Strip>,
    /// Each flange's motion from its folded place to its flat one, by
    /// name.
    pub flanges: Vec<(Name, Rigid)>,
}

/// An unfolded bend's region in the flat.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub bend: Name,
    /// The flange nearer the fixed one, and the other, by name.
    pub near: Name,
    pub far: Name,
    /// The bend's axis frame where it is folded ([`Bend::axis`]).
    pub axis: Frame,
    /// The strip in the flat: its origin on the inner side at the near
    /// bend line, `x` across the strip (its bend lines at `x = 0` and
    /// `x = length`), `y` along the axis and `z` through the sheet (the
    /// sides at `z = 0` and `z = thickness`).
    pub frame: Frame,
    pub radius: f64,
    pub angle: f64,
    /// The developed length.
    pub length: f64,
    /// How far the strip runs along its frame's `y`: the bend's extent
    /// along its axis. Refolding cuts the flat at the bend lines only
    /// over it.
    pub span: [f64; 2],
    pub allowance: Allowance,
}

/// A bend and a flange to add on a straight edge of a flange: the edge
/// between one of its sides and a wall square to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeFlange {
    /// The edge, by name.
    pub edge: Name,
    /// The flange side the edge bounds, by name, when the caller wants to
    /// say which: it must be one of the edge's faces. The flange folds
    /// towards that side's outward normal, the bend's inner radius on it.
    pub side: Option<Name>,
    /// The bend's angle, in `(0, π]`.
    pub angle: f64,
    /// The flange's length, measured as `measured` says.
    pub length: f64,
    pub measured: Measure,
    /// The bend's inner radius, positive.
    pub radius: f64,
    pub position: FlangePosition,
    /// How far the flange stops short of the edge's start and end vertex,
    /// each at least 0.
    pub setbacks: [f64; 2],
    /// The relief at the edge's start and end: cut only where the bend
    /// cuts into the base beside material left by a setback, and needed
    /// there.
    pub reliefs: [Relief; 2],
}

/// Where a flange's length is measured from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Measure {
    /// From the outer mould line: where the base's and the flange's outer
    /// sides would meet, `(r + t) tan(θ / 2)` before the bend's end. Angles
    /// under a half turn only.
    OuterMould,
    /// From the inner mould line, `r tan(θ / 2)` before the bend's end.
    /// Angles under a half turn only.
    InnerMould,
    /// From the bend's end: the flange's straight length.
    Tangent,
}

/// Where a flange's bend sits against the edge it is made on, as in
/// SolidWorks and Onshape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FlangePosition {
    /// The base is cut back by `r + t`, so a square flange's outer side is
    /// flush with the wall the edge bounded.
    MaterialInside,
    /// The base is cut back by `r`, so a square flange's inner side is
    /// flush with that wall.
    MaterialOutside,
    /// Nothing is cut: the bend starts at the wall.
    BendOutside,
}

/// A bend relief: a cut through the base beside one end of a bend, from
/// the wall to `depth` past the bend line, `width` wide, beside the end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Relief {
    None,
    Rectangular {
        width: f64,
        depth: f64,
    },
    /// A rectangle ending in a half circle `width` across, its farthest
    /// point `depth` past the bend line (`depth` at least half `width`).
    Obround {
        width: f64,
        depth: f64,
    },
    /// A slit `width` wide reaching the bend line.
    Tear {
        width: f64,
    },
}

/// What to refold.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RefoldSpec {
    /// The strips to fold, by their bends' names; `None` folds them all.
    /// A strip left flat is carried rigidly with the flange before it.
    pub bends: Option<Vec<Name>>,
}

/// A form pressed into a sheet-metal solid (ryucad 42.B): its name (its
/// place's key) and its faces' names. Recognition sets these faces aside
/// and gives the form to the flange it borders; unfolding moves them
/// with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub name: Name,
    pub faces: Vec<Name>,
    /// Its open faces (ryucad 45.A): the end faces the union merged into
    /// the flange's thickness wall where the form runs out through it.
    /// Recognition reads each as that wall; empty for a closed form.
    pub open: Vec<Name>,
}

/// One form to press: `key` keys its piece (and, derived, its cut) and
/// names the form; `frame`'s origin lies on a flange's side, its `z` that
/// side's outward normal and its `x` the form's length; the form stands
/// out along `z` (`up`) or `-z`.
#[derive(Clone, Debug, PartialEq)]
pub struct FormSpec {
    pub key: Name,
    pub frame: Frame,
    pub up: bool,
    pub shape: FormShape,
    /// The inner radius of its bends.
    pub radius: f64,
    /// A path or region form's path or loop, as plane segments in
    /// `frame`'s xy plane (lines and arcs, G1); empty for point forms.
    pub chain: Vec<crate::sweep::Segment>,
    /// A region form's open stretches (ryucad 45.A): indices into `chain`
    /// of lines lying on a flange's thickness wall, carrying no ramp.
    /// Empty for every other form.
    pub open: Vec<usize>,
}

/// Which long side of a one-sided form is lanced open, seen from its
/// sketched side: `Left` is its frame's `y` (`z × x`, left of its
/// length), `Right` its `-y` (ryucad 42.C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenSide {
    Left,
    Right,
}

/// How a bead's end is closed (ryucad 45.A, 45.B).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BeadEnd {
    /// Its half section turned half a turn about the path's end (42.D).
    #[default]
    Round,
    /// No end: the path's end lies on a flange's thickness wall, square
    /// to it, and the bead runs out through that wall.
    Open,
    /// Square in plan (ryucad 45.B): the half section turned a quarter
    /// turn, extruded across the end and mitred to the side walls on the
    /// two vertical planes at 45 deg through the path's end.
    Square,
    /// A flat bead's floor rising to the sheet up an inclined plane over
    /// `run` along the path (ryucad 45.B), its side walls running on to
    /// meet it in straight creases.
    Ramp { run: f64 },
}

/// A bead's cross-section (ryucad 42.D).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeadProfile {
    /// A crown arc between root fillets.
    Round,
    /// A floor between 45 deg walls.
    Flat,
}

/// A form's shape and sizes, in metres and radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FormShape {
    /// A strip pressed out between two lances along `x`: `length`
    /// between its ramps' roots (mould lines on the sketched side),
    /// `width` across, `height` to the top's mould line, each ramp
    /// running `run` along `x`; the lances `kerf` wide. `open` none:
    /// lanced on both long sides; else lanced only on that side, the
    /// other closed by a cheek `t` thick (ryucad 42.C).
    LancedBridge {
        length: f64,
        width: f64,
        height: f64,
        run: f64,
        kerf: f64,
        open: Option<OpenSide>,
    },
    /// A round dimple: `diameter` at its mouth (mould line on the
    /// sketched side), `depth` to its floor's mould line, `angle` its
    /// walls' included angle (`π / 2` for a 90 deg countersink), and a
    /// pierced `hole` in its floor.
    Dimple {
        diameter: f64,
        depth: f64,
        angle: f64,
        hole: Option<f64>,
    },
    /// A hood (ryucad 42.C): lanced along its `open` long side, rising
    /// from the other (its root, `width / 2` behind the frame's origin)
    /// through one bend to `height` at `width / 2` ahead, both the
    /// drawn (sketched side's mould) line's; `length` along `x` between
    /// its cheeks, which close its ends `t` thick; the lance `kerf` wide.
    Louvre {
        length: f64,
        width: f64,
        height: f64,
        kerf: f64,
        open: OpenSide,
    },
    /// A collar round a hole (ryucad 42.C): `diameter` the hole's (the
    /// collar's inside), `height` from the sketched side to the collar's
    /// end, through one 90 deg bend of the form's radius.
    ExtrudedHole { diameter: f64, height: f64 },
    /// A bead along the spec's `chain` (an open G1 chain): `width` and
    /// `depth` its drawn line's (the sketched side's mould line), round
    /// or flat, each end closed by its half-section turned half a turn
    /// (ryucad 42.D).
    Bead {
        width: f64,
        depth: f64,
        profile: BeadProfile,
        /// The path's start's end and its end's (ryucad 45.A).
        ends: [BeadEnd; 2],
    },
    /// The region the spec's `chain` (a closed G1 loop, the raised
    /// plate's outline at its upper root) bounds, raised `height` (the
    /// drawn line's), its ramp running `run` out from the loop (ryucad
    /// 42.D).
    Offset { height: f64, run: f64 },
    /// A collar round the spec's `chain` (a closed G1 loop, the hole's
    /// edge), `height` from the sketched side: the extruded hole's
    /// section swept round the loop (ryucad 42.D).
    FlangedCutout { height: f64 },
}

/// A form as recognized: its name, its faces, and the flange it moves
/// with (an index into [`SheetModel::flanges`]).
#[derive(Clone, PartialEq, Eq)]
pub struct FormIn {
    pub name: Name,
    pub faces: Vec<Name>,
    pub flange: usize,
    /// Its open faces the body has (ryucad 45.A), sorted: part of its
    /// flange, read as that flange's wall.
    pub open: Vec<Name>,
    /// The walls of the cuts through its flat floor (#2244), sorted: they
    /// move with it, and the flat pattern draws each cut as a hole.
    pub cuts: Vec<Name>,
}

/// As derived, with `open` and `cuts` written only when they hold
/// something, so a model of closed, uncut forms reads as it did before
/// ryucad 45.A (the golden hashes take a model's `Debug`).
impl core::fmt::Debug for FormIn {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut d = f.debug_struct("FormIn");
        d.field("name", &self.name)
            .field("faces", &self.faces)
            .field("flange", &self.flange);
        if !self.open.is_empty() {
            d.field("open", &self.open);
        }
        if !self.cuts.is_empty() {
            d.field("cuts", &self.cuts);
        }
        d.finish()
    }
}
