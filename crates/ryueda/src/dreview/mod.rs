//! Design review (design 1144, ryueda 12.F): deterministic checklists
//! over a design (the built-in checks and checklist files), the review
//! brief, and recorded reviews. ryueda never judges a design by a model
//! of its own: a reviewing agent reads the brief, and records what it
//! finds against stable references, which `check` lists until resolved
//! or waived.

pub mod checklist;
pub mod checks;
pub mod model;
pub mod record;
