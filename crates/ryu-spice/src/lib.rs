//! SPICE for every ryu product (design 1144, ryueda 12). Product-neutral:
//! it reads no files and knows no project. The caller passes bytes, and
//! resolves includes against its own files.
//!
//! - `deck` (12.A): what a model file defines, includes and lacks.
//! - `netlist`: the ngspice and PSpice common subset into a `Circuit`,
//!   kept as written (subcircuits, `.param` expressions through `expr`,
//!   model cards, analyses, `.options`); `num` reads SPICE's numbers.
//! - `flatten`: a `Circuit` into a `circuit::Flat`, every instance
//!   expanded, every value evaluated, every model resolved.
//! - `sim`: SPICE3's analyses (operating point, DC sweep of sources or
//!   parameters, AC, transient) over `dev`'s devices (R C L K V I E F G
//!   H B, diodes, Gummel-Poon BJTs, MOSFET levels 1 to 3, switches,
//!   lossless lines), stamped through `core` into `matrix`'s sparse LU,
//!   answering `analysis::Waveforms`. `sim::run_netlist` runs a text's
//!   own analyses with its own `.options`.
//!
//! Every result is the same bits on every platform, CPU level and
//! thread count: `f64` through `ryu-math`, sums in a fixed order,
//! parallel only across independent frequency points
//! (`tests/golden/ryu-spice.txt`). Every refusal is an `Error` naming
//! its code, and every run is bounded by `core::Limits` and a cancel
//! flag.

pub mod analysis;
pub mod circuit;
pub mod core;
pub mod deck;
pub mod dev;
pub mod error;
pub mod expr;
pub mod flatten;
pub mod matrix;
pub mod netlist;
pub mod num;
pub mod sim;

pub use error::Error;
