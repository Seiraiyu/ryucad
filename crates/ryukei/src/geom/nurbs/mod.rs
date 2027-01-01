//! Rational B-splines (NURBS): knot vectors, basis functions, curves and
//! surfaces.

mod basis;
mod bezier;
mod bound;
#[cfg(test)]
pub(crate) use bound::watch;
mod convert;
mod curve;
mod curve2;
mod eval;
mod knots;
pub(crate) mod memo;
mod project;
mod project_surface;
mod refine;
mod ruled;
pub(crate) mod skin;
pub(crate) mod surface;
#[cfg(test)]
pub(crate) use surface::PATCHES_CUT;
pub(crate) mod third;

pub use basis::Basis;
pub(crate) use bezier::{BezierCurve, BezierPatch, PieceRef};
pub use convert::Reparam;
pub(crate) use convert::{TURN, turn_knots};
pub use curve::NurbsCurve;
pub use curve2::NurbsCurve2;
pub(crate) use eval::Coords;
pub use knots::{KnotVector, MAX_DEGREE};
pub(crate) use project::creases;
pub(crate) use refine::Hom;
pub use surface::{Direction, NurbsSurface};
