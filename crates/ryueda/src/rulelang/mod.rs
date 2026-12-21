//! The rule language (ryueda 18.D, design 1362; question 1893 on design
//! 1360): user rules in layers (organisation, library, project, person),
//! each a `select` (a [`crate::query`] query) and a `require`, judged
//! while a design is drawn, and checklists as review rules.

pub mod cmp;
pub mod derive;
pub mod found;
pub mod judge;
pub mod layers;
pub mod pattern;
pub mod require;
pub mod rule;
pub mod subjects;

pub use found::Found;
pub use judge::judge_one;
pub use layers::{Effective, Layer, Layers};
pub use subjects::{Item, Subjects};
