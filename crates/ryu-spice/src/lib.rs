//! SPICE for every ryu product (design 1144, ryueda 12). Product-neutral:
//! it reads no files and knows no project. The caller passes bytes, and
//! resolves includes against its own files. 12.A holds the deck reader;
//! 12.B the engine: text into a `netlist::Circuit`, flattened into a
//! `circuit::Flat`, simulated by `sim::Simulator` (operating point, DC
//! sweep, AC and transient) into `analysis::Waveforms`.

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
