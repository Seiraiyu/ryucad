//! 2D drawings every ryu product writes (design 417): exact curves, text
//! in Inter, line styles, and the PDF and SVG writers.
//!
//! It is product-neutral: no kernel, no project, and no `serde` but
//! [`json`]'s, behind its feature. ryueda's
//! schematic PDFs (design 236) are written through [`pdf`], and ryucad's
//! drawings are [`Item`]s written by [`pdf`] and [`svg`]. [`plot`] draws
//! figures of traces on axes (ryueda's testbench waveforms). [`paper`],
//! [`frame`], [`dim`], [`table`], [`note`] and [`place`] lay out a
//! drafted sheet (design 1357): ryucad's drawings and ryueda's board
//! documents both build on them.
//!
//! Coordinates are `f64` in a unit the caller chooses, y up: a writer is
//! told how many points (PDF) or how many of its own units (SVG) one is.
//! ryueda draws in nanometres, ryucad in sheet millimetres.

pub mod dim;
pub mod dxf;
pub mod font;
pub mod frame;
pub mod geom;
pub mod hatch;
pub mod item;
#[cfg(feature = "json")]
pub mod json;
pub mod note;
pub mod paper;
pub mod pdf;
pub mod place;
pub mod plot;
pub mod style;
pub mod svg;
pub mod symbol;
pub mod table;

pub use geom::{P, Path, Segment};
pub use item::{Anchor, Item};
pub use style::{Colour, LineKind, Standard, Stroke};
