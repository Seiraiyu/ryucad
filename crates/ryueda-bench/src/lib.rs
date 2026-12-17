//! ryueda's simulators against their references (design 1144, question
//! 1570): ngspice reads the same netlists `ryu-spice` runs, and its
//! answers are compared with ours within tolerances stated per analysis.
//!
//! - `raw`: ngspice's raw files read, ASCII or binary.
//! - `compare`: an operating point or DC sweep to `reltol`, an AC sweep
//!   point by point in magnitude and phase, a transient on ngspice's
//!   time points.
//! - `circuits`: the circuits compared beside the corpus's testbenches,
//!   one analysis each, with the vectors compared.
//! - `ngspice`: finding ngspice and running it in batch mode.
//! - `skrf`: scikit-rf run on Touchstone files ryu-si writes (ryueda
//!   12.D), its answers compared with ryu-si's.
//!
//! All of it builds and is unit tested everywhere; only the `ngspice`
//! and `skrf` tests (behind the features of those names) run their
//! references, in the devcontainer.

pub mod circuits;
pub mod compare;
pub mod ngspice;
pub mod raw;
pub mod skrf;
