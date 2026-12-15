//! Catalogue connectors (design 347, and the owner's condition on plan
//! 387's question 248): a whole catalogue downloaded onto this machine and
//! searched offline. Each connector lives in its own module and is listed
//! here once, in `CONNECTORS`; nothing else names it, so a connector is
//! dropped or replaced by deleting its module and its line here.

use crate::error::Result;
use crate::fetch::Fetch;
use crate::record::Record;
use crate::source::{Call, Source};
use std::path::Path;
use std::sync::Arc;

pub trait Catalogue: Source {
    /// When this machine synced it, UTC seconds.
    fn fetched_at(&self) -> u64;
    /// The catalogue's own date, as it gives it.
    fn created(&self) -> &str;
    fn parts(&self) -> u64;
    /// Every record whose maker part number is `mpn` (`record::squash`).
    fn by_mpn(&self, mpn: &str) -> Result<Vec<Record>>;
}

/// What a sync reports, whatever the connector.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Synced {
    pub parts: u64,
    pub files: u64,
    pub bytes: u64,
    /// Rows of the catalogue that didn't read, left out.
    pub skipped_rows: u64,
    pub created: String,
    pub fetched_at: u64,
}

/// `(done, total, item)` before each file a sync fetches (`total` 0 until
/// it is known); an `Err` (a cancel) stops the sync.
/// A synced catalogue, shared.
pub type Shared = Arc<dyn Catalogue>;

pub type Progress<'a> = &'a mut dyn FnMut(usize, usize, &str) -> Result<()>;

/// What a connector's sync brings onto this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Holds {
    /// Part records, searched and looked up as a source (`jlc`).
    Parts,
    /// CAD libraries a part is made from (`kicad`): never searched for
    /// parts, never a supply finding's source.
    Libraries,
}

/// A connector: its name (`parts sync <name>`, `--in <name>`, a key's
/// `<name>:`), the supplier names (lower case) whose offers' SKUs are its
/// keys, its attribution, where it downloads from, and how to open and
/// sync its index in the parts cache's `<name>/`.
pub struct Connector {
    pub name: &'static str,
    pub suppliers: &'static [&'static str],
    pub attribution: &'static str,
    /// Part records, or libraries parts are made from.
    pub holds: Holds,
    pub base: fn() -> String,
    pub open: fn(&Path) -> Result<Option<Shared>>,
    /// When the index in that folder was synced, reading only what says
    /// so (`None`: none there): how a session sees a new sync.
    pub fetched_at: fn(&Path) -> Option<u64>,
    pub sync: fn(&dyn Fetch, &str, &Path, u64, &Call, Progress) -> Result<Synced>,
}

/// Every connector this ryueda has.
pub const CONNECTORS: &[Connector] = &[crate::jlc::CONNECTOR, crate::kicad::CONNECTOR];

pub fn connector(name: &str) -> Option<&'static Connector> {
    CONNECTORS.iter().find(|c| c.name == name)
}

/// The connectors whose catalogues are part records: the ones searches,
/// lookups, refreshes and supply findings ask.
pub fn parts() -> impl Iterator<Item = &'static Connector> {
    CONNECTORS.iter().filter(|c| c.holds == Holds::Parts)
}

/// The connectors whose keys a `<supplier>` (an offer's, or a key's
/// source) names, without regard to case.
pub fn for_supplier(supplier: &str) -> impl Iterator<Item = &'static Connector> {
    let s = supplier.trim().to_ascii_lowercase();
    parts().filter(move |c| c.name == s || c.suppliers.contains(&s.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connectors_say_what_they_hold() {
        assert_eq!(connector("jlc").map(|c| c.holds), Some(Holds::Parts));
        assert!(parts().all(|c| c.holds == Holds::Parts));
        assert!(parts().any(|c| c.name == "jlc"));
    }

    #[test]
    fn connectors_are_found_by_name_and_supplier() {
        let names = |s: &str| for_supplier(s).map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(connector("jlc").map(|c| c.name), Some("jlc"));
        assert!(connector("digikey").is_none());
        assert_eq!(names("LCSC"), ["jlc"]);
        assert_eq!(names(" jlc "), ["jlc"]);
        assert!(names("DigiKey").is_empty());
        let dir = tempfile::tempdir().unwrap();
        assert!((CONNECTORS[0].open)(dir.path()).unwrap().is_none());
        assert!((CONNECTORS[0].fetched_at)(dir.path()).is_none());
    }
}
