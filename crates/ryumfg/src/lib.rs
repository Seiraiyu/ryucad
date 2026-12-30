//! Whether a mechanical part can be made by a process (design 1820 in the
//! planning project `ryucad-ryukei`): limits with bounds, three verdicts,
//! rules over bodies and plain facts, and results folded to one finding
//! per cause. It knows no files, shops or feature types: ryucad reads the
//! profiles, measures the part and reports.

pub mod limit;
pub mod verdict;

pub use limit::{Between, Limit, NoLimit, Table, Var, Vars};
pub use verdict::{ALLOWANCE, Bound, Verdict, judge};
