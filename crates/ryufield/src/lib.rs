//! ryufield: an implicit, field-driven geometry kernel (design 1480).
//!
//! A [`Node`] tree describes a scalar field `f` in metres, negative
//! inside. [`Field::new`] compiles it to a [`tape::Tape`] and fixes a box
//! and a resolution; [`Field::classify`] proves cells of an octree empty
//! or full by interval arithmetic and keeps the rest; [`Field::mesh`]
//! makes a closed, oriented, manifold triangle mesh of what's left, and
//! [`mesh::FieldMesh::simplify`] reduces it to a chord.
//!
//! Every result is bit-identical on every platform and thread count:
//! values come from `ryukei::math` and bounds from `ryukei::interval`,
//! and parallel work is gathered in Morton order. Nothing here knows of
//! documents, sessions or agents: that is ryucad's.

pub mod error;

pub use error::FieldError;
pub mod node;

pub use node::{Aabb, BlendOp, Node, Tpms};
pub mod eval;
pub mod octree;
pub mod tape;
mod tpms;

pub use octree::{Classified, Field, Volume};

pub mod mesh;
#[cfg(feature = "testing")]
pub mod testing;

pub use mesh::FieldMesh;
pub mod simplify;
