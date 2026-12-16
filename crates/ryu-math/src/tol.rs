//! The numeric policy's constants (docs/claude/kernel-numerics.md). Model
//! space is SI metres. `ryukei::tol` re-exports them. They live here so
//! that the file formats (ryucad-doc) read the same values without the
//! kernel (ryucad 48).

/// Two points closer than this are the same point (10 nm).
pub const LINEAR_RESOLUTION: f64 = 1e-8;

/// Two directions closer than this (in radians) are parallel.
pub const ANGULAR_RESOLUTION: f64 = 1e-11;

/// All model geometry lies in `[-SIZE_BOX_HALF, SIZE_BOX_HALF]` on each axis.
pub const SIZE_BOX_HALF: f64 = 500.0;
