//! SPICE for every ryu product (design 1144, ryueda 12). Product-neutral:
//! it reads no files and knows no project. The caller passes bytes, and
//! resolves includes against its own files. 12.A holds the deck reader;
//! 12.B adds circuits and the engine.

pub mod circuit;
pub mod core;
pub mod deck;
pub mod error;
pub mod expr;
pub mod matrix;

pub use error::Error;
