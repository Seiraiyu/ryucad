//! PCBA documents (ryueda 9.B, design 1037): a board's mechanical
//! description, written by ryueda's `board mcad`, imported as an
//! assembly.

pub mod blank;
pub mod plan;
#[cfg(test)]
mod kicad_poses;
#[cfg(test)]
pub(crate) mod tests;
