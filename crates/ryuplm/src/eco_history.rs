//! When ECOs arrived on the release branch (design 1027).

use crate::error::Result;
use crate::id::Id;
use crate::session::Session;

/// Where an ECO arrived on the release branch: the commit, its position in
/// the branch's history, and the releases it carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    pub commit: String,
    pub position: usize,
    pub releases: Vec<serde_json::Value>,
}

/// The release branch as ECOs read it (Task 20).
#[derive(Clone, Debug, Default)]
pub struct History {
    pub tip: Option<String>,
    pub arrived: std::collections::BTreeMap<Id, Arrival>,
}

/// The release branch's history (Task 20).
pub fn history(_: &mut Session) -> Result<std::sync::Arc<History>> {
    Ok(Default::default())
}

/// The implemented ECO covering a release proposal of `part` (Task 22).
pub fn earlier(
    _: &History,
    _: &ryupdm::history::Releases,
    _: &crate::load::Catalogue,
    _: &Id,
) -> Option<Id> {
    None
}

/// The ECO's arrival on the release branch, if it has one (Task 20).
pub fn arrival(_: &mut Session, _: &Id) -> Option<Arrival> {
    None
}

/// Refuses a change to an implemented ECO (Task 21).
pub fn refuse_implemented(_: &mut Session, _: &Id) -> Result<()> {
    Ok(())
}
