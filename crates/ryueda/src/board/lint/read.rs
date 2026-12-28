//! What board lint's kept rules read from beyond an edit (ryueda 16.H, the
//! review of #2200).
//!
//! An edit keeps the findings of `drc::SCOPED`, `drc::REGIONAL` and
//! `drc::NETWISE` that it left alone, so whatever such a rule reads must be
//! in the edit's scope (`drc::Dirty`: the references, places and nets it
//! changed), or in `live::rules_key` (which builds the state anew), or here:
//! held by each check and compared by the next. Each kept lint rule's inputs:
//!
//! - `pcb_idiom_apart`: its parts' pads (scope, by reference); labels and
//!   thresholds (`rules_key`); which part serves which pin ([`Read::served`]).
//! - `pcb_decap_far`: its pads, their nets and islands (scope, by
//!   reference); the copper and vias its loop could run in (scope, by the
//!   edit's marks); the thresholds, PI's limits and temperature, and the
//!   stackup (`rules_key`); the served pairs; where each net's PI mesh
//!   starts, which its farthest pour or pad sets ([`Read::origins`]); and
//!   whether a via near its ground pad is joined to it, by the vias whose
//!   island changed (scope's references, asked of each loop's vias).
//! - `pcb_offaxis_entry`: its track and pad, and their rooms (scope: a
//!   room's own edit judges the board whole); thresholds and rules
//!   (`rules_key`); whether the pad lies `in_pour`, when a rule's scope asks
//!   ([`Read::facts`]).
//! - `pcb_designator_far`: its part's designator and courtyard, one piece
//!   (scope, by reference); the designator's text and the threshold
//!   (`rules_key`).
//! - `pcb_detour`, `pcb_bends`, `pcb_jog`, `pcb_right_angle`: their net's
//!   tracks, vias and pads, as flashed (scope, by net); the pads' labels,
//!   the net's length rule, pair and match groups, thresholds and the
//!   stackup's depths (`rules_key`); the nets' names, which build the state
//!   anew.
//!
//! Every other lint rule is judged whole by each check. A rule that comes to
//! read something else adds it to one of the three.

use super::super::picmd::Served;
use super::super::rules::ItemFacts;
use crate::error::Code;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// Where a net's PI mesh starts on each layer it has copper on, within a
/// cell: all of a mesh's place that its cells turn on.
pub(crate) type Origins = BTreeMap<String, Vec<Option<(i64, i64)>>>;

/// What a check's kept lint rules read that no scope holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct Read {
    pub(crate) served: Arc<Vec<Served>>,
    pub(crate) facts: Arc<ItemFacts>,
    pub(crate) origins: Origins,
}

/// The last check's [`Read`] beside this one's: what each kept rule judges
/// again though the edit's scope leaves it out, by the reference its
/// findings name it by. Each set is made by its rule and then read by the
/// filter of the last findings, so what is judged again is what is dropped.
#[derive(Debug, Default)]
pub(crate) struct Compared {
    /// `None` when the check is whole: every rule judges all.
    pub(crate) last: Option<Arc<Read>>,
    pub(crate) origins: OnceLock<Origins>,
    idiom_apart: OnceLock<BTreeSet<String>>,
    decap_far: OnceLock<BTreeSet<String>>,
    offaxis_entry: OnceLock<BTreeSet<String>>,
}

impl Compared {
    /// The last check's, for an edit's.
    pub(crate) fn with(last: Option<Arc<Read>>) -> Compared {
        Compared {
            last,
            ..Compared::default()
        }
    }

    fn of(&self, code: Code) -> Option<&OnceLock<BTreeSet<String>>> {
        match code {
            Code::PcbIdiomApart => Some(&self.idiom_apart),
            Code::PcbDecapFar => Some(&self.decap_far),
            Code::PcbOffaxisEntry => Some(&self.offaxis_entry),
            _ => None,
        }
    }

    /// What `code`'s rule judges again beyond the scope: `find`'s, given
    /// the last check's reading; nothing in a whole check.
    pub(crate) fn again(
        &self,
        code: Code,
        find: impl FnOnce(&Read) -> BTreeSet<String>,
    ) -> &BTreeSet<String> {
        self.of(code)
            .expect("a kept rule's set")
            .get_or_init(|| self.last.as_deref().map(find).unwrap_or_default())
    }

    /// Whether a last finding goes though the scope would keep it: its rule
    /// judged it again.
    pub(crate) fn drops(&self, f: &super::Finding) -> bool {
        self.of(f.code)
            .and_then(OnceLock::get)
            .is_some_and(|s| !s.is_empty() && f.refs.iter().any(|r| s.contains(r)))
    }
}

/// The served pairs one list has and the other doesn't. A write that left
/// the design alone gives the list it gave last.
pub(crate) fn moved<'a>(a: &'a Arc<Vec<Served>>, b: &'a Arc<Vec<Served>>) -> Vec<&'a Served> {
    if Arc::ptr_eq(a, b) || a == b {
        return Vec::new();
    }
    let (x, y): (BTreeSet<&Served>, BTreeSet<&Served>) = (a.iter().collect(), b.iter().collect());
    x.symmetric_difference(&y).copied().collect()
}
