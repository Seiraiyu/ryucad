//! KiCad's libraries (design 1357, #1593), a connector that holds
//! libraries rather than parts: the pinned 9.0.9 symbol and footprint
//! archives, SHA-256 checked, unpacked into the parts cache's `kicad/`,
//! and 3D models fetched one at a time at the same tag when a part needs
//! one (the models archive is 663 MB; question 1960). KiCad's libraries
//! are CC-BY-SA 4.0 with an exception for designs made with them. Nothing
//! outside this module names KiCad's download site but
//! `catalogue::CONNECTORS`.

pub mod model;
pub mod sync;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::path::{Path, PathBuf};

pub const NAME: &str = "kicad";
/// The KiCad release these archives and models are.
pub const VERSION: &str = "9.0.9";
pub const ATTRIBUTION: &str =
    "KiCad's libraries 9.0.9 (CC-BY-SA 4.0, with KiCad's exception for designs made with them)";
/// Where the archives are fetched from; `RYUEDA_KICAD_URL` moves it.
pub const BASE: &str = "https://gitlab.com/kicad/libraries";
pub const URL_VAR: &str = "RYUEDA_KICAD_URL";
/// With the URL moved, the archives' hashes: `<repo>=<sha256>,…`.
pub const SHA_VAR: &str = "RYUEDA_KICAD_SHA256";
/// Install folders to look in, separated as `PATH` is (empty: none).
pub const INSTALLS_VAR: &str = "RYUEDA_KICAD_INSTALLS";

/// The variables a test removes so it never sees this machine's KiCad
/// (it sets [`INSTALLS_VAR`] empty besides).
pub fn env_vars() -> impl Iterator<Item = &'static str> {
    [
        URL_VAR,
        SHA_VAR,
        INSTALLS_VAR,
        "KICAD9_SYMBOL_DIR",
        "KICAD9_FOOTPRINT_DIR",
        "KICAD9_3DMODEL_DIR",
        "KICAD10_SYMBOL_DIR",
        "KICAD10_FOOTPRINT_DIR",
        "KICAD10_3DMODEL_DIR",
    ]
    .into_iter()
}

/// One pinned archive: where it is under the base, the folder it unpacks
/// to, its hash and what of it is kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub archive: String,
    pub top: String,
    pub sha256: String,
    pub wanted: sync::Wanted,
}

/// The archives `parts sync kicad` fetches, as `tests/kicad/pinned.txt`
/// pins them (`the_pins_are_the_corpus_pins` holds the two the same).
pub fn pins() -> Vec<Pin> {
    let pin = |repo: &str, sha: &str, wanted| Pin {
        archive: format!("{repo}/-/archive/{VERSION}/{repo}-{VERSION}.tar.gz"),
        top: format!("{repo}-{VERSION}"),
        sha256: sha.to_owned(),
        wanted,
    };
    vec![
        pin(
            "kicad-symbols",
            "06ef18935edb5aab03708006a37753c607ef2dcd735a8abdf36d816523696516",
            sync::Wanted::Symbols,
        ),
        pin(
            "kicad-footprints",
            "f36f804056ebbe36e7fb53e897d20e905c6b5863f7cff43cceccdf54492f7d9a",
            sync::Wanted::Footprints,
        ),
    ]
}

/// The archives' base URL: `RYUEDA_KICAD_URL`, else [`BASE`].
pub fn base() -> String {
    std::env::var(URL_VAR)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| BASE.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

/// The pins a sync checks against: [`pins`], with each hash
/// `RYUEDA_KICAD_SHA256` gives in its place, only while the URL is moved
/// (the fake site's archives in tests).
pub fn pins_here() -> Vec<Pin> {
    let mut out = pins();
    if std::env::var(URL_VAR).is_ok_and(|v| !v.is_empty())
        && let Ok(list) = std::env::var(SHA_VAR)
    {
        for pair in list.split(',') {
            if let Some((name, sha)) = pair.split_once('=')
                && let Some(p) = out
                    .iter_mut()
                    .find(|p| p.top == format!("{}-{VERSION}", name.trim()))
            {
                p.sha256 = sha.trim().to_owned();
            }
        }
    }
    out
}

/// The folder synced under `root` (the cache's `kicad/`): `current`, else
/// the `old` a stopped swap left.
pub fn synced(root: &Path) -> Option<PathBuf> {
    ["current", "old"]
        .into_iter()
        .map(|d| root.join(d))
        .find(|d| sync::read_meta(d).is_some())
}

pub fn fetched_at(root: &Path) -> Option<u64> {
    sync::read_meta(&synced(root)?).map(|m| m.fetched_at)
}

fn open(_: &Path) -> crate::error::Result<Option<crate::catalogue::Shared>> {
    // Libraries aren't a source of part records.
    Ok(None)
}

/// The kicad connector, listed in `catalogue::CONNECTORS`.
pub const CONNECTOR: crate::catalogue::Connector = crate::catalogue::Connector {
    name: NAME,
    suppliers: &[],
    attribution: ATTRIBUTION,
    holds: crate::catalogue::Holds::Libraries,
    base,
    open,
    fetched_at,
    sync: sync::sync,
};

#[cfg(test)]
mod tests {
    #[test]
    fn the_pins_are_the_corpus_pins() {
        let list = include_str!("../../../ryueda/tests/kicad/pinned.txt");
        for p in super::pins() {
            let file = format!("{}.tar.gz", p.top);
            let line = list
                .lines()
                .find(|l| l.starts_with(&format!("fetch {file} ")))
                .unwrap();
            assert_eq!(
                line.split_whitespace().nth(2),
                Some(p.sha256.as_str()),
                "{file}"
            );
            assert!(line.ends_with(&p.archive), "{line}");
        }
    }
}
