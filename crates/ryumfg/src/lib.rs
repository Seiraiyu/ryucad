//! Whether a mechanical part can be made by a process (design 1820 in the
//! planning project `ryucad-ryukei`): limits with bounds, three verdicts,
//! rules over bodies and plain facts, and results folded to one finding
//! per cause. It knows no files, shops or feature types: ryucad reads the
//! profiles, measures the part and reports.

pub mod corner;
pub mod finding;
pub mod fold;
pub mod gap;
pub mod hole;
pub mod limit;
pub mod rules;
pub mod verdict;

pub use corner::{Access, Corner, Corners, Spared, Way};
pub use finding::{Finding, Judged, Level, Raw, Severity};
pub use fold::fold;
pub use gap::{Gap, Gaps, Place};
pub use hole::{Facts, Hole, Holes, Passed, Plain, Thread, Unsure};
pub use limit::{Between, Limit, NoLimit, Table, Var, Vars};
pub use rules::{Entry, Outcome, Rule, rules, widest_slot};
pub use verdict::{ALLOWANCE, Bound, Verdict, judge};
