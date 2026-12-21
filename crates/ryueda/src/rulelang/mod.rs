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

use crate::project::Project;
use rayon::prelude::*;

/// Every rule in effect judged on block `b` as `laid` lays it out: each
/// `design` rule that isn't `off`, in parallel, their findings in rule
/// order; and the sheets' scores, the lint's (under the project's lint
/// preferences) with each finding's points but a personal rule's added.
pub fn judge_block(
    p: &Project,
    b: &crate::design::BlockFiles,
    laid: &crate::schem::Laid,
    nl: &crate::netlist::Netlist,
    layers: &Layers,
) -> (Vec<Found>, Vec<ryusch::lint::Score>) {
    let s = Subjects::of(p, b, laid, nl);
    let cx = judge::Cx::new(p, nl);
    let first_sheet = laid
        .outcome
        .layout
        .sheets
        .keys()
        .next()
        .cloned()
        .unwrap_or_default();
    let found: Vec<Found> = layers
        .rules
        .par_iter()
        .filter(|e| e.rule.when == rule::When::Design && e.severity != rule::Severity::Off)
        .map(|e| judge::judge_in(&s, &cx, e))
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .map(|mut f| {
            if f.sheet.is_empty() {
                f.sheet = first_sheet.clone();
            }
            f
        })
        .collect();
    let (_, mut scores) =
        ryusch::lint::lint_with(&laid.built.input, &laid.outcome, &crate::lint::prefs(p));
    for sc in &mut scores {
        let points: i64 = found
            .iter()
            .filter(|f| f.sheet == sc.sheet && f.severity != rule::Severity::Preference)
            .map(|f| f.points)
            .sum();
        sc.penalty += points;
        sc.score = (100 - sc.penalty).clamp(0, 100) as u32;
    }
    (found, scores)
}
